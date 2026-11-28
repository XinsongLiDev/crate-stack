//! 任务域路由：任务列表、详情与 rustup 同步任务创建。
//!
//! 对齐 Java 版 `JobController`：查询端点读 `job` 表；`POST /api/jobs/rustup-sync`
//! 先校验部署模式允许在线 rustup，再委托 rustup 同步任务服务创建任务，最后返回
//! 通用任务记录（与 Java 版一致，不返回同步任务视图）。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::job::{JobService, JobView};
use rsp_rustup::CreateRustupSyncTaskRequest;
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
        .route("/api/jobs/rustup-sync", post(create_rustup_sync))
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

/// 创建 rustup 同步任务并返回通用任务记录。
///
/// 先校验当前部署模式允许在线 rustup 同步（离线模式返回
/// `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`），再委托 rustup 同步任务服务落库与排队，
/// 最后按 Java 版语义返回 `job` 表记录。
async fn create_rustup_sync(
    State(state): State<Arc<AppState>>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    crate::routes::rustup_sync_task::ensure_online(&state).await?;
    let task = crate::routes::rustup_sync_task::service(&state)?
        .create_task(body.map(|Json(request)| request))
        .await
        .map_err(ApiError::from)?;
    let Some(job_id) = task.job_id else {
        return Err(ApiError::new(rsp_common::ErrorCode::JobNotFound));
    };
    let view = service(&state)?.get(job_id).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
