//! rustup 代理缓存管理端点：统一列出代理缓存、快照包文件与本地 manifest，
//! 提供语义筛选、文件下载、按需裁剪，以及基于本地 manifest 的发现与拉取。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use rsp_common::ApiResult;
use rsp_rustup::{
    RUSTUP_MEDIA_TYPE, RustupCacheDiscoveryPageView, RustupCacheDiscoveryQuery,
    RustupCachePageView, RustupCacheQuery, RustupCacheService, TrimRustupCacheRequest,
    TrimRustupCacheView,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::file_response::file_response_with_cache;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, file, int64, integer, json_body, obj, ok, only, op, path_id, query_param,
    reference, string, with_ok,
};
use crate::state::AppState;

/// 缓存列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheListQuery {
    /// 关键字，匹配缓存键、存储路径与文件语义。
    pub keyword: Option<String>,
    /// 命名空间 code：4 dist、5 update、6 manifest。
    pub namespace: Option<i32>,
    /// 来源代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 来源 code：1 代理缓存、2 快照包文件、3 本地 manifest。
    pub source: Option<i32>,
    /// 版本，包含匹配。
    pub version: Option<String>,
    /// 平台 triple，精确匹配宿主或目标平台。
    pub platform: Option<String>,
    /// 组件，包名包含或组件类型精确匹配。
    pub component: Option<String>,
    /// 文件类型 code：1 manifest、2 checksum、3 archive、4 executable、5 other。
    pub file_type: Option<i32>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

/// 已缓存清单发现查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheDiscoveryQuery {
    /// 关键字。
    pub keyword: Option<String>,
    /// 版本，包含匹配。
    pub version: Option<String>,
    /// 平台 triple，精确匹配宿主或目标平台。
    pub platform: Option<String>,
    /// 组件，包名包含或组件类型精确匹配。
    pub component: Option<String>,
    /// 文件类型 code。
    pub file_type: Option<i32>,
    /// 是否已缓存。
    pub cached: Option<bool>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

/// 本地 manifest 下载查询参数。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestDownloadQuery {
    /// dist 目录下的 manifest 相对路径。
    pub path: String,
}

/// 注册 rustup 缓存路由。
pub fn routes() -> DocumentedRoutes {
    let trim = obj(
        &[
            ("entryIds", array(int64())),
            ("proxyRepositoryId", int64()),
            ("namespace", integer()),
            ("before", string()),
            ("dryRun", boolean()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/rustup/cache",
            get(list_cache),
            vec![op(
                HttpMethod::Get,
                "listRustupCache",
                "rustup 缓存",
                "分页查询 rustup 缓存",
                "统一合并代理缓存（命名空间 4/5/6）、已下载的快照包文件与本地 manifest，按规范化存储路径去重；支持按来源、版本、平台、组件与文件类型筛选，按最近访问时间倒序。",
                vec![
                    query_param("keyword", "关键字，匹配缓存键、存储路径与文件语义", string()),
                    query_param(
                        "namespace",
                        "命名空间 code：4 dist、5 update、6 manifest",
                        integer(),
                    ),
                    query_param("proxyRepositoryId", "来源代理仓库 ID", int64()),
                    query_param(
                        "source",
                        "来源 code：1 代理缓存、2 快照包文件、3 本地 manifest",
                        integer(),
                    ),
                    query_param("version", "版本，包含匹配", string()),
                    query_param(
                        "platform",
                        "平台 triple，精确匹配宿主或目标平台",
                        string(),
                    ),
                    query_param("component", "组件，包名包含或组件类型精确匹配", string()),
                    query_param(
                        "fileType",
                        "文件类型 code：1 manifest、2 checksum、3 archive、4 executable、5 other",
                        integer(),
                    ),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 200", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupCachePageView")))),
            )],
        )
        .documented(
            "/api/rustup/cache/discovery",
            get(discovery),
            vec![op(
                HttpMethod::Get,
                "discoverRustupCacheFiles",
                "rustup 缓存",
                "检索本地已缓存清单文件",
                "解析本地已缓存的 channel manifest（排除 client-manifests），返回清单声明的文件、缓存命中状态与可拉取地址；支持版本、平台、组件、文件类型与是否已缓存筛选。",
                vec![
                    query_param("keyword", "关键字，匹配清单与文件字段", string()),
                    query_param("version", "版本，包含匹配", string()),
                    query_param(
                        "platform",
                        "平台 triple，精确匹配宿主或目标平台",
                        string(),
                    ),
                    query_param("component", "组件，包名包含或组件类型精确匹配", string()),
                    query_param(
                        "fileType",
                        "文件类型 code：1 manifest、2 checksum、3 archive、4 executable、5 other",
                        integer(),
                    ),
                    query_param("cached", "是否已缓存", boolean()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 200", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupCacheDiscoveryPageView")))),
            )],
        )
        .documented(
            "/api/rustup/cache/entries/{source}/{id}/download",
            get(download_cache_entry),
            vec![op(
                HttpMethod::Get,
                "downloadRustupCacheEntry",
                "rustup 缓存",
                "下载缓存条目",
                "按统一缓存条目的来源 code 与 ID 直接返回二进制流；响应头包含 Content-Length、ETag、Last-Modified，并支持 Range 断点续传。",
                vec![
                    path_id("source", "缓存来源 code：1 代理缓存、2 快照包文件"),
                    path_id("id", "缓存条目 ID"),
                ],
                None,
                only(file("缓存文件二进制流")),
            )],
        )
        .documented(
            "/api/rustup/cache/manifests/download",
            get(download_local_manifest),
            vec![op(
                HttpMethod::Get,
                "downloadRustupLocalManifest",
                "rustup 缓存",
                "下载本地 manifest",
                "按 dist 目录下的相对路径下载本地已缓存的 channel manifest，直接返回二进制流并支持 Range。",
                vec![query_param(
                    "path",
                    "dist 目录下的 manifest 相对路径，例如 channel-rust-stable.toml",
                    string(),
                )],
                None,
                only(file("manifest 二进制流")),
            )],
        )
        .documented(
            "/api/rustup/cache/trim",
            post(trim_cache),
            vec![op(
                HttpMethod::Post,
                "trimRustupCache",
                "rustup 缓存",
                "裁剪已拉取的 rustup 缓存",
                "传 entryIds 精确删除，或按代理 / 命名空间 / 时间批量裁剪；dryRun=true 不删文件，按与真实执行相同的判据返回 matchedEntries、deletedEntries（计划删除）、retainedEntries 与 bytesFreed（按登记体积估算）。只作用于 proxy_cache_entry，仍被快照引用、正在下载或位于引导目录的文件一律保留。",
                vec![],
                Some(json_body(trim, false)),
                with_ok(ok(Some(reference("TrimRustupCacheView")))),
            )],
        )
}

fn service(state: &AppState) -> Result<RustupCacheService, ApiError> {
    Ok(RustupCacheService::new(
        state.require_database()?.clone(),
        state.config().clone(),
        state.storage().clone(),
    ))
}

async fn list_cache(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CacheListQuery>,
) -> Result<Json<ApiResult<RustupCachePageView>>, ApiError> {
    let data = service(&state)?
        .list(&RustupCacheQuery {
            keyword: query.keyword,
            namespace: query.namespace,
            proxy_repository_id: query.proxy_repository_id,
            source: query.source,
            version: query.version,
            platform: query.platform,
            component: query.component,
            file_type: query.file_type,
            page: query.page.unwrap_or(1),
            size: query.size.unwrap_or(20),
        })
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn discovery(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CacheDiscoveryQuery>,
) -> Result<Json<ApiResult<RustupCacheDiscoveryPageView>>, ApiError> {
    let data = service(&state)?
        .discovery(&RustupCacheDiscoveryQuery {
            keyword: query.keyword,
            version: query.version,
            platform: query.platform,
            component: query.component,
            file_type: query.file_type,
            cached: query.cached,
            page: query.page.unwrap_or(1),
            size: query.size.unwrap_or(20),
        })
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn download_cache_entry(
    State(state): State<Arc<AppState>>,
    Path((source, id)): Path<(i32, i64)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let download = service(&state)?.prepare_download(source, id).await?;
    let response = file_response_with_cache(
        download.path,
        download.file_name,
        RUSTUP_MEDIA_TYPE,
        download.etag,
        None,
        &headers,
    )
    .await?;
    Ok(response)
}

async fn download_local_manifest(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ManifestDownloadQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let download = service(&state)?
        .prepare_local_manifest_download(&query.path)
        .await?;
    let response = file_response_with_cache(
        download.path,
        download.file_name,
        RUSTUP_MEDIA_TYPE,
        download.etag,
        None,
        &headers,
    )
    .await?;
    Ok(response)
}

async fn trim_cache(
    State(state): State<Arc<AppState>>,
    body: Option<Json<TrimRustupCacheRequest>>,
) -> Result<Json<ApiResult<TrimRustupCacheView>>, ApiError> {
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let data = service(&state)?.trim(&request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
