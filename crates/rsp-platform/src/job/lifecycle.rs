//! 任务生命周期服务：job 表状态迁移的唯一入口。
//!
//! 业务规则对齐 Java 版 `JobLifecycleServiceImpl`：
//!
//! - 所有迁移都以条件更新（WHERE status = ...）为准，返回值表示本次调用是否真正改变状态；
//! - 重复回调、并发取消不会覆盖已进入终态的任务；
//! - 运行中进度限制在 1..=99，通用进度限制在 0..=100；
//! - `apply_snapshot` 只覆盖声明类型一致的任务。

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::job;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};

use super::model::{JobStatus, JobType};

/// 运行中进度下限。
const RUNNING_PROGRESS_MIN: i32 = 1;
/// 运行中进度上限。
const RUNNING_PROGRESS_MAX: i32 = 99;
/// 终态进度。
const PROGRESS_MAX: i32 = 100;

/// 任务生命周期服务。
#[derive(Debug, Clone)]
pub struct JobLifecycle {
    db: DatabaseConnection,
}

impl JobLifecycle {
    /// 由数据库连接构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 创建等待执行的任务记录，进度为 0。
    pub async fn create(
        &self,
        job_type: JobType,
        title: &str,
        request_json: Option<&str>,
    ) -> Result<job::Model, AppError> {
        let now = Utc::now().fixed_offset();
        let active = job::ActiveModel {
            job_type: Set(job_type.code()),
            status: Set(JobStatus::Pending.code()),
            title: Set(title.to_owned()),
            progress: Set(0),
            request_json: Set(request_json.map(str::to_owned)),
            result_json: Set(None),
            error_message: Set(None),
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
            .ok_or_else(|| AppError::new(ErrorCode::JobNotFound))
    }

    /// 将等待中任务标记为运行中，进度限制在 1..=99。
    pub async fn mark_running(&self, job_id: i64, progress: i32) -> Result<bool, AppError> {
        let active = job::ActiveModel {
            status: Set(JobStatus::Running.code()),
            progress: Set(normalize_running_progress(progress)),
            error_message: Set(None),
            updated_at: Set(Utc::now().fixed_offset()),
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

    /// 更新运行中任务进度，非运行中任务忽略。
    pub async fn update_progress(&self, job_id: i64, progress: i32) -> Result<(), AppError> {
        let active = job::ActiveModel {
            progress: Set(normalize_progress(progress)),
            updated_at: Set(Utc::now().fixed_offset()),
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
            updated_at: Set(Utc::now().fixed_offset()),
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
            updated_at: Set(Utc::now().fixed_offset()),
            ..Default::default()
        };
        self.transition_from_running(job_id, active).await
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
            updated_at: Set(Utc::now().fixed_offset()),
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
            updated_at: Set(Utc::now().fixed_offset()),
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
            updated_at: Set(Utc::now().fixed_offset()),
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
    fn terminal_statuses_match_java_semantics() {
        assert!(JobLifecycle::is_terminal(JobStatus::Success.code()));
        assert!(JobLifecycle::is_terminal(JobStatus::Failed.code()));
        assert!(JobLifecycle::is_terminal(JobStatus::Canceled.code()));
        assert!(!JobLifecycle::is_terminal(JobStatus::Pending.code()));
        assert!(!JobLifecycle::is_terminal(JobStatus::Running.code()));
        assert!(!JobLifecycle::is_terminal(999));
    }
}
