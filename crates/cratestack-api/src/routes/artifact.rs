//! 制品目录路由：跨域制品检索与下载。
//!
//! 检索返回统一分页包装，下载直接返回二进制流。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::artifact::{ArtifactCatalogService, ArtifactView};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::file_response::file_response_with_cache;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::params::Int32NoFormat;
use crate::openapi::responses::{ApiArtifactBinary, ApiPage};
use crate::state::AppState;

/// 制品下载内容类型。
const ARTIFACT_MEDIA_TYPE: &str = "application/octet-stream";

/// 制品检索查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactQuery {
    /// 关键词，匹配包名、包版本、文件名与摘要。
    pub keyword: Option<String>,
    /// 制品类型稳定 code。
    pub kind: Option<i32>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

impl ArtifactQuery {
    /// 规整后的页码与每页数量。
    pub fn normalized(&self) -> (u64, u64) {
        (
            cratestack_common::normalize_page(self.page.unwrap_or(1)),
            cratestack_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装制品目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(search))
        .utoipa(routes!(download))
}

/// 取制品目录服务。
fn service(state: &AppState) -> Result<ArtifactCatalogService, ApiError> {
    Ok(ArtifactCatalogService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        std::sync::Arc::clone(state.artifact_search_cache()),
    ))
}

/// 检索制品：`GET /api/artifacts`。
#[utoipa::path(
    get,
    path = "/api/artifacts",
    operation_id = "listArtifacts",
    tag = "制品",
    summary = "检索制品目录",
    description = "按关键字匹配包名、版本与文件名，`kind` 为制品类型稳定 code，结果按创建时间倒序分页。",
    params(
        ("keyword" = Option<String>, Query, description = "关键字，匹配包名、版本与文件名"),
        ("kind" = inline(Option<Int32NoFormat>), Query, description = "制品类型稳定 code"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<ArtifactView>)
)]
async fn search(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ArtifactQuery>,
) -> Result<Json<ApiResult<PageResult<ArtifactView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?
        .search(query.keyword.as_deref(), query.kind, page, size)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 下载制品：`GET /api/artifacts/{artifactId}/download`。
#[utoipa::path(
    get,
    path = "/api/artifacts/{artifact_id}/download",
    operation_id = "downloadArtifact",
    tag = "制品",
    summary = "下载制品",
    description = "直接返回二进制流，响应头包含 `Content-Length`、`ETag`、`Last-Modified`，并支持 `Range` 断点续传。",
    params(
        ("artifact_id" = i64, Path, description = "制品 ID"),
    ),
    responses(ApiArtifactBinary)
)]
async fn download(
    State(state): State<Arc<AppState>>,
    Path(artifact_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let download = service(&state)?.prepare_download(artifact_id).await?;
    let response = file_response_with_cache(
        download.path,
        download.file_name,
        ARTIFACT_MEDIA_TYPE,
        Some(download.etag),
        None,
        &headers,
    )
    .await?;
    Ok(response)
}
