//! rustup 官方发布版本目录路由。
//!
//! 对齐 Java 版 `RustupReleaseVersionController`：分页查询、官方同步与内置目录导入。

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::EnvironmentService;
use rsp_rustup::{
    RELEASE_DEFAULT_PAGE_SIZE, RustupReleaseService, RustupReleaseSyncView,
    RustupReleaseVersionView,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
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
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/rustup/releases", get(list))
        .route("/api/rustup/releases/sync", post(sync_official))
        .route("/api/rustup/releases/sync-bundled", post(sync_bundled))
}

fn service(state: &AppState) -> Result<RustupReleaseService, ApiError> {
    Ok(RustupReleaseService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    ))
}

/// 分页查询发布版本：GET /api/rustup/releases。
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
async fn sync_official(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupReleaseSyncView>>, ApiError> {
    let environment = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    };
    environment.require_online_rustup_allowed().await?;
    let data = service(&state)?.sync_official().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 从内置目录导入：POST /api/rustup/releases/sync-bundled。
async fn sync_bundled(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupReleaseSyncView>>, ApiError> {
    let data = service(&state)?.sync_bundled().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
