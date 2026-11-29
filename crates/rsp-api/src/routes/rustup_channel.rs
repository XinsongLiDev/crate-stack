//! rustup 内网 channel 指针路由。
//!
//! 对齐 Java 版 `RustupChannelPointerController`：列表、分页与快照提升。

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_rustup::{PromoteRustupChannelRequest, RustupChannelPointerView, RustupChannelService};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// channel 列表分页参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPageQuery {
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

/// 组装 channel 指针路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/rustup/channels", get(list))
        .route("/api/rustup/channels/page", get(page))
        .route("/api/rustup/channels/{snapshot_id}/promote", post(promote))
}

fn service(state: &AppState) -> Result<RustupChannelService, ApiError> {
    Ok(RustupChannelService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    ))
}

/// 列出全部指针：`GET /api/rustup/channels`。
async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<Vec<RustupChannelPointerView>>>, ApiError> {
    let data = service(&state)?.list().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 分页列出指针：`GET /api/rustup/channels/page`。
async fn page(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ChannelPageQuery>,
) -> Result<Json<ApiResult<PageResult<RustupChannelPointerView>>>, ApiError> {
    let page = rsp_common::normalize_page(query.page.unwrap_or(1));
    let size = rsp_common::normalize_size(query.size.unwrap_or(20));
    let data = service(&state)?.page(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 提升快照：`POST /api/rustup/channels/{snapshotId}/promote`。
async fn promote(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    Json(request): Json<PromoteRustupChannelRequest>,
) -> Result<Json<ApiResult<RustupChannelPointerView>>, ApiError> {
    let data = service(&state)?.promote(snapshot_id, request).await?;
    crate::search_cache::invalidate_rustup(&state);
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
