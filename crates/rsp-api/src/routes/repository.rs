//! 仓库域路由：本地仓库 CRUD、代理聚合配置与仓库级离线包导入导出。

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::extract::{Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_cargo::{
    ArtifactImportResponse, CargoImportCompletenessReport, CargoRepositoryExportSelection,
    CargoRepositoryExportService, CargoRepositoryImportService,
};
use rsp_common::{ApiResult, ErrorCode, PageResult};
use rsp_platform::repository::{
    CreateRepositoryRequest, RepositoryConfigRequest, RepositoryConfigView, RepositoryKind,
    RepositoryService, RepositoryView,
};
use rsp_rustup::bundle::{
    RustupRepositoryExportPlanner, RustupRepositoryExportSelection, RustupRepositoryExportService,
    RustupRepositoryImportSelection, RustupRepositoryV2Importer, RustupSnapshotImportResponse,
};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::multipart_stream::{
    cleanup_temp_directory, create_temp_directory, stream_named_field_to_file,
};
use crate::routes::cargo_repository::bundle_response;
use crate::state::AppState;

/// 一次性导入临时目录。
const IMPORT_TEMP_DIRECTORY: &str = "tmp/repository-import";

/// 分页查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageQuery {
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

impl PageQuery {
    /// 规整后的页码与每页数量。
    pub fn normalized(&self) -> (u64, u64) {
        (
            rsp_common::normalize_page(self.page.unwrap_or(1)),
            rsp_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装仓库域路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/repositories", get(list).post(create))
        .route(
            "/api/repositories/configs",
            get(list_configs).post(create_config),
        )
        .route(
            "/api/repositories/{repository_id}/config",
            get(get_config).put(update_config).delete(delete_config),
        )
        .route("/api/repositories/{kind}/export", get(export_repository))
        .route("/api/repositories/{kind}/import", post(import_repository))
}

/// 取仓库域服务。
fn service(state: &AppState) -> Result<RepositoryService, ApiError> {
    Ok(RepositoryService::new(state.require_database()?.clone()))
}

async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<RepositoryView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?.list(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn list_configs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<RepositoryConfigView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?.list_configs(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn get_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?.get_config(repository_id).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateRepositoryRequest>,
) -> Result<Json<ApiResult<RepositoryView>>, ApiError> {
    let data = service(&state)?.create(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn create_config(
    State(state): State<Arc<AppState>>,
    Json(request): Json<RepositoryConfigRequest>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?.create_config(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn update_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
    Json(request): Json<RepositoryConfigRequest>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?
        .update_config(repository_id, request)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn delete_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete_config(repository_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}

/// 仓库级导出查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryExportQuery {
    /// rustup 仓库是否只导出已下载文件，缺省为 true。
    pub downloaded_only: Option<bool>,
    /// 仓库编码；Cargo 仓库缺省使用默认仓库 `hosted`。
    pub registry_code: Option<String>,
}

/// 仓库级导入结果，对齐 Java `RepositoryImportResponse`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryImportResponse {
    /// 仓库类型稳定 code。
    pub repository_kind: i32,
    /// 新增数量；Cargo 表示制品数量。
    pub imported: i64,
    /// 跳过数量。
    pub skipped: i64,
    /// 同版本不同内容的冲突数量。
    pub conflicts: i64,
    /// rustup 快照数量；Cargo 固定为 0。
    pub snapshots: i64,
    /// Cargo 导入完整性报告；rustup 为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completeness: Option<CargoImportCompletenessReport>,
}

impl RepositoryImportResponse {
    /// 由 Cargo 导入结果构造仓库级导入结果。
    fn from_cargo(kind: RepositoryKind, response: ArtifactImportResponse) -> Self {
        Self {
            repository_kind: kind.code(),
            imported: response.imported,
            skipped: response.skipped,
            conflicts: response.conflicts,
            snapshots: 0,
            completeness: Some(response.completeness),
        }
    }

    /// 由 rustup 导入结果构造仓库级导入结果。
    ///
    /// 快照数量取导入的快照数；新增与跳过数量为各快照的文件计数之和；
    /// 冲突数固定为 0，完整性报告为空。
    fn from_rustup(kind: RepositoryKind, responses: &[RustupSnapshotImportResponse]) -> Self {
        Self {
            repository_kind: kind.code(),
            imported: responses.iter().map(|item| item.imported_files).sum(),
            skipped: responses.iter().map(|item| item.skipped_files).sum(),
            conflicts: 0,
            snapshots: responses.len() as i64,
            completeness: None,
        }
    }
}

/// 按仓库类型导出离线包：`GET /api/repositories/{kind}/export`。
///
/// `kind` 兼容 `cargo`/`rustup` 与 `1`/`2`。Cargo 仓库导出 `registryCode` 指定注册表
/// （缺省 `hosted`）的 crate 包；rustup 仓库按 `downloadedOnly` 导出快照离线包。
async fn export_repository(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Query(query): Query<RepositoryExportQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let kind = RepositoryKind::parse_path(&kind).map_err(ApiError::from)?;
    match kind {
        RepositoryKind::Cargo => export_cargo_repository(&state, &query, &headers).await,
        RepositoryKind::Rustup => export_rustup_repository(&state, &query, &headers).await,
    }
}

/// 按仓库类型导入离线包：`POST /api/repositories/{kind}/import`。
///
/// multipart 字段名固定为 `file`；Cargo 仓库编码通过查询参数 `registryCode` 传入，
/// rustup 仓库固定为 `rustup`。
async fn import_repository(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Query(query): Query<RepositoryExportQuery>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<RepositoryImportResponse>>, ApiError> {
    let kind = RepositoryKind::parse_path(&kind).map_err(ApiError::from)?;
    let root = state
        .storage()
        .resolve(FsPath::new(IMPORT_TEMP_DIRECTORY))
        .map_err(ApiError::from)?;
    let directory = create_temp_directory(&root).await?;
    let path = directory.join("bundle.tar");
    let written = stream_named_field_to_file(&mut multipart, "file", &path).await;
    let response = match written {
        Ok(0) => {
            cleanup_temp_directory(&directory).await;
            Err(ApiError::with_message(
                ErrorCode::RepositoryImportFileEmpty,
                "仓库导入包不能为空",
            ))
        }
        Ok(_) => {
            let result = match kind {
                RepositoryKind::Cargo => {
                    import_cargo_repository(&state, &query, path.clone()).await
                }
                RepositoryKind::Rustup => import_rustup_repository(&state, path.clone()).await,
            };
            cleanup_temp_directory(&directory).await;
            result
        }
        Err(error) => {
            cleanup_temp_directory(&directory).await;
            Err(error)
        }
    }?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 导出 Cargo 仓库离线包。
async fn export_cargo_repository(
    state: &AppState,
    query: &RepositoryExportQuery,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let service = CargoRepositoryExportService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    );
    let selection = CargoRepositoryExportSelection {
        registry_code: query.registry_code.clone(),
        package_name: None,
        package_version: None,
        source: None,
        strict: Some(true),
    };
    let bundle = service
        .create_bundle(selection)
        .await
        .map_err(ApiError::from)?;
    let path = state
        .storage()
        .resolve(FsPath::new(&bundle.relative_path))
        .map_err(ApiError::from)?;
    bundle_response(path, bundle.file_name, None, headers).await
}

/// 导入 Cargo 仓库离线包。
async fn import_cargo_repository(
    state: &AppState,
    query: &RepositoryExportQuery,
    path: PathBuf,
) -> Result<RepositoryImportResponse, ApiError> {
    let service = CargoRepositoryImportService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().cargo.import.clone(),
    );
    let response = service
        .import_bundle_from_path(path, query.registry_code.as_deref().unwrap_or(""))
        .await
        .map_err(ApiError::from)?;
    crate::search_cache::invalidate_cargo_import(state);
    Ok(RepositoryImportResponse::from_cargo(
        RepositoryKind::Cargo,
        response,
    ))
}

/// 导出 rustup 仓库离线包。
async fn export_rustup_repository(
    state: &AppState,
    query: &RepositoryExportQuery,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let selection = RustupRepositoryExportSelection {
        downloaded_only: Some(query.downloaded_only.unwrap_or(true)),
        ..Default::default()
    };
    let result = rustup_export_service(state)?
        .export_single(Some(&selection))
        .await
        .map_err(ApiError::from)?;
    let archive_path = result
        .archive_path
        .as_deref()
        .ok_or_else(|| ApiError::new(ErrorCode::RustupExportResultInvalid))?;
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

/// 导入 rustup 仓库离线包。
async fn import_rustup_repository(
    state: &AppState,
    path: PathBuf,
) -> Result<RepositoryImportResponse, ApiError> {
    let responses = rustup_importer(state)?
        .import_bundle(path, Some(RustupRepositoryImportSelection::default()))
        .await
        .map_err(ApiError::from)?;
    crate::search_cache::invalidate_rustup(state);
    Ok(RepositoryImportResponse::from_rustup(
        RepositoryKind::Rustup,
        &responses,
    ))
}

/// 构造 rustup 仓库导出服务。
fn rustup_export_service(state: &AppState) -> Result<RustupRepositoryExportService, ApiError> {
    Ok(RustupRepositoryExportService::new(
        RustupRepositoryExportPlanner::new(
            state.require_database()?.clone(),
            state.storage().clone(),
        ),
        state.storage().clone(),
        Arc::clone(state.export_capacity()),
    ))
}

/// 构造 rustup 仓库导入服务。
fn rustup_importer(state: &AppState) -> Result<RustupRepositoryV2Importer, ApiError> {
    Ok(RustupRepositoryV2Importer::new(
        state.require_database()?.clone(),
        state.storage().clone(),
    ))
}
