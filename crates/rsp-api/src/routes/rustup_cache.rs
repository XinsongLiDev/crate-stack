//! rustup 代理缓存管理端点：列出已拉取的 dist/update 缓存并按需裁剪。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use rsp_common::ApiResult;
use rsp_rustup::{
    RustupCachePageView, RustupCacheQuery, RustupCacheService, TrimRustupCacheRequest,
    TrimRustupCacheView,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, int64, integer, json_body, obj, ok, op, query_param, reference, string, with_ok,
};
use crate::state::AppState;

/// 缓存列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheListQuery {
    /// 关键字，匹配缓存键与存储路径。
    pub keyword: Option<String>,
    /// 命名空间 code：4 dist、5 update、6 manifest。
    pub namespace: Option<i32>,
    /// 来源代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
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
                "分页查询已拉取的 rustup 缓存",
                "只返回 rustup dist / update / manifest 三个命名空间；按最近访问时间倒序。",
                vec![
                    query_param("keyword", "关键字，匹配缓存键与存储路径", string()),
                    query_param(
                        "namespace",
                        "命名空间 code：4 dist、5 update、6 manifest",
                        integer(),
                    ),
                    query_param("proxyRepositoryId", "来源代理仓库 ID", int64()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 200", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupCachePageView")))),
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
                "传 entryIds 精确删除，或按代理 / 命名空间 / 时间批量裁剪；dryRun=true 不删文件，按与真实执行相同的判据返回 matchedEntries、deletedEntries（计划删除）、retainedEntries 与 bytesFreed（按登记体积估算）。仍被快照引用、正在下载或位于引导目录的文件一律保留。",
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
            page: query.page.unwrap_or(1),
            size: query.size.unwrap_or(20),
        })
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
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
