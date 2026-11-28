//! 仓库域路由：本地仓库 CRUD、代理聚合配置与仓库级离线包导入导出。

use std::path::Path as FsPath;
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
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::routes::cargo_repository::{bundle_response, read_single_field};
use crate::state::AppState;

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
}

/// 按仓库类型导出离线包：`GET /api/repositories/{kind}/export`。
///
/// `kind` 兼容 `cargo`/`rustup` 与 `1`/`2`。rustup 仓库离线包依赖快照能力，尚未迁移。
async fn export_repository(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Query(query): Query<RepositoryExportQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let kind = RepositoryKind::parse_path(&kind).map_err(ApiError::from)?;
    if kind != RepositoryKind::Cargo {
        return Err(ApiError::new(
            ErrorCode::RustupRepositoryV2FeatureUnsupported,
        ));
    }
    let service = CargoRepositoryExportService::from_config(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config(),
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
    bundle_response(path, bundle.file_name, None, &headers).await
}

/// 按仓库类型导入离线包：`POST /api/repositories/{kind}/import`。
///
/// multipart 字段名固定为 `file`；仓库编码通过查询参数 `registryCode` 传入。
async fn import_repository(
    State(state): State<Arc<AppState>>,
    Path(kind): Path<String>,
    Query(query): Query<RepositoryExportQuery>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<RepositoryImportResponse>>, ApiError> {
    let kind = RepositoryKind::parse_path(&kind).map_err(ApiError::from)?;
    if kind != RepositoryKind::Cargo {
        return Err(ApiError::new(
            ErrorCode::RustupRepositoryV2FeatureUnsupported,
        ));
    }
    let payload = read_single_field(&mut multipart, "file").await?;
    if payload.is_empty() {
        return Err(ApiError::with_message(
            ErrorCode::RepositoryImportFileEmpty,
            "仓库导入包不能为空",
        ));
    }
    let service = CargoRepositoryImportService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().cargo.import.clone(),
    );
    let response = service
        .import_bundle(
            payload.to_vec(),
            query.registry_code.as_deref().unwrap_or(""),
        )
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        RepositoryImportResponse::from_cargo(kind, response),
        current_request_id().into_string(),
    )))
}
