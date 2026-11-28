//! 本地扫描路由：配置查询、三类扫描、任务创建/查询/取消。
//!
//! 对齐 Java 版 `LocalScanController`。扫描类型与状态均使用稳定 `int code`。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_cargo::{
    CreateLocalScanTaskRequest, LocalScanConfigResponse, LocalScanRequest, LocalScanResponse,
    LocalScanService,
};
use rsp_common::ApiResult;
use rsp_platform::job::JobView;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 组装本地扫描路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/local-scans/config", get(get_config))
        .route("/api/local-scans/import-inbox", post(scan_import_inbox))
        .route("/api/local-scans/rebuild-metadata", post(rebuild_metadata))
        .route(
            "/api/local-scans/storage-reconcile",
            post(reconcile_storage),
        )
        .route("/api/local-scans/tasks", post(create_task))
        .route("/api/local-scans/tasks/{job_id}", get(get_task))
        .route("/api/local-scans/tasks/{job_id}/cancel", post(cancel_task))
}

fn service(state: &AppState) -> Result<LocalScanService, ApiError> {
    Ok(LocalScanService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    )
    .with_queue(state.job_queue().cloned()))
}

/// 查询本地扫描配置。
async fn get_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<LocalScanConfigResponse>>, ApiError> {
    let response = service(&state)?.config_view().map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 扫描导入收件箱。
async fn scan_import_inbox(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .scan_import_inbox(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 重建本地元数据。
async fn rebuild_metadata(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .rebuild_metadata(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 对齐正式存储。
async fn reconcile_storage(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .reconcile_storage(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 创建本地扫描后台任务。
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
