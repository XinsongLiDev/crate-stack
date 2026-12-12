//! rustup 仓库异步导出任务路由。
//!
//! 本模块实现 RustupExportTaskController 的 4 个端点：创建任务、查询任务、
//! 下载主产物与下载单个产物。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use rsp_common::ApiResult;
use rsp_platform::job::JobView;
use rsp_rustup::export_task::{CreateRustupExportTaskRequest, RustupExportTaskService};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, file, int64, integer, job_view_with_result, json_body, obj, ok, only, op,
    path_id, path_param, reference, string, with_ok,
};
use crate::routes::cargo_repository::bundle_response;
use crate::state::AppState;

/// 组装 rustup 导出任务路由。
pub fn routes() -> DocumentedRoutes {
    let selection = obj(&[("version", string()), ("channel", string())], &[]);
    let create = obj(
        &[
            ("mode", integer()),
            ("versions", array(string())),
            ("versionSelections", array(selection)),
            ("downloadedOnly", boolean()),
            ("includeReleaseCatalog", boolean()),
            ("includeChannelPointers", boolean()),
            ("maxVolumeSizeBytes", int64()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/rustup/export-tasks",
            post(create_task),
            vec![op(
                HttpMethod::Post,
                "createRustupExportTask",
                "rustup 导出",
                "创建 rustup 导出任务",
                "`mode` 取 1 全量、2 指定版本；`maxVolumeSizeBytes` 不得小于 64 MiB。",
                vec![],
                Some(json_body(create, false)),
                with_ok(ok(Some(reference("JobView")))),
            )],
        )
        .documented(
            "/api/rustup/export-tasks/{job_id}",
            get(get_task),
            vec![op(
                HttpMethod::Get,
                "getRustupExportTask",
                "rustup 导出",
                "查询 rustup 导出任务",
                "返回任务状态、进度与 `RustupExportTaskResult` 结果快照；`resultJson` 为 JSON 字符串，解析后结构见该 schema。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(job_view_with_result(Some("RustupExportTaskResult"))))),
            )],
        )
        .documented(
            "/api/rustup/export-tasks/{job_id}/download",
            get(download_task),
            vec![op(
                HttpMethod::Get,
                "downloadRustupExportTask",
                "rustup 导出",
                "下载 rustup 导出产物",
                "单卷任务返回离线包，多卷任务返回集合清单。",
                vec![path_id("job_id", "任务 ID")],
                None,
                only(file("任务产物二进制流")),
            )],
        )
        .documented(
            "/api/rustup/export-tasks/{job_id}/artifacts/{file_name}/download",
            get(download_artifact),
            vec![op(
                HttpMethod::Get,
                "downloadRustupExportArtifact",
                "rustup 导出",
                "下载 rustup 导出任务指定产物",
                "按产物文件名下载单卷离线包或集合清单。",
                vec![
                    path_id("job_id", "任务 ID"),
                    path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            )],
        )
}

/// 创建导出任务：`POST /api/rustup/export-tasks`。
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
    Ok(RustupExportTaskService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config(),
        Arc::clone(state.export_capacity()),
    )
    .with_queue(state.job_queue().cloned()))
}
