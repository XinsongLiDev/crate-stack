//! rustup 官方发布版本目录路由。
//!
//! 分页查询、官方同步与内置目录导入。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::EnvironmentService;
use cratestack_rustup::{
    RELEASE_DEFAULT_PAGE_SIZE, RustupReleaseService, RustupReleaseSyncView,
    RustupReleaseVersionView,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage};
use crate::state::AppState;

/// 版本目录列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseListQuery {
    /// 版本或日期关键字。
    pub keyword: Option<String>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量，默认 100，上限 500。
    pub size: Option<u64>,
}

/// 组装版本目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list))
        .utoipa(routes!(sync_official))
        .utoipa(routes!(sync_bundled))
}

fn service(state: &AppState) -> Result<RustupReleaseService, ApiError> {
    Ok(RustupReleaseService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    )
    .with_health(Arc::clone(state.proxy_health()))
    .with_runtime(Arc::clone(state.proxy_runtime())))
}

/// 分页查询发布版本：GET /api/rustup/releases。
#[utoipa::path(
    get,
    path = "/api/rustup/releases",
    operation_id = "listRustupReleases",
    tag = "rustup 发布",
    summary = "分页查询发布版本目录",
    description = "`size` 默认 100、上限 500；`keyword` 匹配版本号。",
    params(
        ("keyword" = Option<String>, Query, description = "版本号关键字"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 100，上限 500"),
    ),
    responses(ApiPage<RustupReleaseVersionView>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReleaseListQuery>,
) -> Result<Json<ApiResult<PageResult<RustupReleaseVersionView>>>, ApiError> {
    let data = service(&state)?
        .list(
            query.keyword.as_deref(),
            query.page.unwrap_or(1),
            query.size.unwrap_or(RELEASE_DEFAULT_PAGE_SIZE),
        )
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 从官方公告页同步：POST /api/rustup/releases/sync。
#[utoipa::path(
    post,
    path = "/api/rustup/releases/sync",
    operation_id = "syncRustupReleases",
    tag = "rustup 发布",
    summary = "从官方同步发布目录",
    description = "需要在线 rustup 能力；部署模式禁止时返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`。",
    responses(ApiOk<RustupReleaseSyncView>)
)]
async fn sync_official(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupReleaseSyncView>>, ApiError> {
    let environment = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    }
    .with_probe_cache(state.proxy_runtime().probe_cache());
    environment.require_online_rustup_allowed().await?;
    let data = service(&state)?.sync_official().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 从内置目录导入：POST /api/rustup/releases/sync-bundled。
#[utoipa::path(
    post,
    path = "/api/rustup/releases/sync-bundled",
    operation_id = "syncBundledRustupReleases",
    tag = "rustup 发布",
    summary = "从内置目录同步发布版本",
    description = "使用编译期内置的 60 条发布目录，无需联网。",
    responses(ApiOk<RustupReleaseSyncView>)
)]
async fn sync_bundled(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupReleaseSyncView>>, ApiError> {
    let data = service(&state)?.sync_bundled().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
