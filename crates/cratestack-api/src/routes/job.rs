//! 任务域路由：任务列表、详情与 rustup 同步任务创建。
//!
//! 查询端点读 `job` 表；`POST /api/jobs/rustup-sync`
//! 先校验部署模式允许在线 rustup，再委托 rustup 同步任务服务创建任务，最后返回
//! 通用任务记录（，不返回同步任务视图）。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::job::{JobService, JobView};
use cratestack_rustup::CreateRustupSyncTaskRequest;
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::params::Int32NoFormat;
use crate::openapi::responses::{ApiOk, ApiPage};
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
            cratestack_common::normalize_page(self.page.unwrap_or(1)),
            cratestack_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装任务域路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list))
        .utoipa(routes!(create_rustup_sync))
        .utoipa(routes!(get_job))
}

/// 取任务域服务。
fn service(state: &AppState) -> Result<JobService, ApiError> {
    Ok(JobService::new(state.require_database()?.clone()))
}

/// 分页列出任务。
#[utoipa::path(
    get,
    path = "/api/jobs",
    operation_id = "listJobs",
    tag = "任务",
    summary = "分页查询任务",
    description = "按创建时间倒序返回任务，`type` 为任务类型稳定 code。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
        ("type" = inline(Option<Int32NoFormat>), Query, description = "任务类型稳定 code"),
    ),
    responses(ApiPage<JobView>)
)]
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
#[utoipa::path(
    get,
    path = "/api/jobs/{job_id}",
    operation_id = "getJob",
    tag = "任务",
    summary = "查询任务详情",
    description = "返回任务状态、进度、请求快照与结果快照。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
    ),
    responses(ApiOk<JobView>)
)]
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
/// 最后按 本仓库语义返回 `job` 表记录。
#[utoipa::path(
    post,
    path = "/api/jobs/rustup-sync",
    operation_id = "createRustupSync",
    tag = "任务",
    summary = "创建 rustup 同步任务",
    description = "先校验部署模式允许在线 rustup 同步，再创建同步任务并排队执行，最后返回通用任务记录。",
    request_body(content = ref("#/components/schemas/CreateRustupSyncTaskRequest")),
    responses(ApiOk<JobView>)
)]
async fn create_rustup_sync(
    State(state): State<Arc<AppState>>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    crate::routes::rustup_sync_task::ensure_online(&state).await?;
    let task = state
        .rustup_sync_task_service()?
        .create_task(body.map(|Json(request)| request))
        .await
        .map_err(ApiError::from)?;
    let Some(job_id) = task.job_id else {
        return Err(ApiError::new(
            cratestack_common::ErrorCode::ArtifactFileNotFound,
        ));
    };
    let view = service(&state)?.get(job_id).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
