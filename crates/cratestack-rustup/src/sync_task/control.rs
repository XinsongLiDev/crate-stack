//! control 子模块。

use cratestack_infra::db::placeholder_of;
use sea_orm::{FromQueryResult, Statement};

use super::*;

/// 文件计数聚合结果。
///
/// 聚合函数在空结果集上返回 `NULL`，因此全部字段都是 `Option`，读取时统一 `unwrap_or(0)`。
#[derive(Debug, Default, FromQueryResult)]
struct FileCounterRow {
    total: Option<i64>,
    pending: Option<i64>,
    queued: Option<i64>,
    running: Option<i64>,
    paused: Option<i64>,
    downloaded: Option<i64>,
    failed: Option<i64>,
    skipped: Option<i64>,
    total_bytes: Option<i64>,
    downloaded_bytes: Option<i64>,
}

impl RustupSyncTaskService {
    /// 统计任务的文件计数。
    ///
    /// 用单条聚合查询代替「取出任务全部文件行再在内存累加」：大任务可达数万行，
    /// 而 `live` 轮询会反复调用本函数。`SUM(CASE WHEN ...)` 同时兼容 PostgreSQL 与 SQLite。
    pub(super) async fn task_file_counters(&self, task_id: i64) -> Result<FileCounters, AppError> {
        let backend = self.db.get_database_backend();
        let sql = format!(
            "SELECT COUNT(*) AS total, \
             CAST(COALESCE(SUM(expected_size_bytes), 0) AS BIGINT) AS total_bytes, \
             CAST(COALESCE(SUM(CASE WHEN status = {skipped} THEN expected_size_bytes ELSE downloaded_bytes END), 0) AS BIGINT) AS downloaded_bytes, \
             COALESCE(SUM(CASE WHEN status = {pending} THEN 1 ELSE 0 END), 0) AS pending, \
             COALESCE(SUM(CASE WHEN status = {queued} THEN 1 ELSE 0 END), 0) AS queued, \
             COALESCE(SUM(CASE WHEN status = {running} THEN 1 ELSE 0 END), 0) AS running, \
             COALESCE(SUM(CASE WHEN status = {paused} THEN 1 ELSE 0 END), 0) AS paused, \
             COALESCE(SUM(CASE WHEN status = {downloaded} THEN 1 ELSE 0 END), 0) AS downloaded, \
             COALESCE(SUM(CASE WHEN status = {failed} THEN 1 ELSE 0 END), 0) AS failed, \
             COALESCE(SUM(CASE WHEN status = {skipped} THEN 1 ELSE 0 END), 0) AS skipped \
             FROM rustup_sync_task_file WHERE task_id = {}",
            placeholder_of(backend, 1),
            pending = FILE_STATUS_PENDING,
            queued = FILE_STATUS_QUEUED,
            running = FILE_STATUS_RUNNING,
            paused = FILE_STATUS_PAUSED,
            downloaded = FILE_STATUS_DOWNLOADED,
            failed = FILE_STATUS_FAILED,
            skipped = FILE_STATUS_SKIPPED,
        );
        let statement = Statement::from_sql_and_values(backend, sql, vec![task_id.into()]);
        let row = FileCounterRow::find_by_statement(statement)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let row = row.unwrap_or_default();
        Ok(FileCounters {
            total: row.total.unwrap_or(0),
            pending: row.pending.unwrap_or(0),
            queued: row.queued.unwrap_or(0),
            running: row.running.unwrap_or(0),
            paused: row.paused.unwrap_or(0),
            downloaded: row.downloaded.unwrap_or(0),
            failed: row.failed.unwrap_or(0),
            skipped: row.skipped.unwrap_or(0),
            total_bytes: row.total_bytes.unwrap_or(0),
            downloaded_bytes: row.downloaded_bytes.unwrap_or(0),
        })
    }

    pub(super) async fn mark_pending_files_paused(
        &self,
        task_id: i64,
        run_token: Option<&str>,
    ) -> Result<(), AppError> {
        let mut update = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PAUSED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_QUEUED]),
            );
        update = match run_token {
            Some(token) => update.filter(rustup_sync_task_file::Column::RunToken.eq(token)),
            None => update.filter(rustup_sync_task_file::Column::RunToken.is_null()),
        };
        update.exec(&self.db).await.map_err(map_db_error)?;
        Ok(())
    }

    /// 运行期回收长时间未更新进度的 RUNNING 文件：把文件重新置为 QUEUED 并重投下载任务。
    ///
    /// 典型场景：worker 在写失败态时数据库持续不可用，错误被记录后 worker 退出，
    /// 文件仍停在 RUNNING 导致整个任务永远无法完成。启动恢复覆盖重启场景，
    /// 本方法覆盖进程仍在运行时的孤儿状态。
    pub async fn recover_stale_running_files(
        &self,
        stale_after_ms: i64,
    ) -> Result<usize, AppError> {
        let cutoff = cratestack_common::time::now().fixed_offset()
            - chrono::TimeDelta::milliseconds(stale_after_ms.max(0));
        let tasks = rustup_sync_task::Entity::find()
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
                TASK_STATUS_CANCELING,
            ]))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut recovered = 0usize;
        for task in tasks {
            let Some(run_token) = task.jobrunr_job_id.clone() else {
                continue;
            };
            let requeue =
                task.status == TASK_STATUS_RUNNING && !task.pause_requested && !task.stop_requested;
            let target_status = if requeue {
                FILE_STATUS_QUEUED
            } else {
                FILE_STATUS_PAUSED
            };
            let result = rustup_sync_task_file::Entity::update_many()
                .col_expr(
                    rustup_sync_task_file::Column::Status,
                    Expr::value(target_status),
                )
                .col_expr(
                    rustup_sync_task_file::Column::UpdatedAt,
                    Expr::value(cratestack_common::time::now().fixed_offset()),
                )
                .filter(rustup_sync_task_file::Column::TaskId.eq(task.id))
                .filter(rustup_sync_task_file::Column::RunToken.eq(run_token.as_str()))
                .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
                .filter(rustup_sync_task_file::Column::UpdatedAt.lt(cutoff))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            let changed = usize::try_from(result.rows_affected).unwrap_or(usize::MAX);
            if changed == 0 {
                continue;
            }
            if !requeue {
                tracing::warn!(
                    task_id = task.id,
                    files = changed,
                    status = task.status,
                    "回收暂停或停止任务中长时间未更新的 rustup 文件为暂停态"
                );
                continue;
            }
            tracing::warn!(
                task_id = task.id,
                files = changed,
                "回收长时间未更新的 rustup 下载文件并重新排队"
            );
            recovered = recovered.saturating_add(changed);
            if let Err(error) = self.dispatch_queued_files(task.id, &run_token).await {
                tracing::warn!(
                    task_id = task.id,
                    error = %error,
                    "回收后派发 rustup 队列文件失败，稍后重试"
                );
                self.schedule_dispatch_later(task.id, &run_token, Duration::from_secs(2));
            }
        }
        Ok(recovered)
    }

    pub(super) async fn reset_active_files(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PENDING),
            )
            .col_expr(
                rustup_sync_task_file::Column::RunToken,
                Expr::value(Some(run_token.to_owned())),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::Status.is_in([
                FILE_STATUS_PENDING,
                FILE_STATUS_QUEUED,
                FILE_STATUS_RUNNING,
                FILE_STATUS_PAUSED,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    pub(super) async fn reset_failed_files(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<u64, AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PENDING),
            )
            .col_expr(
                rustup_sync_task_file::Column::RunToken,
                Expr::value(Some(run_token.to_owned())),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(None::<String>),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::Status.is_in([
                FILE_STATUS_PENDING,
                FILE_STATUS_QUEUED,
                FILE_STATUS_RUNNING,
                FILE_STATUS_PAUSED,
                FILE_STATUS_FAILED,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected)
    }

    /// 运行中任务立即重排失败文件：只改当前 runToken 下的 FAILED 行为 PENDING，
    /// 不更换 runToken、不改任务状态，与正在下载的文件并行执行。
    ///
    /// 事务内锁定任务行并复核状态，避免与最后一次计数刷新把任务写成终态相互竞争。
    pub(super) async fn requeue_active_failed_files(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<u64, AppError> {
        let backend = self.db.get_database_backend();
        let run_token = run_token.to_owned();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let task = with_row_lock(rustup_sync_task::Entity::find_by_id(task_id), backend)
                    .one(txn)
                    .await
                    .map_err(map_db_error)?;
                let Some(task) = task else {
                    return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
                };
                if !matches!(task.status, TASK_STATUS_PENDING | TASK_STATUS_RUNNING) {
                    return Err(AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
                        "任务状态已变化，请刷新后重试",
                    ));
                }
                if task.jobrunr_job_id.as_deref() != Some(run_token.as_str()) {
                    return Err(AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
                        "任务状态已变化，请刷新后重试",
                    ));
                }
                if task.pause_requested || task.stop_requested {
                    return Err(AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
                        "任务已请求暂停或停止，不能重试失败文件",
                    ));
                }
                let result = rustup_sync_task_file::Entity::update_many()
                    .col_expr(
                        rustup_sync_task_file::Column::Status,
                        Expr::value(FILE_STATUS_PENDING),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::LastError,
                        Expr::value(None::<String>),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::UpdatedAt,
                        Expr::value(cratestack_common::time::now().fixed_offset()),
                    )
                    .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
                    .filter(rustup_sync_task_file::Column::RunToken.eq(run_token.as_str()))
                    .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_FAILED))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok(result.rows_affected)
            })
        })
        .await
        .map_err(map_txn_error)
    }

    pub(super) async fn try_claim_pending_task(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_METADATA),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_PENDING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    pub(super) async fn mark_running_phase(
        &self,
        task_id: i64,
        phase: i32,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(rustup_sync_task::Column::Phase, Expr::value(phase))
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    pub(super) async fn finish_task(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_SUCCESS),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_COMPLETED),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 1 {
            let temp_dir = self
                .storage
                .root()
                .join(DOWNLOAD_TMP_ROOT)
                .join(task_id.to_string());
            if let Err(error) =
                tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&temp_dir) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        tracing::warn!(task_id, error = %error, "清理 rustup 任务临时目录失败");
                    }
                })
                .await
            {
                tracing::warn!(task_id, error = %error, "清理 rustup 任务临时目录任务失败");
            }
            self.sync_job(task_id, Some("任务已完成")).await?;
        }
        Ok(())
    }

    pub(super) async fn fail_task(
        &self,
        task_id: i64,
        message: &str,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_FAILED),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_COMPLETED),
            )
            .col_expr(
                rustup_sync_task::Column::ErrorMessage,
                Expr::value(Some(truncate(message, ERROR_MESSAGE_MAX_LEN))),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(
                rustup_sync_task::Column::Status.is_in([TASK_STATUS_PENDING, TASK_STATUS_RUNNING]),
            )
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 1 {
            self.mark_pending_files_paused(task_id, Some(run_token))
                .await?;
            self.sync_job(task_id, Some(message)).await?;
        }
        Ok(result.rows_affected == 1)
    }

    pub(super) async fn mark_stopped_or_paused(
        &self,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        let target = if task.status == TASK_STATUS_CANCELING {
            TASK_STATUS_CANCELED
        } else if task.stop_requested {
            TASK_STATUS_STOPPED
        } else {
            TASK_STATUS_PAUSED
        };
        let mut update = rustup_sync_task::Entity::update_many()
            .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task.id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
                TASK_STATUS_CANCELING,
            ]));
        update = if task.stop_requested {
            update
                .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
                .filter(rustup_sync_task::Column::StopRequested.eq(true))
        } else {
            update
                .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(true))
                .filter(rustup_sync_task::Column::PauseRequested.eq(true))
        };
        update.exec(&self.db).await.map_err(map_db_error)?;
        self.refresh_task_counters(task.id).await?;
        Ok(())
    }

    pub(super) async fn pause_running_file(
        &self,
        file_task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PAUSED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    pub(super) async fn sync_job(
        &self,
        task_id: i64,
        message: Option<&str>,
    ) -> Result<(), AppError> {
        let task = match rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(task) => task,
            None => return Ok(()),
        };
        let Some(job_id) = task.job_id else {
            return Ok(());
        };
        let job = match cratestack_infra::entity::job::Entity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(job) => job,
            None => return Ok(()),
        };
        if job.job_type != JobType::RustupSync.code() {
            return Ok(());
        }
        let counters = self.task_file_counters(task_id).await?;
        let result_json = serde_json::json!({
            "rustupSyncTaskId": task.id,
            "snapshotId": task.snapshot_id.map(|id| id.to_string()).unwrap_or_default(),
            "message": message.unwrap_or_default(),
        });
        self.lifecycle()
            .apply_snapshot(
                job_id,
                JobType::RustupSync,
                to_job_status(task.status),
                progress_percent(&task, &counters),
                Some(&result_json.to_string()),
                task.error_message
                    .as_deref()
                    .filter(|text| !text.is_empty()),
            )
            .await
    }

    pub(super) async fn refresh_task_counters(&self, task_id: i64) -> Result<(), AppError> {
        let counters = self.task_file_counters(task_id).await?;
        let task = match rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(task) => task,
            None => {
                // 任务已被删除：丢弃标记即可，不再回队，避免周期性空转。
                return Ok(());
            }
        };
        let token_condition = match task.jobrunr_job_id.as_deref() {
            Some(token) => rustup_sync_task::Column::JobrunrJobId.eq(token),
            None => rustup_sync_task::Column::JobrunrJobId.is_null(),
        };
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::TotalFiles,
                Expr::value(counters.total),
            )
            .col_expr(
                rustup_sync_task::Column::FinishedFiles,
                Expr::value(counters.downloaded + counters.skipped),
            )
            .col_expr(
                rustup_sync_task::Column::FailedFiles,
                Expr::value(counters.failed),
            )
            .col_expr(
                rustup_sync_task::Column::SkippedFiles,
                Expr::value(counters.skipped),
            )
            .col_expr(
                rustup_sync_task::Column::TotalBytes,
                Expr::value(counters.total_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::DownloadedBytes,
                Expr::value(counters.downloaded_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(token_condition)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        // 计数更新未命中说明任务已被删除或 run_token 已变化，
        // 不能再用旧快照推进终态。
        if result.rows_affected == 0 {
            return Ok(());
        }
        // 计数写入成功不代表任务快照仍是最新：等待计数聚合或更新的间隙里，
        // 任务可能已被暂停/停止，或被另一次运行接管。重新读取并按最新
        // run_token 与状态推进终态，避免用旧快照做决定。
        let fresh = rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let Some(fresh) = fresh else {
            return Ok(());
        };
        if fresh.jobrunr_job_id != task.jobrunr_job_id {
            return Ok(());
        }
        self.advance_terminal_status(&fresh, &counters).await?;
        if let Some(snapshot_id) = task.snapshot_id
            && let Err(error) = self.registry().refresh_snapshot_counters(snapshot_id).await
        {
            tracing::warn!(
                task_id,
                snapshot_id,
                %error,
                "刷新 rustup 快照统计失败，将在下一刷新周期重试"
            );
            self.dirty.mark(task_id);
        }
        self.sync_job(task_id, None).await
    }

    pub(super) async fn advance_terminal_status(
        &self,
        task: &rustup_sync_task::Model,
        counters: &FileCounters,
    ) -> Result<(), AppError> {
        if !is_mutable_status(task.status) {
            return Ok(());
        }
        let running = counters.queued + counters.running;
        let now = cratestack_common::time::now().fixed_offset();
        if task.stop_requested && running == 0 {
            let target = if task.status == TASK_STATUS_CANCELING {
                TASK_STATUS_CANCELED
            } else {
                TASK_STATUS_STOPPED
            };
            let token_condition = match task.jobrunr_job_id.as_deref() {
                Some(token) => rustup_sync_task::Column::JobrunrJobId.eq(token),
                None => rustup_sync_task::Column::JobrunrJobId.is_null(),
            };
            rustup_sync_task::Entity::update_many()
                .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
                .col_expr(
                    rustup_sync_task::Column::Phase,
                    Expr::value(TASK_PHASE_COMPLETED),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(token_condition)
                .filter(rustup_sync_task::Column::StopRequested.eq(true))
                .filter(rustup_sync_task::Column::Status.is_in([
                    TASK_STATUS_RUNNING,
                    TASK_STATUS_STOPPING,
                    TASK_STATUS_PAUSED,
                    TASK_STATUS_CANCELING,
                ]))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(());
        }
        if task.pause_requested && running == 0 {
            let token_condition = match task.jobrunr_job_id.as_deref() {
                Some(token) => rustup_sync_task::Column::JobrunrJobId.eq(token),
                None => rustup_sync_task::Column::JobrunrJobId.is_null(),
            };
            rustup_sync_task::Entity::update_many()
                .col_expr(
                    rustup_sync_task::Column::Status,
                    Expr::value(TASK_STATUS_PAUSED),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(token_condition)
                .filter(rustup_sync_task::Column::PauseRequested.eq(true))
                .filter(rustup_sync_task::Column::Status.is_in([
                    TASK_STATUS_RUNNING,
                    TASK_STATUS_STOPPING,
                    TASK_STATUS_PAUSED,
                    TASK_STATUS_CANCELING,
                ]))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(());
        }
        if task.phase == TASK_PHASE_UPDATE_ROOT {
            // update-root 预缓存仍在运行：dist 文件先完成也不提前写终态，
            // 预缓存结束后由 runner 切回 DOWNLOADING 并重新刷新计数。
            return Ok(());
        }
        if counters.total > 0
            && counters.downloaded + counters.skipped + counters.failed == counters.total
        {
            let (target, error) = if counters.failed == 0 {
                (TASK_STATUS_SUCCESS, None)
            } else {
                (
                    TASK_STATUS_PARTIAL_FAILED,
                    Some("存在下载失败文件，请查看文件任务明细"),
                )
            };
            let token_condition = match task.jobrunr_job_id.as_deref() {
                Some(token) => rustup_sync_task::Column::JobrunrJobId.eq(token),
                None => rustup_sync_task::Column::JobrunrJobId.is_null(),
            };
            rustup_sync_task::Entity::update_many()
                .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
                .col_expr(
                    rustup_sync_task::Column::Phase,
                    Expr::value(TASK_PHASE_COMPLETED),
                )
                .col_expr(
                    rustup_sync_task::Column::ErrorMessage,
                    Expr::value(error.map(str::to_owned)),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(token_condition)
                .filter(rustup_sync_task::Column::PauseRequested.eq(false))
                .filter(rustup_sync_task::Column::StopRequested.eq(false))
                .filter(
                    rustup_sync_task::Column::Status
                        .is_in([TASK_STATUS_PENDING, TASK_STATUS_RUNNING]),
                )
                .filter(rustup_sync_task::Column::Phase.ne(TASK_PHASE_UPDATE_ROOT))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
        }
        Ok(())
    }
}
