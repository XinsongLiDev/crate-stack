//! rustup 仓库级离线包路由：导出、导入、多卷导出与多卷上传会话。
//!
//! 本模块实现 RustupRepositoryBundleController 的 13 个端点。导出与下载直接返回
//! 二进制流；导入、多卷导出与导出预检返回统一响应包装。

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use cratestack_common::{ApiResult, ErrorCode};
use cratestack_platform::job::JobView;
use cratestack_rustup::bundle::{
    DEFAULT_RUSTUP_REPOSITORY_CODE, RustupExportPrecheck, RustupMultiVolumeUploadService,
    RustupMultiVolumeUploadSessionRequest, RustupMultiVolumeUploadSessionResponse,
    RustupRepositoryExportPlanner, RustupRepositoryExportSelection, RustupRepositoryExportService,
    RustupRepositoryImportSelection, RustupRepositoryMultiVolumeExportResponse,
    RustupRepositoryV2Importer, RustupSnapshotImportResponse, RustupVolumeChunkProgressResponse,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::multipart_stream::{
    stream_field_to_file, stream_named_field_to_file, stream_named_field_to_file_with_digest,
};
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::multipart::{MultipartFileBody, MultipartFilesBody};
use crate::openapi::responses::{ApiArray, ApiBuildArtifactBinary, ApiOk, ApiSingleVolumeTar};
use crate::routes::cargo_repository::{body_limit_layer, bundle_response, multipart_error};
use crate::state::AppState;
use utoipa_axum::routes;

/// 多卷导出单卷字节数默认值（4 GiB）。
const DEFAULT_MAX_VOLUME_SIZE_BYTES: i64 = 4_294_967_296;
/// 单卷字节数下限，与导出服务保持一致。
const MIN_VOLUME_SIZE_BYTES: i64 = 64 * 1024 * 1024;
/// 一次性导入临时目录。
const IMPORT_TEMP_DIRECTORY: &str = "tmp/rustup-import";

/// 导出查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportQuery {
    /// 是否仅导出已下载文件，缺省为 true。
    pub downloaded_only: Option<bool>,
}

/// 多卷导出查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiVolumeExportQuery {
    /// 是否仅导出已下载文件，缺省为 true。
    pub downloaded_only: Option<bool>,
    /// 单卷字节上限，缺省 4 GiB。
    pub max_volume_size_bytes: Option<i64>,
}

/// 组装 rustup 仓库离线包路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(create_upload_session))
        .utoipa(routes!(get_upload_session))
        .utoipa(routes!(upload_volume))
        .utoipa(routes!(get_volume_chunk_progress, discard_volume_chunks))
        .utoipa(routes!(upload_volume_chunk))
        .utoipa(routes!(complete_volume_chunks))
        .utoipa(routes!(complete_upload_session))
        .utoipa(routes!(export_bundle, export_bundle_with_selection))
        .utoipa(routes!(
            export_multi_volume,
            export_multi_volume_with_selection
        ))
        .utoipa(routes!(export_precheck))
        .utoipa(routes!(download_export_file))
        .utoipa(routes!(import_bundle))
        .utoipa(routes!(import_multi_volume))
}
/// 请求体上限层，覆盖 axum 默认的 2 MiB 限制。
pub fn rustup_bundle_body_limit_layer(limit_bytes: u64) -> DefaultBodyLimit {
    body_limit_layer(limit_bytes)
}

/// 校验 rustup 仓库编码，当前只支持 `rustup`。
fn normalize_repository_code(value: &str) -> Result<String, ApiError> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized != DEFAULT_RUSTUP_REPOSITORY_CODE {
        return Err(ApiError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 仓库当前只支持 rustup",
        ));
    }
    Ok(normalized)
}

/// 创建多卷上传会话。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions",
    operation_id = "createRustupMultivolumeSession",
    tag = "rustup 仓库包",
    summary = "创建多卷导入上传会话",
    description = "请求体携带多卷清单与导入选择；`uploadId` 由清单与选择的 SHA-256 派生，重复创建幂等。",
    params(("repository_code" = String, Path, description = "rustup 仓库编码，当前只支持 `rustup`")),
    request_body(content = ref("#/components/schemas/RustupMultiVolumeUploadSessionRequest")),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn create_upload_session(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    request: Option<Json<RustupMultiVolumeUploadSessionRequest>>,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let response = upload_service(&state)?
        .create_session(request.map(|Json(value)| value))
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 查询多卷上传会话。
#[utoipa::path(
    get,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}",
    operation_id = "getRustupMultivolumeSession",
    tag = "rustup 仓库包",
    summary = "查询多卷上传会话",
    description = "返回已上传卷索引与缺失卷清单。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID")
    ),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn get_upload_session(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id)): Path<(String, String)>,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let response = upload_service(&state)?
        .get_session(&upload_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 上传单个分卷，multipart 字段名固定为 `file`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}",
    operation_id = "uploadRustupVolume",
    tag = "rustup 仓库包",
    summary = "上传单个分卷",
    description = "按清单校验卷大小与 SHA-256，不匹配返回 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("volume_index" = i64, Path, description = "卷索引，从 0 开始")
    ),
    request_body(content = inline(MultipartFileBody), description = "分卷 tar 文件", content_type = "multipart/form-data"),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn upload_volume(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id, volume_index)): Path<(String, String, i32)>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let service = upload_service(&state)?;
    // 直接流式写进会话目录的暂存名，随后由服务层校验并原子改名；
    // 不再先落 tmp/rustup-volume-upload 再整卷复制，省掉一遍全量写盘。
    let path = service
        .volume_staging_path(&upload_id, volume_index)
        .await
        .map_err(ApiError::from)?;
    // 落盘与摘要共用同一遍数据：服务层直接拿这里算出的 SHA-256 比对，
    // 不再对整卷做第二次全量读。
    let streamed = stream_named_field_to_file_with_digest(&mut multipart, "file", &path).await;
    let result = match streamed {
        Ok((_, 0, _, _)) => Err(ApiError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "卷文件名或内容不合法",
        )),
        Ok((file_name, _, path, sha256)) => service
            .upload_volume(&upload_id, volume_index, &file_name, path, Some(sha256))
            .await
            .map_err(ApiError::from),
        Err(error) => Err(error),
    };
    if result.is_err() {
        // 服务层只在拿到文件后才负责删除；字段缺失、超限等早期失败要由这里兜底，
        // 否则会话目录里会残留 {index}.tar.part.tmp-{uuid}。
        if let Err(error) = tokio::fs::remove_file(&path).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %error, "清理 rustup 卷临时文件失败");
        }
    }
    let response = result?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 查询某卷的分片上传进度，供前端断点续传。
#[utoipa::path(
    get,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/chunks",
    operation_id = "getRustupVolumeChunkProgress",
    tag = "rustup 仓库包",
    summary = "查询分卷分片上传进度",
    description = "返回已落盘分片索引、已上传字节数与服务端分片大小，供断点续传跳过已完成分片。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("volume_index" = i64, Path, description = "卷索引，从 0 开始")
    ),
    responses(ApiOk<RustupVolumeChunkProgressResponse>)
)]
async fn get_volume_chunk_progress(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id, volume_index)): Path<(String, String, i32)>,
) -> Result<Json<ApiResult<RustupVolumeChunkProgressResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let response = upload_service(&state)?
        .volume_chunk_progress(&upload_id, volume_index)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 丢弃某卷的全部分片，重新开始一次分片上传。
#[utoipa::path(
    delete,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/chunks",
    operation_id = "discardRustupVolumeChunks",
    tag = "rustup 仓库包",
    summary = "丢弃分卷分片",
    description = "删除该卷已上传的全部分片，用于重新开始一次分片上传。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("volume_index" = i64, Path, description = "卷索引，从 0 开始")
    ),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn discard_volume_chunks(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id, volume_index)): Path<(String, String, i32)>,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let response = upload_service(&state)?
        .discard_volume_chunks(&upload_id, volume_index)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 上传某卷的单个分片，multipart 字段名固定为 `file`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/chunks/{chunk_index}",
    operation_id = "uploadRustupVolumeChunk",
    tag = "rustup 仓库包",
    summary = "上传分卷的单个分片",
    description = "分片大小由 chunk_upload.default_chunk_size 决定，索引从 0 开始；重复上传同一索引覆盖旧内容。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("volume_index" = i64, Path, description = "卷索引，从 0 开始"),
        ("chunk_index" = i64, Path, description = "分片索引，从 0 开始")
    ),
    request_body(content = inline(MultipartFileBody), description = "分片二进制内容", content_type = "multipart/form-data"),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn upload_volume_chunk(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id, volume_index, chunk_index)): Path<(String, String, i32, i32)>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let service = upload_service(&state)?;
    // 与其他上传端点一致：请求体直接流式写入会话目录的暂存名，服务层只负责原子改名。
    let path = service
        .volume_chunk_staging_path(&upload_id, volume_index, chunk_index)
        .await
        .map_err(ApiError::from)?;
    let streamed = stream_named_field_to_file(&mut multipart, "file", &path).await;
    let result = match streamed {
        Ok(0) => Err(ApiError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分片内容为空",
        )),
        Ok(_) => service
            .upload_volume_chunk(&upload_id, volume_index, chunk_index, path.clone())
            .await
            .map_err(ApiError::from),
        Err(error) => Err(error),
    };
    if result.is_err()
        && let Err(error) = tokio::fs::remove_file(&path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), error = %error, "清理 rustup 分片临时文件失败");
    }
    let response = result?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 合并某卷的全部分片并校验就位；只落盘，不触发导入。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/complete",
    operation_id = "completeRustupVolumeChunks",
    tag = "rustup 仓库包",
    summary = "合并分卷分片并就位",
    description = "按索引顺序合并分片，校验大小与 SHA-256 后落为 volumes/{index}.tar；不触发导入。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("volume_index" = i64, Path, description = "卷索引，从 0 开始")
    ),
    responses(ApiOk<RustupMultiVolumeUploadSessionResponse>)
)]
async fn complete_volume_chunks(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id, volume_index)): Path<(String, String, i32)>,
) -> Result<Json<ApiResult<RustupMultiVolumeUploadSessionResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let response = upload_service(&state)?
        .complete_volume_chunks(&upload_id, volume_index)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 提交多卷上传会话，执行导入。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/complete",
    operation_id = "completeRustupMultivolumeSession",
    tag = "rustup 仓库包",
    summary = "完成多卷导入",
    description = "全部卷上传后创建后台导入任务，返回任务视图；导入进度与结果通过 /api/jobs/{id} 查询。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("upload_id" = String, Path, description = "上传会话 ID")
    ),
    responses(ApiOk<JobView>)
)]
async fn complete_upload_session(
    State(state): State<Arc<AppState>>,
    Path((repository_code, upload_id)): Path<(String, String)>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let view = upload_service(&state)?
        .complete(&upload_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 导出单卷包：`GET /api/rustup-repositories/{repositoryCode}/export`。
#[utoipa::path(
    get,
    path = "/api/rustup-repositories/{repository_code}/export",
    operation_id = "exportRustupRepository",
    tag = "rustup 仓库包",
    summary = "导出 rustup 仓库单卷离线包",
    description = "查询参数控制是否仅导出已下载文件；结果直接以 tar 流下载。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("downloadedOnly" = Option<bool>, Query, description = "仅导出已下载文件，缺省 true")
    ),
    responses(ApiSingleVolumeTar)
)]
async fn export_bundle(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    Query(query): Query<ExportQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = RustupRepositoryExportSelection {
        downloaded_only: Some(query.downloaded_only.unwrap_or(true)),
        ..Default::default()
    };
    export_single_response(&state, &selection, &headers).await
}

/// 按请求体导出单卷包：`POST /api/rustup-repositories/{repositoryCode}/export`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/export",
    operation_id = "exportRustupRepositoryWithSelection",
    tag = "rustup 仓库包",
    summary = "按选择条件导出 rustup 仓库单卷离线包",
    description = "请求体为导出选择；`mode` 取 1 全量、2 指定版本、3 channel 指针链。",
    params(("repository_code" = String, Path, description = "rustup 仓库编码")),
    request_body(content = ref("#/components/schemas/RustupRepositoryExportSelection")),
    responses(ApiSingleVolumeTar)
)]
async fn export_bundle_with_selection(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    headers: HeaderMap,
    request: Option<Json<RustupRepositoryExportSelection>>,
) -> Result<Response, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = request.map(|Json(value)| value).unwrap_or_default();
    export_single_response(&state, &selection, &headers).await
}

/// 多卷导出：`GET /api/rustup-repositories/{repositoryCode}/export-multivolume`。
#[utoipa::path(
    get,
    path = "/api/rustup-repositories/{repository_code}/export-multivolume",
    operation_id = "exportRustupRepositoryMultivolume",
    tag = "rustup 仓库包",
    summary = "导出 rustup 仓库多卷离线包",
    description = "按 `maxVolumeSizeBytes` 切分（缺省 4 GiB，下限 64 MiB），返回卷清单与各卷下载路径。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("downloadedOnly" = Option<bool>, Query, description = "仅导出已下载文件，缺省 true"),
        ("maxVolumeSizeBytes" = Option<i64>, Query, description = "单卷字节上限，缺省 4 GiB")
    ),
    responses(ApiOk<RustupRepositoryMultiVolumeExportResponse>)
)]
async fn export_multi_volume(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    Query(query): Query<MultiVolumeExportQuery>,
) -> Result<Json<ApiResult<RustupRepositoryMultiVolumeExportResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = RustupRepositoryExportSelection {
        downloaded_only: Some(query.downloaded_only.unwrap_or(true)),
        ..Default::default()
    };
    let max_volume_size_bytes = resolve_max_volume_size(query.max_volume_size_bytes)?;
    let response = export_service(&state)?
        .export_multi_volume(Some(&selection), max_volume_size_bytes)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 按请求体多卷导出：`POST /api/rustup-repositories/{repositoryCode}/export-multivolume`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/export-multivolume",
    operation_id = "exportRustupRepositoryMultivolumeWithSelection",
    tag = "rustup 仓库包",
    summary = "按选择条件导出 rustup 仓库多卷离线包",
    description = "请求体为导出选择，查询参数控制单卷上限。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("downloadedOnly" = Option<bool>, Query, description = "仅导出已下载文件"),
        ("maxVolumeSizeBytes" = Option<i64>, Query, description = "单卷字节上限")
    ),
    request_body(content = ref("#/components/schemas/RustupRepositoryExportSelection")),
    responses(ApiOk<RustupRepositoryMultiVolumeExportResponse>)
)]
async fn export_multi_volume_with_selection(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    Query(query): Query<MultiVolumeExportQuery>,
    request: Option<Json<RustupRepositoryExportSelection>>,
) -> Result<Json<ApiResult<RustupRepositoryMultiVolumeExportResponse>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = request.map(|Json(value)| value).unwrap_or_default();
    let max_volume_size_bytes = resolve_max_volume_size(query.max_volume_size_bytes)?;
    let response = export_service(&state)?
        .export_multi_volume(Some(&selection), max_volume_size_bytes)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 下载已导出的包文件：`GET /api/rustup-repositories/{repositoryCode}/exports/{fileName}`。
#[utoipa::path(
    get,
    path = "/api/rustup-repositories/{repository_code}/exports/{file_name}",
    operation_id = "downloadRustupExportFile",
    tag = "rustup 仓库包",
    summary = "下载 rustup 导出产物文件",
    description = "按文件名下载 `exports/` 下的离线包或卷清单。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("file_name" = String, Path, description = "产物文件名")
    ),
    responses(ApiBuildArtifactBinary)
)]
async fn download_export_file(
    State(state): State<Arc<AppState>>,
    Path((repository_code, file_name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    normalize_repository_code(&repository_code)?;
    let name = file_name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(ApiError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let relative = format!("exports/{name}");
    let path = state
        .storage()
        .resolve(FsPath::new(&relative))
        .map_err(|_| ApiError::new(ErrorCode::ArtifactFileNotFound))?;
    if !path.is_file() {
        return Err(ApiError::new(ErrorCode::ArtifactFileNotFound));
    }
    bundle_response(path, name.to_owned(), None, &headers).await
}

/// 导入单卷包，multipart 字段为 `file` 与可选 `selection`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import",
    operation_id = "importRustupRepository",
    tag = "rustup 仓库包",
    summary = "导入 rustup 仓库单卷离线包",
    description = "上传 `cratestack-rustup-repository-v2` tar 包，校验清单、元数据与 blob 后落库。",
    params(("repository_code" = String, Path, description = "rustup 仓库编码")),
    request_body(content = inline(MultipartFileBody), description = "单卷 tar 离线包", content_type = "multipart/form-data"),
    responses(ApiArray<RustupSnapshotImportResponse>)
)]
async fn import_bundle(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<Vec<RustupSnapshotImportResponse>>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let directory = prepare_temp_directory(&state).await?;
    let path = directory.join("bundle.tar");
    let written = stream_named_field_to_file(&mut multipart, "file", &path).await;
    let result = match written {
        Ok(0) => {
            cleanup_temp_directory(&directory).await;
            Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded))
        }
        Ok(_) => {
            let result = match read_selection_part(&mut multipart).await {
                Ok(selection) => importer(&state)?
                    .import_bundle(path, selection)
                    .await
                    .map_err(ApiError::from),
                // 解析失败必须向上传播：静默忽略会让非法筛选条件变成全量导入。
                Err(error) => Err(error),
            };
            cleanup_temp_directory(&directory).await;
            result
        }
        Err(error) => {
            cleanup_temp_directory(&directory).await;
            Err(error)
        }
    };
    let response = result?;
    crate::search_cache::invalidate_rustup(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 导入多卷包，multipart 字段为 `manifest`、多个 `volumes` 与可选 `selection`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/import-multivolume",
    operation_id = "importRustupRepositoryMultivolume",
    tag = "rustup 仓库包",
    summary = "一次性导入 rustup 仓库多卷离线包",
    description = "`manifest` 上传多卷清单，`volumes` 可重复上传全部分卷；分卷优先按 basename 精确匹配清单 `fileName`，未匹配时按内容 SHA-256 匹配唯一未占用分卷，最后按上传顺序与剩余 `volumeIndex` 配对并严格校验大小与 SHA-256。",
    params(("repository_code" = String, Path, description = "rustup 仓库编码")),
    request_body(content = inline(MultipartFilesBody), description = "全部卷 tar 文件", content_type = "multipart/form-data"),
    responses(ApiArray<RustupSnapshotImportResponse>)
)]
async fn import_multi_volume(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<Vec<RustupSnapshotImportResponse>>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let directory = prepare_temp_directory(&state).await?;
    let manifest_path = directory.join("manifest.json");
    let mut volume_paths: Vec<(String, PathBuf)> = Vec::new();
    let mut selection_json: Option<Bytes> = None;
    let mut manifest_seen = false;
    let mut failure: Option<ApiError> = None;
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("manifest") => {
                if !manifest_seen {
                    match stream_field_to_file(field, &manifest_path).await {
                        Ok(0) => {
                            failure = Some(ApiError::new(ErrorCode::CargoExportFileNameInvalid));
                        }
                        Ok(_) => manifest_seen = true,
                        Err(error) => {
                            failure = Some(error);
                        }
                    }
                }
            }
            Some("volumes") => {
                let file_name = field.file_name().unwrap_or_default().to_owned();
                let name = safe_volume_file_name(&file_name, volume_paths.len());
                // 暂存名使用上传序号，避免多个同名分卷互相覆盖；匹配仍使用客户端 basename。
                let path = directory.join(format!("upload-{}.tar", volume_paths.len()));
                match stream_field_to_file(field, &path).await {
                    Ok(_) => volume_paths.push((name, path)),
                    Err(error) => {
                        failure = Some(error);
                    }
                }
            }
            Some("selection") => {
                // 读取失败不能退化为「无筛选条件」，否则非法请求会变成全量导入。
                match field.bytes().await {
                    Ok(bytes) => selection_json = Some(bytes),
                    Err(error) => failure = Some(multipart_error(error)),
                }
            }
            _ => {}
        }
    }
    let result = if let Some(error) = failure {
        Err(error)
    } else if !manifest_seen {
        Err(ApiError::new(ErrorCode::CargoExportFileNameInvalid))
    } else if volume_paths.is_empty() {
        Err(ApiError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            "rustup 仓库多卷导入缺少卷文件",
        ))
    } else {
        let selection = parse_selection(selection_json.as_deref())?;
        importer(&state)?
            .import_multi_volume(manifest_path, volume_paths, selection)
            .await
            .map_err(ApiError::from)
    };
    cleanup_temp_directory(&directory).await;
    let response = result?;
    crate::search_cache::invalidate_rustup(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 预检导出体积：`POST /api/rustup-repositories/{repositoryCode}/export-precheck`。
#[utoipa::path(
    post,
    path = "/api/rustup-repositories/{repository_code}/export-precheck",
    operation_id = "exportRustupRepositoryPrecheck",
    tag = "rustup 仓库包",
    summary = "预检 rustup 仓库导出体积",
    description = "按导出选择统计快照数、包文件数、blob 体积与预估卷数，不产生任何制品文件。",
    params(
        ("repository_code" = String, Path, description = "rustup 仓库编码"),
        ("maxVolumeSizeBytes" = Option<i64>, Query, description = "单卷字节上限，缺省按单卷估算")
    ),
    request_body(content = ref("#/components/schemas/RustupRepositoryExportSelection")),
    responses(ApiOk<RustupExportPrecheck>)
)]
async fn export_precheck(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    Query(query): Query<MultiVolumeExportQuery>,
    request: Option<Json<RustupRepositoryExportSelection>>,
) -> Result<Json<ApiResult<RustupExportPrecheck>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = request.map(|Json(value)| value).unwrap_or_default();
    let database = state.require_database()?.clone();
    let sha256_cache = state.sha256_cache(&database);
    let planner = RustupRepositoryExportPlanner::new(database, state.storage().clone())
        .with_config(state.config())
        .with_sha256_cache(sha256_cache);
    let precheck = planner
        .precheck(Some(&selection), query.max_volume_size_bytes)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        precheck,
        current_request_id().into_string(),
    )))
}

async fn export_single_response(
    state: &AppState,
    selection: &RustupRepositoryExportSelection,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let result = export_service(state)?
        .export_single(Some(selection))
        .await
        .map_err(ApiError::from)?;
    let archive_path = result
        .archive_path
        .as_deref()
        .ok_or_else(|| ApiError::new(ErrorCode::CargoExportJsonInvalid))?;
    let path = state
        .storage()
        .resolve(FsPath::new(archive_path))
        .map_err(ApiError::from)?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    bundle_response(path, file_name, None, headers).await
}

fn resolve_max_volume_size(value: Option<i64>) -> Result<i64, ApiError> {
    let value = value.unwrap_or(DEFAULT_MAX_VOLUME_SIZE_BYTES);
    if value <= 0 {
        return Err(ApiError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "单卷大小必须大于 0",
        ));
    }
    if value < MIN_VOLUME_SIZE_BYTES {
        return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    Ok(value)
}

fn export_service(state: &AppState) -> Result<RustupRepositoryExportService, ApiError> {
    let database = state.require_database()?.clone();
    let sha256_cache = state.sha256_cache(&database);
    Ok(RustupRepositoryExportService::new(
        RustupRepositoryExportPlanner::new(database, state.storage().clone())
            .with_config(state.config())
            .with_sha256_cache(sha256_cache),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    ))
}

fn importer(state: &AppState) -> Result<RustupRepositoryV2Importer, ApiError> {
    let database = state.require_database()?.clone();
    let sha256_cache = state.sha256_cache(&database);
    Ok(
        RustupRepositoryV2Importer::new(database, state.storage().clone())
            .with_capacity(Some(state.config().import_capacity.clone()))
            .with_config(state.config())
            .with_sha256_cache(sha256_cache),
    )
}

fn upload_service(state: &AppState) -> Result<RustupMultiVolumeUploadService, ApiError> {
    let database = state.require_database()?.clone();
    let sha256_cache = state.sha256_cache(&database);
    Ok(RustupMultiVolumeUploadService::new(
        database,
        state.storage().clone(),
        state.config().chunk_upload.clone(),
    )
    .with_capacity(Some(state.config().import_capacity.clone()))
    .with_config(state.config())
    .with_sha256_cache(sha256_cache)
    .with_queue(state.job_queue().cloned())
    .with_shared_state(std::sync::Arc::clone(state.rustup_upload_state())))
}

async fn read_selection_part(
    multipart: &mut Multipart,
) -> Result<Option<RustupRepositoryImportSelection>, ApiError> {
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some("selection") {
            continue;
        }
        let bytes = field.bytes().await.map_err(multipart_error)?;
        return parse_selection(Some(&bytes));
    }
    Ok(None)
}

fn parse_selection(
    bytes: Option<&[u8]>,
) -> Result<Option<RustupRepositoryImportSelection>, ApiError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let selection =
        serde_json::from_slice::<RustupRepositoryImportSelection>(bytes).map_err(|error| {
            tracing::warn!(%error, "解析 rustup 导入筛选条件失败");
            ApiError::with_message(ErrorCode::ValidationFailed, "导入筛选条件不合法")
        })?;
    Ok(Some(selection))
}

fn safe_volume_file_name(file_name: &str, index: usize) -> String {
    let trimmed = file_name.trim();
    let candidate = FsPath::new(trimmed)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if candidate.is_empty()
        || candidate.contains("..")
        || candidate.contains('/')
        || candidate.contains('\\')
    {
        format!("volume-{index}.tar")
    } else {
        candidate
    }
}

async fn prepare_temp_directory(state: &AppState) -> Result<PathBuf, ApiError> {
    let root = state
        .storage()
        .resolve(FsPath::new(IMPORT_TEMP_DIRECTORY))
        .map_err(ApiError::from)?;
    let directory = root.join(temp_directory_name());
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| io_error(&error))?;
    Ok(directory)
}

/// 生成唯一的临时目录名：毫秒时间戳 + 进程内自增序号。
fn temp_directory_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let millis = cratestack_common::time::now().timestamp_millis();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{millis}-{sequence}")
}

async fn cleanup_temp_directory(directory: &FsPath) {
    if let Err(error) = tokio::fs::remove_dir_all(directory).await {
        tracing::warn!(path = %directory.display(), %error, "清理 rustup 导入临时目录失败");
    }
}

fn io_error(error: &std::io::Error) -> ApiError {
    tracing::error!(%error, "rustup 仓库包临时文件操作失败");
    ApiError::new(ErrorCode::InternalError)
}
