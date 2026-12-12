//! 制品目录路由：跨域制品检索与下载。
//!
//! 检索返回统一分页包装，下载直接返回二进制流。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use rsp_common::{ApiResult, PageResult};
use rsp_platform::artifact::{ArtifactCatalogService, ArtifactView};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::file_response::{FileResponse, build_file_response};
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    file, int64, integer, ok_page_of, only, op, path_id, query_param, reference, string, with_ok,
};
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
            rsp_common::normalize_page(self.page.unwrap_or(1)),
            rsp_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装制品目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .documented(
            "/api/artifacts",
            get(search),
            vec![
                op(
                    HttpMethod::Get,
                    "listArtifacts",
                    "制品",
                    "检索制品目录",
                    "按关键字匹配包名、版本与文件名，`kind` 为制品类型稳定 code，结果按创建时间倒序分页。",
                    vec![
                        query_param("keyword", "关键字，匹配包名、版本与文件名", string()),
                        query_param("kind", "制品类型稳定 code", integer()),
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("ArtifactView"))),
            ),
            ],
        )
        .documented(
            "/api/artifacts/{artifact_id}/download",
            get(download),
            vec![
                op(
                    HttpMethod::Get,
                    "downloadArtifact",
                    "制品",
                    "下载制品",
                    "直接返回二进制流，响应头包含 `Content-Length`、`ETag`、`Last-Modified`，并支持 `Range` 断点续传。",
                    vec![path_id("artifact_id", "制品 ID")],
                    None,
                    only(file("制品二进制流")),
                ),
            ],
        )
}

/// 取制品目录服务。
fn service(state: &AppState) -> Result<ArtifactCatalogService, ApiError> {
    Ok(ArtifactCatalogService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        std::sync::Arc::clone(state.search_cache()),
    ))
}

/// 检索制品：`GET /api/artifacts`。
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
async fn download(
    State(state): State<Arc<AppState>>,
    Path(artifact_id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let download = service(&state)?.prepare_download(artifact_id).await?;
    let response = FileResponse::from_path(
        download.path,
        download.file_name,
        ARTIFACT_MEDIA_TYPE,
        false,
        Some(download.etag),
    )
    .await?;
    Ok(build_file_response(response, &headers).await?)
}
