//! 任务域路由：任务列表与详情。
//!
//! 对齐 Java 版 `JobController` 的查询端点。`POST /api/jobs/rustup-sync` 依赖
//! rustup 同步任务实现，待 rustup 域迁移完成后挂载。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::job::{JobService, JobView};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 任务列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobQuery {
    pub page: Option<u64>,
    pub size: Option<u64>,
    /// 任务类型过滤，缺省不过滤。
    #[serde(rename = "type")]
    pub job_type: Option<i32>,
}

impl JobQuery {
    /// 规整后的页码与每页数量。
    pub fn normalized(&self) -> (u64, u64) {
        (
            rsp_common::normalize_page(self.page.unwrap_or(1)),
            rsp_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装任务域路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/jobs", get(list))
        .route("/api/jobs/{job_id}", get(get_job))
}

/// 取任务域服务。
fn service(state: &AppState) -> Result<JobService, ApiError> {
    Ok(JobService::new(state.require_database()?.clone()))
}

/// 分页列出任务。
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<JobQuery>,
) -> Result<Json<ApiResult<PageResult<JobView>>>, ApiError> {
    let (page, size) = query.normalized();
    let view = service(&state)?
        .list(page, size, query.job_type)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询单个任务。
async fn get_job(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?.get(job_id).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
