//! rustup 仓库异步导出任务路由。
//!
//! 本模块实现 RustupExportTaskController 的 4 个端点：创建任务、查询任务、
//! 下载主产物与下载单个产物。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use cratestack_common::ApiResult;
use cratestack_platform::job::JobView;
use cratestack_rustup::export_task::{
    CreateRustupExportTaskRequest, RustupExportTaskResult, RustupExportTaskService,
};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{
    ApiBuildArtifactBinary, ApiJobResult, ApiOk, ApiTaskArtifactBinary,
};
use crate::routes::cargo_repository::bundle_response;
use crate::state::AppState;

/// 组装 rustup 导出任务路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(create_task))
        .utoipa(routes!(get_task))
        .utoipa(routes!(download_task))
        .utoipa(routes!(download_artifact))
}

/// 创建导出任务：`POST /api/rustup/export-tasks`。
#[utoipa::path(
    post,
    path = "/api/rustup/export-tasks",
    operation_id = "createRustupExportTask",
    tag = "rustup 导出",
    summary = "创建 rustup 导出任务",
    description = "`mode` 取 1 全量、2 指定版本；`maxVolumeSizeBytes` 不得小于 64 MiB。",
    request_body(content = ref("#/components/schemas/CreateRustupExportTaskRequest")),
    responses(ApiOk<JobView>)
)]
async fn create_task(
    State(state): State<Arc<AppState>>,
    request: Option<Json<CreateRustupExportTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .create_task(request.map(|Json(value)| value))
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询导出任务：`GET /api/rustup/export-tasks/{jobId}`。
#[utoipa::path(
    get,
    path = "/api/rustup/export-tasks/{job_id}",
    operation_id = "getRustupExportTask",
    tag = "rustup 导出",
    summary = "查询 rustup 导出任务",
    description = "返回任务状态、进度与 `RustupExportTaskResult` 结果快照；`resultJson` 为 JSON 字符串，解析后结构见该 schema。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
    ),
    responses(ApiJobResult<RustupExportTaskResult>)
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

/// 下载任务主产物：`GET /api/rustup/export-tasks/{jobId}/download`。
#[utoipa::path(
    get,
    path = "/api/rustup/export-tasks/{job_id}/download",
    operation_id = "downloadRustupExportTask",
    tag = "rustup 导出",
    summary = "下载 rustup 导出产物",
    description = "单卷任务返回离线包，多卷任务返回集合清单。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
    ),
    responses(ApiTaskArtifactBinary)
)]
async fn download_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = service(&state)?
        .download_task(job_id)
        .await
        .map_err(ApiError::from)?;
    bundle_response(file.path, file.file_name, file.etag, &headers).await
}

/// 下载任务单个产物。
#[utoipa::path(
    get,
    path = "/api/rustup/export-tasks/{job_id}/artifacts/{file_name}/download",
    operation_id = "downloadRustupExportArtifact",
    tag = "rustup 导出",
    summary = "下载 rustup 导出任务指定产物",
    description = "按产物文件名下载单卷离线包或集合清单。",
    params(
        ("job_id" = i64, Path, description = "任务 ID"),
        ("file_name" = String, Path, description = "产物文件名"),
    ),
    responses(ApiBuildArtifactBinary)
)]
async fn download_artifact(
    State(state): State<Arc<AppState>>,
    Path((job_id, file_name)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = service(&state)?
        .download_artifact(job_id, &file_name)
        .await
        .map_err(ApiError::from)?;
    bundle_response(file.path, file.file_name, file.etag, &headers).await
}

/// 取导出任务服务。
fn service(state: &AppState) -> Result<RustupExportTaskService, ApiError> {
    let database = state.require_database()?.clone();
    let sha256_cache = state.sha256_cache(&database);
    Ok(RustupExportTaskService::new(
        database,
        state.storage().clone(),
        state.config(),
        Arc::clone(state.export_capacity()),
    )
    .with_sha256_cache(sha256_cache)
    .with_queue(state.job_queue().cloned()))
}
