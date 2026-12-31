//! rustup 内网 channel 指针路由。
//!
//! 列表、分页与快照提升。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_rustup::{
    PromoteRustupChannelRequest, RustupChannelPointerView, RustupChannelService,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage};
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
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list))
        .utoipa(routes!(promote))
}

fn service(state: &AppState) -> Result<RustupChannelService, ApiError> {
    let db = state.require_database()?.clone();
    let cache = state.sha256_cache(&db);
    Ok(
        RustupChannelService::new(db, state.storage().clone(), state.config().clone())
            .with_sha256_cache(cache),
    )
}

/// 分页列出指针：`GET /api/rustup/channels`。
#[utoipa::path(
    get,
    path = "/api/rustup/channels",
    operation_id = "listRustupChannels",
    tag = "rustup 通道",
    summary = "分页查询 channel 指针",
    description = "按通道名升序返回，`size` 默认 20、上限 100。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<RustupChannelPointerView>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ChannelPageQuery>,
) -> Result<Json<ApiResult<PageResult<RustupChannelPointerView>>>, ApiError> {
    let page = cratestack_common::normalize_page(query.page.unwrap_or(1));
    let size = cratestack_common::normalize_size(query.size.unwrap_or(20));
    let data = service(&state)?.page(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 提升快照：`POST /api/rustup/channels/{snapshotId}/promote`。
#[utoipa::path(
    post,
    path = "/api/rustup/channels/{snapshot_id}/promote",
    operation_id = "promoteRustupChannel",
    tag = "rustup 通道",
    summary = "提升快照为 channel 指针",
    description = "要求快照状态为成功、manifest 存在、无活动中同步任务且范围内可用包文件已下载并校验通过，否则返回 `RUSTUP_SNAPSHOT_INCOMPLETE`。`scopeKind` 缺省为 0（完整快照）；为 1 时按同步任务选中文件校验最小安装闭包并生成派生 manifest，指针冻结该范围。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    request_body = PromoteRustupChannelRequest,
    responses(ApiOk<RustupChannelPointerView>)
)]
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
