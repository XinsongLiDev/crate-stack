//! 同步任务的中断恢复：优雅停机退回待执行、处理器 panic 失败兜底与启动恢复。

use sea_orm::QuerySelect;

use super::*;

impl RustupSyncTaskService {
    /// 把当前进程持有 run_token 的运行中同步任务退回待执行，供优雅停机使用。
    ///
    /// 只匹配 Running 且未请求暂停/停止、run_token 一致的行；文件状态重置为待下载，
    /// 并同步 job 镜像行，返回是否实际退回。
    pub async fn requeue_interrupted(
        &self,
        task_id: i64,
        run_token: &str,
        message: &str,
    ) -> Result<bool, AppError> {
        if run_token.is_empty() {
            return Ok(false);
        }
        let now = cratestack_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PENDING),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_METADATA),
            )
            .col_expr(
                rustup_sync_task::Column::ErrorMessage,
                Expr::value(None::<String>),
            )
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Ok(false);
        }
        self.reset_active_files(task_id, run_token).await?;
        self.refresh_task_counters(task_id).await?;
        self.sync_job(task_id, Some(message)).await?;
        Ok(true)
    }

    /// 把处理器异常退出的同步任务写成失败终态，供重试预算用尽的兜底。
    pub async fn fail_interrupted(
        &self,
        task_id: i64,
        run_token: &str,
        message: &str,
    ) -> Result<bool, AppError> {
        if run_token.is_empty() {
            return Ok(false);
        }
        self.fail_task(task_id, message, run_token).await
    }

    /// 启动恢复：扫描恢复窗口内未完成的同步任务并重置为可重投状态。
    ///
    /// 调用方随后用返回的 (task_id, run_token) 逐条提交队列任务；job 表的 RustupSync
    /// 行只是镜像，不参与通用 job 恢复。窗口按同步任务创建时间计算。
    pub async fn recover_interrupted_tasks(
        &self,
        lookback_ms: u64,
    ) -> Result<Vec<(i64, String)>, AppError> {
        let lookback = chrono::Duration::from_std(Duration::from_millis(lookback_ms))
            .unwrap_or_else(|_| chrono::Duration::days(1));
        let threshold = cratestack_common::time::now().fixed_offset() - lookback;
        // 先收敛停机时已请求停止/取消但尚未推进终态的任务（CANCELING/STOPPING），
        // 它们是正常的用户请求，不应重投队列。
        let stopping_tasks = rustup_sync_task::Entity::find()
            .filter(
                rustup_sync_task::Column::Status
                    .is_in([TASK_STATUS_STOPPING, TASK_STATUS_CANCELING]),
            )
            .filter(rustup_sync_task::Column::CreatedAt.gte(threshold))
            .order_by_asc(rustup_sync_task::Column::Id)
            .limit(10_000)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for task in stopping_tasks {
            let run_token = task.jobrunr_job_id.clone().unwrap_or_default();
            self.reset_active_files(task.id, &run_token).await?;
            self.refresh_task_counters(task.id).await?;
            tracing::info!(
                task_id = task.id,
                status = task.status,
                "启动恢复已推进停止/取消中的 rustup 同步任务终态"
            );
        }
        let tasks = rustup_sync_task::Entity::find()
            .filter(
                rustup_sync_task::Column::Status.is_in([TASK_STATUS_PENDING, TASK_STATUS_RUNNING]),
            )
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .filter(rustup_sync_task::Column::CreatedAt.gte(threshold))
            .filter(rustup_sync_task::Column::JobrunrJobId.is_not_null())
            .order_by_asc(rustup_sync_task::Column::Id)
            .limit(10_000)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut recovered = Vec::new();
        for task in tasks {
            let Some(run_token) = task
                .jobrunr_job_id
                .clone()
                .filter(|token| !token.is_empty())
            else {
                continue;
            };
            if task.status == TASK_STATUS_RUNNING {
                let now = cratestack_common::time::now().fixed_offset();
                let result = rustup_sync_task::Entity::update_many()
                    .col_expr(
                        rustup_sync_task::Column::Status,
                        Expr::value(TASK_STATUS_PENDING),
                    )
                    .col_expr(
                        rustup_sync_task::Column::Phase,
                        Expr::value(TASK_PHASE_METADATA),
                    )
                    .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                    .filter(rustup_sync_task::Column::Id.eq(task.id))
                    .filter(rustup_sync_task::Column::JobrunrJobId.eq(&run_token))
                    .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
                    .filter(rustup_sync_task::Column::PauseRequested.eq(false))
                    .filter(rustup_sync_task::Column::StopRequested.eq(false))
                    .exec(&self.db)
                    .await
                    .map_err(map_db_error)?;
                if result.rows_affected == 0 {
                    continue;
                }
            }
            self.reset_active_files(task.id, &run_token).await?;
            self.refresh_task_counters(task.id).await?;
            self.sync_job(task.id, Some("服务重启，任务已退回待执行"))
                .await?;
            recovered.push((task.id, run_token));
        }
        Ok(recovered)
    }
}
