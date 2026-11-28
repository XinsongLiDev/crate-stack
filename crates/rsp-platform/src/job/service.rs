//! 任务域服务：任务列表与详情查询。
//!
//! 业务规则对齐 Java 版 `JobServiceImpl`：按创建时间倒序、`type` 可选过滤、
//! 查不到返回 `JOB_NOT_FOUND`。

use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_infra::entity::job;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
};

use super::model::{JobType, JobView};

/// 任务域服务。
#[derive(Debug, Clone)]
pub struct JobService {
    db: DatabaseConnection,
}

impl JobService {
    /// 由数据库连接构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 分页列出任务，按创建时间倒序。
    pub async fn list(
        &self,
        page: u64,
        size: u64,
        job_type: Option<i32>,
    ) -> Result<PageResult<JobView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        if let Some(value) = job_type {
            JobType::from_code(value)?;
        }

        let mut query = job::Entity::find();
        if let Some(value) = job_type {
            query = query.filter(job::Column::JobType.eq(value));
        }
        let paginator = query
            .order_by_desc(job::Column::CreatedAt)
            .order_by_desc(job::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(JobView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询单个任务。
    pub async fn get(&self, job_id: i64) -> Result<JobView, AppError> {
        let model = job::Entity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::JobNotFound))?;
        Ok(JobView::from_model(&model))
    }
}

/// 将数据库错误映射为统一内部错误，保留诊断信息用于日志。
fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
