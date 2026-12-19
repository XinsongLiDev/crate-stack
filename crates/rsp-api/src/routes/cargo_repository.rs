//! Cargo 仓库管理端路由：离线包导出/导入/打包与异步导出任务。
//!
//! 本模块实现 CargoRepositoryBundleController 与 `CargoExportTaskController`。
//! 导出、打包与下载直接返回二进制流，导入与任务查询返回统一响应包装。

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use axum::routing::{get, post};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rsp_cargo::{
    ArtifactImportResponse, BUNDLE_CONTENT_TYPE, CargoBundlePackTaskService,
    CargoCrateImportTaskService, CargoExportTaskService, CargoRepositoryExportSelection,
    CargoRepositoryExportService, CargoRepositoryImportService, CargoRepositoryImportSetResponse,
    CreateCargoExportTaskRequest, ExportFile, normalize_registry_code,
};
use rsp_common::{ApiResult, ErrorCode};
use rsp_platform::job::JobView;
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::file_response::file_response_with_cache;
use crate::middleware::current_request_id;
use crate::multipart_stream::{
    cleanup_staged_files, cleanup_temp_directory, create_temp_directory, stream_field_to_file,
    stream_named_field_to_file, stream_named_fields_to_directory, stream_named_fields_to_staging,
};
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, file, integer, job_view_with_result, json_body, multipart_body, obj, ok, only,
    op, path_id, path_param, query_param, reference, string, with_ok,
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
pub fn routes() -> DocumentedRoutes {
    let export_task = obj(
        &[
            ("registryCode", string()),
            ("registryCodes", array(string())),
            ("packageName", string()),
            ("packageVersion", string()),
            ("source", integer()),
            ("strict", boolean()),
            ("maxVolumeSizeBytes", integer()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/cargo-repositories/{registry_code}/export",
            get(export_bundle),
            vec![
                op(
                    HttpMethod::Get,
                    "exportCargoRepository",
                    "Cargo 仓库包",
                    "导出 Cargo 仓库离线包",
                    "同步生成 `rust-rsp-cargo-repository-v2` 格式的 zip 并直接下载。",
                    vec![
                        path_param("registry_code", "registry 编码"),
                        query_param("packageName", "限定 crate 名称", string()),
                        query_param("packageVersion", "限定 crate 版本", string()),
                        query_param("source", "限定版本来源稳定 code", integer()),
                        query_param("strict", "严格模式，缺失制品时直接失败", boolean()),
                ],
                None,
                only(file("离线包 zip 二进制流")),
            ),
            ],
        )
        .documented(
            "/api/cargo-repositories/{registry_code}/import",
            post(import_bundle),
            vec![
                op(
                    HttpMethod::Post,
                    "importCargoRepository",
                    "Cargo 仓库包",
                    "导入 Cargo 仓库离线包",
                    "上传 `rust-rsp-cargo-repository-v2` 格式 zip；校验清单、校验和与元数据后写入存储并返回完整性报告。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(multipart_body("file", "离线包 zip")),
                    with_ok(ok(Some(reference("ArtifactImportResponse")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/{registry_code}/import-multivolume",
            post(import_multi_volume),
            vec![
                op(
                    HttpMethod::Post,
                    "importCargoRepositoryMultiVolume",
                    "Cargo 仓库包",
                    "导入 Cargo 仓库多卷离线包",
                    "manifest 上传卷清单 *-manifest.json，volumes 可重复上传全部卷；校验每卷字节数与 SHA-256 后合并导入并返回完整性报告。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(multipart_body("manifest", "卷清单 json，同请求的 volumes 上传全部卷")),
                    with_ok(ok(Some(reference("ArtifactImportResponse")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/import-set",
            post(import_set),
            vec![
                op(
                    HttpMethod::Post,
                    "importCargoRepositorySet",
                    "Cargo 仓库包",
                    "导入多 registry 集合包",
                    "manifest 上传集合清单（rust-rsp-cargo-repository-set-v1），bundles 可重复上传各 registry 的离线包；逐个校验字节数与 SHA-256 后分别导入并汇总结果。",
                    Vec::new(),
                    Some(multipart_body("manifest", "集合清单 json，同请求的 bundles 上传全部仓库包")),
                    with_ok(ok(Some(reference("CargoRepositoryImportSetResponse")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/{registry_code}/bundles/pack",
            post(pack_bundle),
            vec![
                op(
                    HttpMethod::Post,
                    "packCargoRepositoryBundle",
                    "Cargo 仓库包",
                    "打包已上传的 `.crate` 为离线包",
                    "`files` 可重复上传多个 `.crate`，按 v2 格式打包后直接下载。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(multipart_body("files", "一个或多个 `.crate` 文件")),
                    only(file("离线包 zip 二进制流")),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/export-tasks",
            post(create_export_task),
            vec![
                op(
                    HttpMethod::Post,
                    "createCargoExportTask",
                    "Cargo 仓库包",
                    "创建 Cargo 导出任务",
                    "异步生成离线包；任务类型为 `CARGO_EXPORT = 8`，请求体省略时导出全部 registry。携带 maxVolumeSizeBytes 时按该上限切分为多卷，并额外产出一份卷清单。",
                    vec![],
                    Some(json_body(export_task, false)),
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/export-tasks/{job_id}",
            get(get_export_task),
            vec![
                op(
                    HttpMethod::Get,
                    "getCargoExportTask",
                    "Cargo 仓库包",
                    "查询 Cargo 导出任务",
                    "返回任务状态、进度与 `CargoExportTaskResult` 结果快照；`resultJson` 为 JSON 字符串，解析后结构见该 schema。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    with_ok(ok(Some(job_view_with_result(Some("CargoExportTaskResult"))))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/export-tasks/{job_id}/download",
            get(download_export_task),
            vec![
                op(
                    HttpMethod::Get,
                    "downloadCargoExportTask",
                    "Cargo 仓库包",
                    "下载 Cargo 导出任务产物",
                    "单卷任务返回离线包 zip；多卷任务返回集合清单 manifest。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    only(file("任务产物二进制流")),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/export-tasks/{job_id}/artifacts/{file_name}/download",
            get(download_export_artifact),
            vec![
                op(
                    HttpMethod::Get,
                    "downloadCargoExportArtifact",
                    "Cargo 仓库包",
                    "下载 Cargo 导出任务指定产物",
                    "按产物文件名下载集合中的单卷离线包或清单。",
                    vec![
                        path_id("job_id", "任务 ID"),
                        path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            ),
            ],
        )
        .documented(
            "/api/cargo-repositories/{registry_code}/import-crates",
            post(import_crates),
            vec![
                op(
                    HttpMethod::Post,
                    "importCargoCrates",
                    "Cargo 仓库包",
                    "异步导入散装 crate 文件",
                    "files 字段可重复出现，一次提交多个 .crate 文件。请求只把文件暂存到 imports/ 并创建任务，元数据解析、去重与入库由后台任务完成，任务类型为 CARGO_CRATE_IMPORT = 10。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(multipart_body("files", "一个或多个 .crate 文件")),
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/{registry_code}/bundles/pack-tasks",
            post(create_pack_task),
            vec![
                op(
                    HttpMethod::Post,
                    "createCargoBundlePackTask",
                    "Cargo 仓库包",
                    "创建 Cargo 仓库包打包任务",
                    "files 字段可重复出现，一次提交多个 .crate 文件。请求只暂存文件并创建任务，打包与摘要计算在后台执行，任务类型为 CARGO_BUNDLE_PACK = 11。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(multipart_body("files", "一个或多个 .crate 文件")),
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/bundles/pack-tasks/{job_id}",
            get(get_pack_task),
            vec![
                op(
                    HttpMethod::Get,
                    "getCargoBundlePackTask",
                    "Cargo 仓库包",
                    "查询 Cargo 仓库包打包任务",
                    "返回任务状态、进度与 CargoBundlePackTaskResult 结果快照；`resultJson` 为 JSON 字符串，解析后结构见该 schema。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    with_ok(ok(Some(job_view_with_result(Some("CargoBundlePackTaskResult"))))),
                ),
            ],
        )
        .documented(
            "/api/cargo-repositories/bundles/pack-tasks/{job_id}/download",
            get(download_pack_task),
            vec![
                op(
                    HttpMethod::Get,
                    "downloadCargoBundlePackTask",
                    "Cargo 仓库包",
                    "下载 Cargo 仓库包打包产物",
                    "任务成功后返回离线包 zip 二进制流。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    only(file("离线包 zip 二进制流")),
                ),
            ],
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
            Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded))
        }
        Ok(_) => {
            let service = CargoRepositoryImportService::new(
                state.require_database()?.clone(),
                state.storage().clone(),
                state.config().cargo.import.clone(),
            )
            .with_capacity(Some(state.config().import_capacity.clone()));
            let result = service
                .import_bundle_from_path(path.clone(), &registry_code)
                .await
                .map_err(ApiError::from);
            if let Err(error) = tokio::fs::remove_dir_all(&directory).await {
                tracing::warn!(
                    path = %directory.display(),
                    error = %error,
                    "清理仓库包导入临时目录失败"
                );
            }
            result
        }
        Err(error) => {
            if let Err(cleanup_error) = tokio::fs::remove_dir_all(&directory).await {
                tracing::warn!(
                    path = %directory.display(),
                    error = %cleanup_error,
                    "清理仓库包导入临时目录失败"
                );
            }
            Err(error)
        }
    }?;
    crate::search_cache::invalidate_cargo_import(&state);
    crate::search_cache::invalidate_cargo_index(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 导入多卷离线包：`POST /api/cargo-repositories/{registryCode}/import-multivolume`。
///
/// multipart 字段 `manifest` 上传卷清单，`volumes` 可重复上传全部卷。
async fn import_multi_volume(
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
    let outcome = async {
        let mut manifest_path: Option<PathBuf> = None;
        let mut volume_paths: Vec<PathBuf> = Vec::new();
        while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
            let name = field.name().unwrap_or_default().to_owned();
            match name.as_str() {
                "manifest" => {
                    let path = directory.join("manifest.json");
                    let written = stream_field_to_file(field, &path).await?;
                    if written == 0 {
                        return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
                    }
                    manifest_path = Some(path);
                }
                "volumes" => {
                    let path = directory.join(format!("volume-{}.zip", volume_paths.len() + 1));
                    let written = stream_field_to_file(field, &path).await?;
                    if written == 0 {
                        return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
                    }
                    volume_paths.push(path);
                }
                _ => {}
            }
        }
        let manifest_path = manifest_path.ok_or_else(|| {
            ApiError::with_message(ErrorCode::CargoExportFileNameInvalid, "多卷导入缺少卷清单")
        })?;
        if volume_paths.is_empty() {
            return Err(ApiError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        let service = CargoRepositoryImportService::new(
            state.require_database()?.clone(),
            state.storage().clone(),
            state.config().cargo.import.clone(),
        )
        .with_capacity(Some(state.config().import_capacity.clone()));
        service
            .import_multi_volume_from_paths(manifest_path, volume_paths, &registry_code)
            .await
            .map_err(ApiError::from)
    }
    .await;
    cleanup_temp_directory(&directory).await;
    let response = outcome?;
    crate::search_cache::invalidate_cargo_import(&state);
    crate::search_cache::invalidate_cargo_index(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 导入多 registry 集合包：`POST /api/cargo-repositories/import-set`。
///
/// multipart 字段 `manifest` 上传集合清单，`bundles` 可重复上传各 registry 的离线包。
async fn import_set(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<CargoRepositoryImportSetResponse>>, ApiError> {
    let root = state
        .storage()
        .resolve(FsPath::new("tmp/cargo-import"))
        .map_err(ApiError::from)?;
    let directory = create_temp_directory(&root).await?;
    let outcome = async {
        let mut manifest_path: Option<PathBuf> = None;
        let mut bundles: Vec<(String, PathBuf)> = Vec::new();
        while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
            let name = field.name().unwrap_or_default().to_owned();
            let original = field.file_name().unwrap_or_default().to_owned();
            match name.as_str() {
                "manifest" => {
                    let path = directory.join("manifest.json");
                    let written = stream_field_to_file(field, &path).await?;
                    if written == 0 {
                        return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
                    }
                    manifest_path = Some(path);
                }
                "bundles" => {
                    let path = directory.join(format!("bundle-{}.zip", bundles.len() + 1));
                    let written = stream_field_to_file(field, &path).await?;
                    if written == 0 {
                        return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
                    }
                    bundles.push((original, path));
                }
                _ => {}
            }
        }
        let manifest_path = manifest_path.ok_or_else(|| {
            ApiError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "集合包导入缺少集合清单",
            )
        })?;
        let service = CargoRepositoryImportService::new(
            state.require_database()?.clone(),
            state.storage().clone(),
            state.config().cargo.import.clone(),
        )
        .with_capacity(Some(state.config().import_capacity.clone()));
        service
            .import_set_from_paths(manifest_path, bundles)
            .await
            .map_err(ApiError::from)
    }
    .await;
    cleanup_temp_directory(&directory).await;
    let response = outcome?;
    crate::search_cache::invalidate_cargo_import(&state);
    crate::search_cache::invalidate_cargo_index(&state);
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
    let registry_code = registry_code.as_str();
    let root = state
        .storage()
        .resolve(FsPath::new("tmp/cargo-pack-upload"))
        .map_err(ApiError::from)?;
    let directory = create_temp_directory(&root).await?;
    let upload = stream_named_fields_to_directory(&mut multipart, "files", &directory).await;
    let result = async {
        let entries = upload?;
        if entries.is_empty() {
            return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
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
            .pack(Some(registry_code), files)
            .await
            .map_err(ApiError::from)?;
        let path = state
            .storage()
            .resolve(FsPath::new(&bundle.relative_path))
            .map_err(ApiError::from)?;
        Ok((path, bundle))
    }
    .await;
    cleanup_temp_directory(&directory).await;
    let (path, bundle) = result?;
    let mut response = bundle_response(path, bundle.file_name, None, &headers).await?;
    if bundle.skipped_count > 0 {
        // 打包接口直接返回二进制流，跳过的文件数量与明细只能走响应头；明细按 UTF-8 百分号编码。
        let value = percent_encode(&bundle.skipped_files.join("\n"));
        if let Ok(count) = HeaderValue::from_str(&bundle.skipped_count.to_string()) {
            response.headers_mut().insert("x-pack-skipped-count", count);
        }
        if let Ok(detail) = HeaderValue::from_str(&value) {
            response
                .headers_mut()
                .insert("x-pack-skipped-files", detail);
        }
    }
    Ok(response)
}

/// 把任意文本编码为可放进 HTTP 头的百分号形式。
///
/// 保留 RFC 3986 的 unreserved 集合（`A-Za-z0-9-._~`），其余按 UTF-8 字节编码为 `%XX`。
fn percent_encode(text: &str) -> String {
    const HEADER_SAFE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(text, HEADER_SAFE).to_string()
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

/// 暂存散装 crate 上传文件并创建导入任务。
///
/// `POST /api/cargo-repositories/{registryCode}/import-crates`
async fn import_crates(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let registry_code = normalize_registry_code(&registry_code).map_err(ApiError::from)?;
    let storage = state.storage().clone();
    let upload = stream_named_fields_to_staging(&mut multipart, "files", &storage, "imports").await;
    let outcome = async {
        let entries = upload?;
        if entries.is_empty() {
            return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let staged: Vec<String> = entries
            .iter()
            .map(|(_name, path, _written)| path.clone())
            .collect();
        let files: Vec<(String, String)> = entries
            .into_iter()
            .map(|(name, path, _written)| (name, path))
            .collect();
        let created = crate_import_task_service(&state)?
            .create_task(&registry_code, files)
            .await;
        match created {
            Ok(view) => Ok(view),
            Err(error) => {
                cleanup_staged_files(&storage, &staged).await;
                Err(ApiError::from(error))
            }
        }
    }
    .await;
    let view = outcome?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 暂存 .crate 上传文件并创建打包任务。
///
/// `POST /api/cargo-repositories/{registryCode}/bundles/pack-tasks`
async fn create_pack_task(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let registry_code = normalize_registry_code(&registry_code).map_err(ApiError::from)?;
    let storage = state.storage().clone();
    let upload = stream_named_fields_to_staging(&mut multipart, "files", &storage, "imports").await;
    let outcome = async {
        let entries = upload?;
        if entries.is_empty() {
            return Err(ApiError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let staged: Vec<String> = entries
            .iter()
            .map(|(_name, path, _written)| path.clone())
            .collect();
        let files: Vec<(String, String)> = entries
            .into_iter()
            .map(|(name, path, _written)| (name, path))
            .collect();
        let created = bundle_pack_task_service(&state)?
            .create_task(&registry_code, files)
            .await;
        match created {
            Ok(view) => Ok(view),
            Err(error) => {
                cleanup_staged_files(&storage, &staged).await;
                Err(ApiError::from(error))
            }
        }
    }
    .await;
    let view = outcome?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询打包任务。
///
/// `GET /api/cargo-repositories/bundles/pack-tasks/{jobId}`
async fn get_pack_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = bundle_pack_task_service(&state)?
        .get_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 下载打包产物。
///
/// `GET /api/cargo-repositories/bundles/pack-tasks/{jobId}/download`
async fn download_pack_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = bundle_pack_task_service(&state)?
        .download_task(job_id)
        .await
        .map_err(ApiError::from)?;
    export_file_response(file, &headers).await
}

/// 构造散装 crate 导入任务服务。
fn crate_import_task_service(state: &AppState) -> Result<CargoCrateImportTaskService, ApiError> {
    let config = state.config();
    Ok(CargoCrateImportTaskService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        config.cargo.import.clone(),
        Some(config.import_capacity.clone()),
    )
    .with_queue(state.job_queue().cloned()))
}

/// 构造打包任务服务。
fn bundle_pack_task_service(state: &AppState) -> Result<CargoBundlePackTaskService, ApiError> {
    Ok(CargoBundlePackTaskService::new(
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
    file_response_with_cache(path, file_name, BUNDLE_CONTENT_TYPE, etag, None, headers)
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
    ApiError::with_message(
        ErrorCode::CargoExportFileNameInvalid,
        "multipart 请求解析失败",
    )
}
