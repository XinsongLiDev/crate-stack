//! 任务生命周期服务：job 表状态迁移的唯一入口。
//!
//! 业务规则：
//!
//! - 所有迁移都以条件更新（WHERE status = ...）为准，返回值表示本次调用是否真正改变状态；
//! - 重复回调、并发取消不会覆盖已进入终态的任务；
//! - 运行中进度限制在 1..=99，通用进度限制在 0..=100；
//! - `apply_snapshot` 只覆盖声明类型一致的任务。

use std::sync::{Arc, LazyLock};
use uuid::Uuid;

use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::job;
use sea_orm::ExprTrait;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    Set,
};

use super::model::{JobStatus, JobType};

/// 运行中进度下限。
const RUNNING_PROGRESS_MIN: i32 = 1;
/// 运行中进度上限。
const RUNNING_PROGRESS_MAX: i32 = 99;
/// 终态进度。
const PROGRESS_MAX: i32 = 100;

/// 当前进程的租约持有者标识（UUID v4），每个进程只生成一次。
///
/// 这是进程身份常量而非可变共享状态：同一进程内的所有任务服务必须使用同一标识，
/// 才能续租或回收自己领取的任务；需要隔离的测试通过 `with_lease_owner` 注入。
static LEASE_OWNER: LazyLock<String> = LazyLock::new(|| Uuid::new_v4().to_string());

/// 返回当前进程的租约持有者标识。
pub fn current_lease_owner() -> &'static str {
    &LEASE_OWNER
}

/// 任务生命周期服务。
#[derive(Debug, Clone)]
pub struct JobLifecycle {
    db: DatabaseConnection,
    lease_owner: Arc<str>,
    clock: Clock,
}

impl JobLifecycle {
    /// 由数据库连接构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            lease_owner: Arc::from(current_lease_owner()),
            clock: Clock::system(),
        }
    }

    /// 使用指定租约持有者构造，供多实例与测试注入。
    pub fn with_lease_owner(db: DatabaseConnection, lease_owner: impl Into<Arc<str>>) -> Self {
        Self {
            db,
            lease_owner: lease_owner.into(),
            clock: Clock::system(),
        }
    }

    /// 换用指定的时间源，供租约与过期恢复逻辑测试控制时间。
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 当前服务实例使用的租约持有者标识。
    pub fn lease_owner(&self) -> &str {
        &self.lease_owner
    }

    /// 创建等待执行的任务记录，进度为 0。
    pub async fn create(
        &self,
        job_type: JobType,
        title: &str,
        request_json: Option<&str>,
    ) -> Result<job::Model, AppError> {
        let now = self.clock.now().fixed_offset();
        let active = job::ActiveModel {
            job_type: Set(job_type.code()),
            status: Set(JobStatus::Pending.code()),
            title: Set(title.to_owned()),
            progress: Set(0),
            request_json: Set(request_json.map(str::to_owned)),
            result_json: Set(None),
            error_message: Set(None),
            attempts: Set(0),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        active.insert(&self.db).await.map_err(map_db_error)
    }

    /// 查询任务，不存在时返回 `JOB_NOT_FOUND`。
    pub async fn require_job(&self, job_id: i64) -> Result<job::Model, AppError> {
        job::Entity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))
    }

    /// 领取任务：把等待中任务原子地切换到运行中，累加一次尝试并写入租约到期时间。
    ///
    /// 返回 Some(attempts) 表示本次调用抢到了任务，attempts 是累计领取次数（含本次），
    /// 由调用方与 job_queue.retry_count 比较决定是否继续执行；
    /// 返回 None 表示任务已被其他执行者领取，或已经进入终态。
    ///
    /// 租约为 None 时不写入到期时间，适用于不依赖崩溃恢复的同步调用。
    pub async fn claim(
        &self,
        job_id: i64,
        progress: i32,
        lease: Option<std::time::Duration>,
    ) -> Result<Option<u32>, AppError> {
        let now = self.clock.now().fixed_offset();
        let lease_expires_at = lease.map(|lease| now + to_chrono_duration(lease));
        let lease_owner = lease.map(|_| self.lease_owner.to_string());
        let active = job::ActiveModel {
            status: Set(JobStatus::Running.code()),
            progress: Set(normalize_running_progress(progress)),
            error_message: Set(None),
            lease_expires_at: Set(lease_expires_at),
            lease_owner: Set(lease_owner),
            updated_at: Set(now),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .col_expr(
                job::Column::Attempts,
                Expr::col(job::Column::Attempts).add(1),
            )
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Pending.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected != 1 {
            return Ok(None);
        }
        let job = self.require_job(job_id).await?;
        Ok(Some(u32::try_from(job.attempts).unwrap_or(u32::MAX)))
    }

    /// 续租：延长运行中任务的租约到期时间，任务已不在运行中或被其他进程持有时返回 false。
    pub async fn renew_lease(
        &self,
        job_id: i64,
        lease: std::time::Duration,
    ) -> Result<bool, AppError> {
        let now = self.clock.now().fixed_offset();
        let active = job::ActiveModel {
            lease_expires_at: Set(Some(now + to_chrono_duration(lease))),
            updated_at: Set(now),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .filter(job::Column::LeaseOwner.eq(self.lease_owner()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 按任务主键与类型续租，条件额外包含当前进程的租约持有者标识。
    pub async fn renew_lease_owned(
        &self,
        job_id: i64,
        job_type: JobType,
        lease: std::time::Duration,
    ) -> Result<bool, AppError> {
        let now = self.clock.now().fixed_offset();
        let active = job::ActiveModel {
            lease_expires_at: Set(Some(now + to_chrono_duration(lease))),
            updated_at: Set(now),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::JobType.eq(job_type.code()))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .filter(job::Column::LeaseOwner.eq(self.lease_owner()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 回收租约失效的运行中任务：退回等待中并清空租约，attempts 保留。
    ///
    /// 租约为空说明执行者没有写入租约，按已失联处理；lookback 限制回收窗口，
    /// 早于窗口的任务不再自动重投，交由运维判定。返回被退回的任务数。
    pub async fn requeue_expired_running(
        &self,
        lookback: Option<std::time::Duration>,
    ) -> Result<u64, AppError> {
        let now = self.clock.now().fixed_offset();
        let active = job::ActiveModel {
            status: Set(JobStatus::Pending.code()),
            progress: Set(0),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(now),
            ..Default::default()
        };
        let mut query = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            // RustupSync 的 job 行只是同步任务镜像，真实进度在 rustup_sync_task 表。
            .filter(job::Column::JobType.ne(JobType::RustupSync.code()))
            .filter(
                Condition::any()
                    .add(job::Column::LeaseExpiresAt.is_null())
                    .add(job::Column::LeaseExpiresAt.lt(now)),
            );
        if let Some(lookback) = lookback {
            query = query.filter(job::Column::CreatedAt.gte(now - to_chrono_duration(lookback)));
        }
        let result = query.exec(&self.db).await.map_err(map_db_error)?;
        Ok(result.rows_affected)
    }

    /// 更新运行中任务进度，非运行中任务忽略。
    pub async fn update_progress(&self, job_id: i64, progress: i32) -> Result<(), AppError> {
        let active = job::ActiveModel {
            progress: Set(normalize_progress(progress)),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    /// 将运行中任务标记为成功，进度置 100。
    pub async fn mark_success(
        &self,
        job_id: i64,
        result_json: Option<&str>,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Success.code()),
            progress: Set(PROGRESS_MAX),
            result_json: Set(result_json.map(str::to_owned)),
            error_message: Set(None),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        self.transition_from_running(job_id, active).await
    }

    /// 将运行中任务标记为失败，进度置 100。
    pub async fn mark_failed(
        &self,
        job_id: i64,
        error_message: &str,
        result_json: Option<&str>,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Failed.code()),
            progress: Set(PROGRESS_MAX),
            result_json: Set(result_json.map(str::to_owned)),
            error_message: Set(Some(error_message.to_owned())),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        self.transition_from_running(job_id, active).await
    }

    /// 把运行中任务退回等待中以便重试：进度归零、保留 attempts、清空租约。
    ///
    /// error_message 记录本次失败原因，便于任务详情展示；任务已是终态时返回 false。
    pub async fn mark_pending_retry(
        &self,
        job_id: i64,
        error_message: &str,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Pending.code()),
            progress: Set(0),
            error_message: Set(Some(error_message.to_owned())),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 将等待中任务直接标记为失败，用于后台调度提交失败的兜底。
    pub async fn mark_pending_failed(
        &self,
        job_id: i64,
        error_message: &str,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Failed.code()),
            progress: Set(PROGRESS_MAX),
            error_message: Set(Some(error_message.to_owned())),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Pending.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 取消等待中或运行中任务，已是终态时返回 false。
    pub async fn mark_canceled(&self, job_id: i64) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Canceled.code()),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(
                job::Column::Status.is_in([JobStatus::Pending.code(), JobStatus::Running.code()]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 用业务状态快照覆盖任务状态，只更新类型一致的任务。
    pub async fn apply_snapshot(
        &self,
        job_id: i64,
        expected_type: JobType,
        status: JobStatus,
        progress: i32,
        result_json: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<(), AppError> {
        let active = job::ActiveModel {
            status: Set(status.code()),
            progress: Set(normalize_progress(progress)),
            result_json: Set(result_json.map(str::to_owned)),
            error_message: Set(error_message.map(str::to_owned)),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::JobType.eq(expected_type.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    /// 把当前进程持有租约的运行中任务退回等待中，供优雅停机与处理器 panic 重试使用。
    ///
    /// 只匹配 id、类型、状态 Running 且租约持有者为当前进程，避免误改其他实例的任务；
    /// 返回 false 表示任务已不在本进程的运行中状态（已成功、已重试或未领取）。
    pub async fn requeue_owned_running(
        &self,
        job_id: i64,
        job_type: JobType,
        error_message: &str,
    ) -> Result<bool, AppError> {
        self.requeue_owned_running_with_attempts(job_id, job_type, error_message, false)
            .await
    }

    /// 把因停机中断的运行中任务退回待执行，并回退领取时自增的 attempts。
    ///
    /// 停机中断不算一次业务失败，保留原有重试预算，使立即重启后的启动恢复仍可重投。
    /// 只匹配当前进程持有的 Running 任务，条件与 requeue_owned_running 相同。
    pub async fn requeue_owned_running_rollback(
        &self,
        job_id: i64,
        job_type: JobType,
        error_message: &str,
    ) -> Result<bool, AppError> {
        self.requeue_owned_running_with_attempts(job_id, job_type, error_message, true)
            .await
    }

    async fn requeue_owned_running_with_attempts(
        &self,
        job_id: i64,
        job_type: JobType,
        error_message: &str,
        rollback_attempt: bool,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Pending.code()),
            progress: Set(0),
            error_message: Set(Some(error_message.to_owned())),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        let query = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::JobType.eq(job_type.code()))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .filter(job::Column::LeaseOwner.eq(self.lease_owner()));
        let result = if rollback_attempt {
            query
                .col_expr(
                    job::Column::Attempts,
                    Expr::col(job::Column::Attempts).sub(1),
                )
                .exec(&self.db)
                .await
                .map_err(map_db_error)?
        } else {
            query.exec(&self.db).await.map_err(map_db_error)?
        };
        Ok(result.rows_affected == 1)
    }

    /// 把当前进程持有租约的运行中任务写成失败终态，供处理器 panic 且重试预算用尽时兜底。
    pub async fn mark_failed_owned_running(
        &self,
        job_id: i64,
        job_type: JobType,
        error_message: &str,
    ) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Failed.code()),
            progress: Set(PROGRESS_MAX),
            error_message: Set(Some(error_message.to_owned())),
            lease_expires_at: Set(None),
            lease_owner: Set(None),
            updated_at: Set(self.clock.now().fixed_offset()),
            ..Default::default()
        };
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::JobType.eq(job_type.code()))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .filter(job::Column::LeaseOwner.eq(self.lease_owner()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    /// 判断状态是否为终态；未知状态码视为非终态。
    pub fn is_terminal(status: i32) -> bool {
        JobStatus::from_code(status).is_ok_and(JobStatus::is_terminal)
    }

    async fn transition_from_running(
        &self,
        job_id: i64,
        active: job::ActiveModel,
    ) -> Result<bool, AppError> {
        let result = job::Entity::update_many()
            .set(active)
            .filter(job::Column::Id.eq(job_id))
            .filter(job::Column::Status.eq(JobStatus::Running.code()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }
}

/// 把标准库时长转换为 chrono 时长；超出可表示范围时按 1 天处理，避免溢出。
fn to_chrono_duration(duration: std::time::Duration) -> chrono::Duration {
    chrono::Duration::from_std(duration).unwrap_or_else(|_| chrono::Duration::days(1))
}

/// 运行中进度限制在 1..=99。
fn normalize_running_progress(progress: i32) -> i32 {
    progress.clamp(RUNNING_PROGRESS_MIN, RUNNING_PROGRESS_MAX)
}

/// 通用进度限制在 0..=100。
fn normalize_progress(progress: i32) -> i32 {
    progress.clamp(0, PROGRESS_MAX)
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "任务状态迁移失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_progress_is_clamped_between_one_and_ninety_nine() {
        assert_eq!(normalize_running_progress(0), 1);
        assert_eq!(normalize_running_progress(42), 42);
        assert_eq!(normalize_running_progress(100), 99);
    }

    #[test]
    fn general_progress_is_clamped_between_zero_and_one_hundred() {
        assert_eq!(normalize_progress(-5), 0);
        assert_eq!(normalize_progress(60), 60);
        assert_eq!(normalize_progress(180), 100);
    }

    #[test]
    fn local_semantics() {
        assert!(JobLifecycle::is_terminal(JobStatus::Success.code()));
        assert!(JobLifecycle::is_terminal(JobStatus::Failed.code()));
        assert!(JobLifecycle::is_terminal(JobStatus::Canceled.code()));
        assert!(!JobLifecycle::is_terminal(JobStatus::Pending.code()));
        assert!(!JobLifecycle::is_terminal(JobStatus::Running.code()));
        assert!(!JobLifecycle::is_terminal(999));
    }
}
