//! rustup 官方发布版本目录路由。
//!
//! 分页查询、官方同步与内置目录导入。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::EnvironmentService;
use rsp_rustup::{
    RELEASE_DEFAULT_PAGE_SIZE, RustupReleaseService, RustupReleaseSyncView,
    RustupReleaseVersionView,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{int64, ok, ok_page_of, op, query_param, reference, string, with_ok};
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
        .documented(
            "/api/rustup/releases",
            get(list),
            vec![op(
                HttpMethod::Get,
                "listRustupReleases",
                "rustup 发布",
                "分页查询发布版本目录",
                "`size` 默认 100、上限 500；`keyword` 匹配版本号。",
                vec![
                    query_param("keyword", "版本号关键字", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 100，上限 500", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("RustupReleaseVersionView"))),
            )],
        )
        .documented(
            "/api/rustup/releases/sync",
            post(sync_official),
            vec![op(
                HttpMethod::Post,
                "syncRustupReleases",
                "rustup 发布",
                "从官方同步发布目录",
                "需要在线 rustup 能力；部署模式禁止时返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupReleaseSyncView")))),
            )],
        )
        .documented(
            "/api/rustup/releases/sync-bundled",
            post(sync_bundled),
            vec![op(
                HttpMethod::Post,
                "syncBundledRustupReleases",
                "rustup 发布",
                "从内置目录同步发布版本",
                "使用编译期内置的 60 条发布目录，无需联网。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupReleaseSyncView")))),
            )],
        )
}

fn service(state: &AppState) -> Result<RustupReleaseService, ApiError> {
    Ok(RustupReleaseService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    )
    .with_health(Arc::clone(state.proxy_health())))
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
