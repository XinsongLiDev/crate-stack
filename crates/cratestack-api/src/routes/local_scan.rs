//! 本地扫描路由：配置查询、三类扫描、任务创建/查询/取消。
//!
//! 扫描类型与状态均使用稳定 `int code`。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use cratestack_cargo::{
    CreateLocalScanTaskRequest, LocalScanConfigResponse, LocalScanRequest, LocalScanResponse,
    LocalScanService,
};
use cratestack_common::ApiResult;
use cratestack_platform::job::JobView;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::ApiOk;
use crate::state::AppState;

/// 组装本地扫描路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(get_config))
        .utoipa(routes!(scan_import_inbox))
        .utoipa(routes!(rebuild_metadata))
        .utoipa(routes!(reconcile_storage))
        .utoipa(routes!(create_task))
        .utoipa(routes!(get_task))
        .utoipa(routes!(cancel_task))
}

fn service(state: &AppState) -> Result<LocalScanService, ApiError> {
    crate::local_scan_support::build_service(state)
}

/// 查询本地扫描配置。
#[utoipa::path(
    get,
    path = "/api/local-scans/config",
    operation_id = "getLocalScanConfig",
    tag = "本地扫描",
    summary = "查询本地扫描配置",
    description = "返回启用状态、收件箱根目录、存储根目录及其可用性（是否存在、是否含 cargo/ 与 rustup/ 子目录）、固定延迟与单次最大文件数。",
    responses(ApiOk<LocalScanConfigResponse>)
)]
async fn get_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<LocalScanConfigResponse>>, ApiError> {
    let response = service(&state)?
        .config_view()
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 扫描导入收件箱。
#[utoipa::path(
    post,
    path = "/api/local-scans/import-inbox",
    operation_id = "scanImportInbox",
    tag = "本地扫描",
    summary = "扫描导入收件箱",
    description = "同步扫描 `cargo-crates`、`cargo-bundles`、`rustup-files`、`rustup-snapshots` 四个子目录。",
    request_body(content = ref("#/components/schemas/LocalScanRequest")),
    responses(ApiOk<LocalScanResponse>)
)]
async fn scan_import_inbox(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let result = service(&state)?.scan_import_inbox(&request).await;
    crate::search_cache::invalidate_local_scan(&state);
    let response = result.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 重建本地元数据。
#[utoipa::path(
    post,
    path = "/api/local-scans/rebuild-metadata",
    operation_id = "rebuildLocalMetadata",
    tag = "本地扫描",
    summary = "重建元数据",
    description = "扫描存储目录，按实际文件重建版本与制品记录。",
    request_body(content = ref("#/components/schemas/LocalScanRequest")),
    responses(ApiOk<LocalScanResponse>)
)]
async fn rebuild_metadata(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let result = service(&state)?.rebuild_metadata(&request).await;
    crate::search_cache::invalidate_local_scan(&state);
    let response = result.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 对齐正式存储。
#[utoipa::path(
    post,
    path = "/api/local-scans/storage-reconcile",
    operation_id = "reconcileStorage",
    tag = "本地扫描",
    summary = "存储对账",
    description = "比对数据库记录与磁盘文件，报告缺失与孤儿文件。",
    request_body(content = ref("#/components/schemas/LocalScanRequest")),
    responses(ApiOk<LocalScanResponse>)
)]
async fn reconcile_storage(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let result = service(&state)?.reconcile_storage(&request).await;
    crate::search_cache::invalidate_local_scan(&state);
    let response = result.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 创建本地扫描后台任务。
#[utoipa::path(
    post,
    path = "/api/local-scans/tasks",
    operation_id = "createLocalScanTask",
    tag = "本地扫描",
    summary = "创建本地扫描任务",
    description = "`scanType` 取 1 导入收件箱、2 元数据重建、3 存储对账；后台任务执行。",
    request_body(content = ref("#/components/schemas/CreateLocalScanTaskRequest")),
    responses(ApiOk<JobView>)
)]
async fn create_task(
    State(state): State<Arc<AppState>>,
    request: Option<Json<CreateLocalScanTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let request = request.map(|Json(value)| value);
    let view = service(&state)?
        .create_task(request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询本地扫描任务。
#[utoipa::path(
    get,
    path = "/api/local-scans/tasks/{job_id}",
    operation_id = "getLocalScanTask",
    tag = "本地扫描",
    summary = "查询本地扫描任务",
    description = "返回任务状态与 `LocalScanResponse` 结果快照。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
    ),
    responses(ApiOk<JobView>)
)]
async fn get_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .get_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 取消本地扫描任务。
#[utoipa::path(
    post,
    path = "/api/local-scans/tasks/{job_id}/cancel",
    operation_id = "cancelLocalScanTask",
    tag = "本地扫描",
    summary = "取消本地扫描任务",
    description = "仅对排队中或运行中的任务生效。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
    ),
    responses(ApiOk<JobView>)
)]
async fn cancel_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .cancel_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
