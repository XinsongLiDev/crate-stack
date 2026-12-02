//! Cargo 仓库管理端路由：离线包导出/导入/打包与异步导出任务。
//!
//! 对齐 Java 版 `CargoRepositoryBundleController` 与 `CargoExportTaskController`。
//! 导出、打包与下载直接返回二进制流，导入与任务查询返回统一响应包装。

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_cargo::{
    ArtifactImportResponse, BUNDLE_CONTENT_TYPE, CargoExportTaskService,
    CargoRepositoryExportSelection, CargoRepositoryExportService, CargoRepositoryImportService,
    CreateCargoExportTaskRequest, ExportFile, normalize_registry_code,
};
use rsp_common::{ApiResult, ErrorCode};
use rsp_platform::job::JobView;
use serde::Deserialize;

use crate::error::ApiError;
use crate::file_response::{FileResponse, build_file_response};
use crate::middleware::current_request_id;
use crate::multipart_stream::{
    cleanup_temp_directory, create_temp_directory, stream_named_field_to_file,
    stream_named_fields_to_directory,
};
use crate::state::AppState;

/// 导出查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportQuery {
    /// 只导出指定 crate 名称。
    pub package_name: Option<String>,
    /// 只导出指定 crate 版本。
    pub package_version: Option<String>,
    /// 只导出指定来源，取值 1..=6。
    pub source: Option<i32>,
    /// 严格模式，缺省为 true。
    pub strict: Option<bool>,
}

/// 组装 Cargo 仓库管理端路由。
///
/// 上传体积上限由调用方通过 `DefaultBodyLimit` 覆盖。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/cargo-repositories/{registry_code}/export",
            get(export_bundle),
        )
        .route(
            "/api/cargo-repositories/{registry_code}/import",
            post(import_bundle),
        )
        .route(
            "/api/cargo-repositories/{registry_code}/bundles/pack",
            post(pack_bundle),
        )
        .route(
            "/api/cargo-repositories/export-tasks",
            post(create_export_task),
        )
        .route(
            "/api/cargo-repositories/export-tasks/{job_id}",
            get(get_export_task),
        )
        .route(
            "/api/cargo-repositories/export-tasks/{job_id}/download",
            get(download_export_task),
        )
        .route(
            "/api/cargo-repositories/export-tasks/{job_id}/artifacts/{file_name}/download",
            get(download_export_artifact),
        )
}

/// 请求体上限层，用于覆盖 axum 默认的 2 MiB 限制。
pub fn body_limit_layer(limit_bytes: u64) -> DefaultBodyLimit {
    DefaultBodyLimit::max(usize::try_from(limit_bytes).unwrap_or(usize::MAX))
}

/// 导出离线包：`GET /api/cargo-repositories/{registryCode}/export`。
async fn export_bundle(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    Query(query): Query<ExportQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let registry_code = normalize_registry_code(&registry_code).map_err(ApiError::from)?;
    let service = CargoRepositoryExportService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    );
    let selection = CargoRepositoryExportSelection {
        registry_code: Some(registry_code),
        package_name: query.package_name,
        package_version: query.package_version,
        source: query.source,
        strict: query.strict,
    };
    let bundle = service
        .create_bundle(selection)
        .await
        .map_err(ApiError::from)?;
    let path = state
        .storage()
        .resolve(FsPath::new(&bundle.relative_path))
        .map_err(ApiError::from)?;
    bundle_response(path, bundle.file_name, None, &headers).await
}

/// 导入离线包：`POST /api/cargo-repositories/{registryCode}/import`。
///
/// multipart 字段名固定为 `file`。
async fn import_bundle(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<ArtifactImportResponse>>, ApiError> {
    let registry_code = normalize_registry_code(&registry_code).map_err(ApiError::from)?;
    let root = state
        .storage()
        .resolve(FsPath::new("tmp/cargo-import"))
        .map_err(ApiError::from)?;
    let directory = create_temp_directory(&root).await?;
    let path = directory.join("bundle.zip");
    let written = stream_named_field_to_file(&mut multipart, "file", &path).await;
    let response = match written {
        Ok(0) => {
            cleanup_temp_directory(&directory).await;
            Err(ApiError::new(ErrorCode::UploadFileEmpty))
        }
        Ok(_) => {
            let service = CargoRepositoryImportService::new(
                state.require_database()?.clone(),
                state.storage().clone(),
                state.config().cargo.import.clone(),
            );
            let result = service
                .import_bundle_from_path(path.clone(), &registry_code)
                .await
                .map_err(ApiError::from);
            let _ = tokio::fs::remove_dir_all(&directory).await;
            result
        }
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&directory).await;
            Err(error)
        }
    }?;
    crate::search_cache::invalidate_cargo_import(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 打包离线包：`POST /api/cargo-repositories/{registryCode}/bundles/pack`。
///
/// multipart 字段名固定为 `files`，可重复出现。
async fn pack_bundle(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Response, ApiError> {
    let registry_code = normalize_registry_code(&registry_code).map_err(ApiError::from)?;
    let root = state
        .storage()
        .resolve(FsPath::new("tmp/cargo-pack-upload"))
        .map_err(ApiError::from)?;
    let directory = create_temp_directory(&root).await?;
    let upload = stream_named_fields_to_directory(&mut multipart, "files", &directory).await;
    let result = async {
        let entries = upload?;
        if entries.is_empty() {
            return Err(ApiError::new(ErrorCode::CargoRepositoryPackEmpty));
        }
        let files: Vec<(String, std::path::PathBuf)> = entries
            .into_iter()
            .map(|(name, path, _written)| (name, path))
            .collect();
        let service = CargoRepositoryExportService::new(
            state.require_database()?.clone(),
            state.storage().clone(),
            Arc::clone(state.export_capacity()),
        );
        let bundle = service
            .pack(Some(&registry_code), files)
            .await
            .map_err(ApiError::from)?;
        let path = state
            .storage()
            .resolve(FsPath::new(&bundle.relative_path))
            .map_err(ApiError::from)?;
        Ok((path, bundle.file_name))
    }
    .await;
    cleanup_temp_directory(&directory).await;
    let (path, file_name) = result?;
    bundle_response(path, file_name, None, &headers).await
}

/// 创建导出任务：`POST /api/cargo-repositories/export-tasks`。
async fn create_export_task(
    State(state): State<Arc<AppState>>,
    request: Option<Json<CreateCargoExportTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let request = request.map(|Json(value)| value);
    let view = export_task_service(&state)?
        .create_task(request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询导出任务：`GET /api/cargo-repositories/export-tasks/{jobId}`。
async fn get_export_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = export_task_service(&state)?
        .get_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 下载导出任务主包：`GET /api/cargo-repositories/export-tasks/{jobId}/download`。
async fn download_export_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = export_task_service(&state)?
        .download_task(job_id)
        .await
        .map_err(ApiError::from)?;
    export_file_response(file, &headers).await
}

/// 下载导出任务中的单个制品。
async fn download_export_artifact(
    State(state): State<Arc<AppState>>,
    Path((job_id, file_name)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = export_task_service(&state)?
        .download_artifact(job_id, &file_name)
        .await
        .map_err(ApiError::from)?;
    export_file_response(file, &headers).await
}

/// 取导出任务服务。
fn export_task_service(state: &AppState) -> Result<CargoExportTaskService, ApiError> {
    Ok(CargoExportTaskService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    )
    .with_queue(state.job_queue().cloned()))
}

/// 输出离线包二进制响应。
pub(crate) async fn bundle_response(
    path: PathBuf,
    file_name: String,
    etag: Option<String>,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let response = FileResponse::from_path(path, file_name, BUNDLE_CONTENT_TYPE, false, etag)
        .await
        .map_err(ApiError::from)?;
    build_file_response(response, headers)
        .await
        .map_err(ApiError::from)
}

/// 输出导出任务文件响应，保留任务结果里的 ETag。
async fn export_file_response(file: ExportFile, headers: &HeaderMap) -> Result<Response, ApiError> {
    bundle_response(file.path, file.file_name, file.etag, headers).await
}

/// 把 multipart 解析失败映射成统一的请求错误。
pub(crate) fn multipart_error(error: axum::extract::multipart::MultipartError) -> ApiError {
    tracing::warn!(error = %error, "解析 multipart 请求失败");
    ApiError::with_message(ErrorCode::CargoRequestInvalid, error.body_text())
}
