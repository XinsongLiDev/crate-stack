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
use axum::routing::{get, post};
use rsp_common::{ApiResult, ErrorCode};
use rsp_platform::job::JobView;
use rsp_rustup::bundle::{
    DEFAULT_RUSTUP_REPOSITORY_CODE, RustupExportPrecheck, RustupMultiVolumeUploadService,
    RustupMultiVolumeUploadSessionRequest, RustupMultiVolumeUploadSessionResponse,
    RustupRepositoryExportPlanner, RustupRepositoryExportSelection, RustupRepositoryExportService,
    RustupRepositoryImportSelection, RustupRepositoryMultiVolumeExportResponse,
    RustupRepositoryV2Importer, RustupSnapshotImportResponse, RustupVolumeChunkProgressResponse,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::multipart_stream::{
    stream_field_to_file, stream_named_field_to_file, stream_named_field_to_file_with_digest,
};
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, file, int64, integer, json_body, multipart_body, obj, object, ok, only, op,
    path_id, path_param, query_param, reference, string, with_ok,
};
use crate::routes::cargo_repository::{body_limit_layer, bundle_response, multipart_error};
use crate::state::AppState;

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
    let selection = obj(
        &[
            ("mode", integer()),
            ("versions", array(string())),
            ("versionSelections", array(object())),
            ("downloadedOnly", boolean()),
            ("includeReleaseCatalog", boolean()),
            ("includeChannelPointers", boolean()),
            ("archiveFormats", array(string())),
            ("promoteChannels", array(string())),
        ],
        &[],
    );
    let session = obj(&[("manifest", object()), ("selection", object())], &[]);

    DocumentedRoutes::new()
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions",
            post(create_upload_session),
            vec![
                op(
                    HttpMethod::Post,
                    "createRustupMultivolumeSession",
                    "rustup 仓库包",
                    "创建多卷导入上传会话",
                    "请求体携带多卷清单与导入选择；`uploadId` 由清单与选择的 SHA-256 派生，重复创建幂等。",
                    vec![path_param("repository_code", "rustup 仓库编码，当前只支持 `rustup`")],
                    Some(json_body(session, false)),
                    with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
                ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}",
            get(get_upload_session),
            vec![
                op(
                    HttpMethod::Get,
                    "getRustupMultivolumeSession",
                    "rustup 仓库包",
                    "查询多卷上传会话",
                    "返回已上传卷索引与缺失卷清单。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        path_param("upload_id", "上传会话 ID"),
                ],
                None,
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}",
            post(upload_volume),
            vec![
                op(
                    HttpMethod::Post,
                    "uploadRustupVolume",
                    "rustup 仓库包",
                    "上传单个分卷",
                    "按清单校验卷大小与 SHA-256，不匹配返回 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        path_param("upload_id", "上传会话 ID"),
                        path_id("volume_index", "卷索引，从 0 开始"),
                ],
                Some(multipart_body("file", "分卷 tar 文件")),
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/chunks",
            get(get_volume_chunk_progress).delete(discard_volume_chunks),
            vec![
                op(
                    HttpMethod::Get,
                    "getRustupVolumeChunkProgress",
                    "rustup 仓库包",
                    "查询分卷分片上传进度",
                    "返回已落盘分片索引、已上传字节数与服务端分片大小，供断点续传跳过已完成分片。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        path_param("upload_id", "上传会话 ID"),
                        path_id("volume_index", "卷索引，从 0 开始"),
                    ],
                    None,
                    with_ok(ok(Some(reference("RustupVolumeChunkProgressResponse")))),
                ),
                op(
                    HttpMethod::Delete,
                    "discardRustupVolumeChunks",
                    "rustup 仓库包",
                    "丢弃分卷分片",
                    "删除该卷已上传的全部分片，用于重新开始一次分片上传。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        path_param("upload_id", "上传会话 ID"),
                        path_id("volume_index", "卷索引，从 0 开始"),
                    ],
                    None,
                    with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
                ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/chunks/{chunk_index}",
            post(upload_volume_chunk),
            vec![op(
                HttpMethod::Post,
                "uploadRustupVolumeChunk",
                "rustup 仓库包",
                "上传分卷的单个分片",
                "分片大小由 chunk_upload.default_chunk_size 决定，索引从 0 开始；重复上传同一索引覆盖旧内容。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                    path_id("volume_index", "卷索引，从 0 开始"),
                    path_id("chunk_index", "分片索引，从 0 开始"),
                ],
                Some(multipart_body("file", "分片二进制内容")),
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            )],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/volumes/{volume_index}/complete",
            post(complete_volume_chunks),
            vec![op(
                HttpMethod::Post,
                "completeRustupVolumeChunks",
                "rustup 仓库包",
                "合并分卷分片并就位",
                "按索引顺序合并分片，校验大小与 SHA-256 后落为 volumes/{index}.tar；不触发导入。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                    path_id("volume_index", "卷索引，从 0 开始"),
                ],
                None,
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            )],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume-sessions/{upload_id}/complete",
            post(complete_upload_session),
            vec![op(
                HttpMethod::Post,
                "completeRustupMultivolumeSession",
                "rustup 仓库包",
                "完成多卷导入",
                "全部卷上传后创建后台导入任务，返回任务视图；导入进度与结果通过 /api/jobs/{id} 查询。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                ],
                None,
                with_ok(ok(Some(reference("JobView")))),
            )],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/export",
            get(export_bundle).post(export_bundle_with_selection),
            vec![
                op(
                    HttpMethod::Get,
                    "exportRustupRepository",
                    "rustup 仓库包",
                    "导出 rustup 仓库单卷离线包",
                    "查询参数控制是否仅导出已下载文件；结果直接以 tar 流下载。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        query_param("downloadedOnly", "仅导出已下载文件，缺省 true", boolean()),
                ],
                None,
                only(file("单卷 tar 离线包")),
            ),
            op(
                HttpMethod::Post,
                "exportRustupRepositoryWithSelection",
                "rustup 仓库包",
                "按选择条件导出 rustup 仓库单卷离线包",
                "请求体为导出选择；`mode` 取 1 全量、2 指定版本、3 channel 指针链。",
                vec![path_param("repository_code", "rustup 仓库编码")],
                Some(json_body(selection.clone(), false)),
                only(file("单卷 tar 离线包")),
            ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/export-multivolume",
            get(export_multi_volume).post(export_multi_volume_with_selection),
            vec![
                op(
                    HttpMethod::Get,
                    "exportRustupRepositoryMultivolume",
                    "rustup 仓库包",
                    "导出 rustup 仓库多卷离线包",
                    "按 `maxVolumeSizeBytes` 切分（缺省 4 GiB，下限 64 MiB），返回卷清单与各卷下载路径。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        query_param("downloadedOnly", "仅导出已下载文件，缺省 true", boolean()),
                        query_param("maxVolumeSizeBytes", "单卷字节上限，缺省 4 GiB", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupRepositoryMultiVolumeExportResponse")))),
            ),
            op(
                HttpMethod::Post,
                "exportRustupRepositoryMultivolumeWithSelection",
                "rustup 仓库包",
                "按选择条件导出 rustup 仓库多卷离线包",
                "请求体为导出选择，查询参数控制单卷上限。",
                vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        query_param("downloadedOnly", "仅导出已下载文件", boolean()),
                        query_param("maxVolumeSizeBytes", "单卷字节上限", int64()),
                ],
                Some(json_body(selection.clone(), false)),
                with_ok(ok(Some(reference("RustupRepositoryMultiVolumeExportResponse")))),
            ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/export-precheck",
            post(export_precheck),
            vec![
                op(
                    HttpMethod::Post,
                    "exportRustupRepositoryPrecheck",
                    "rustup 仓库包",
                    "预检 rustup 仓库导出体积",
                    "按导出选择统计快照数、包文件数、blob 体积与预估卷数，不产生任何制品文件。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        query_param("maxVolumeSizeBytes", "单卷字节上限，缺省按单卷估算", int64()),
                    ],
                    Some(json_body(selection, false)),
                    with_ok(ok(Some(reference("RustupExportPrecheck")))),
                ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/exports/{file_name}",
            get(download_export_file),
            vec![
                op(
                    HttpMethod::Get,
                    "downloadRustupExportFile",
                    "rustup 仓库包",
                    "下载 rustup 导出产物文件",
                    "按文件名下载 `exports/` 下的离线包或卷清单。",
                    vec![
                        path_param("repository_code", "rustup 仓库编码"),
                        path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import",
            post(import_bundle),
            vec![
                op(
                    HttpMethod::Post,
                    "importRustupRepository",
                    "rustup 仓库包",
                    "导入 rustup 仓库单卷离线包",
                    "上传 `rust-rsp-rustup-repository-v2` tar 包，校验清单、元数据与 blob 后落库。",
                    vec![path_param("repository_code", "rustup 仓库编码")],
                    Some(multipart_body("file", "单卷 tar 离线包")),
                    with_ok(ok(Some(array(reference("RustupSnapshotImportResponse"))))),
                ),
            ],
        )
        .documented(
            "/api/rustup-repositories/{repository_code}/import-multivolume",
            post(import_multi_volume),
            vec![
                op(
                    HttpMethod::Post,
                    "importRustupRepositoryMultivolume",
                    "rustup 仓库包",
                    "一次性导入 rustup 仓库多卷离线包",
                    "`files` 可重复上传全部卷；校验卷清单一致性后合并导入。",
                    vec![path_param("repository_code", "rustup 仓库编码")],
                    Some(multipart_body("files", "全部卷 tar 文件")),
                    with_ok(ok(Some(array(reference("RustupSnapshotImportResponse"))))),
                ),
            ],
        )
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
                let path = directory.join(&name);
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
async fn export_precheck(
    State(state): State<Arc<AppState>>,
    Path(repository_code): Path<String>,
    Query(query): Query<MultiVolumeExportQuery>,
    request: Option<Json<RustupRepositoryExportSelection>>,
) -> Result<Json<ApiResult<RustupExportPrecheck>>, ApiError> {
    normalize_repository_code(&repository_code)?;
    let selection = request.map(|Json(value)| value).unwrap_or_default();
    let planner = RustupRepositoryExportPlanner::new(
        state.require_database()?.clone(),
        state.storage().clone(),
    )
    .with_config(state.config());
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
    Ok(RustupRepositoryExportService::new(
        RustupRepositoryExportPlanner::new(
            state.require_database()?.clone(),
            state.storage().clone(),
        )
        .with_config(state.config()),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    ))
}

fn importer(state: &AppState) -> Result<RustupRepositoryV2Importer, ApiError> {
    Ok(
        RustupRepositoryV2Importer::new(state.require_database()?.clone(), state.storage().clone())
            .with_capacity(Some(state.config().import_capacity.clone()))
            .with_config(state.config()),
    )
}

fn upload_service(state: &AppState) -> Result<RustupMultiVolumeUploadService, ApiError> {
    Ok(RustupMultiVolumeUploadService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().chunk_upload.clone(),
    )
    .with_capacity(Some(state.config().import_capacity.clone()))
    .with_config(state.config())
    .with_queue(state.job_queue().cloned()))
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
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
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
