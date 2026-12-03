//! rustup 内网 channel 指针路由。
//!
//! 对齐 Java 版 `RustupChannelPointerController`：列表、分页与快照提升。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_rustup::{PromoteRustupChannelRequest, RustupChannelPointerView, RustupChannelService};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    int64, item_or_page, json_body, obj, ok, ok_page, op, path_id, query_param, reference, string,
    with_ok,
};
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
    let promote_body = obj(
        &[("channel", string()), ("description", string())],
        &["channel"],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/rustup/channels",
            get(list),
            vec![
                op(
                    HttpMethod::Get,
                    "listRustupChannels",
                    "rustup 通道",
                    "查询全部 channel 指针",
                    "不带 `page` 与 `size` 时返回 stable、beta、nightly 三个通道当前指向的快照数组；出现任一参数时按 `page`/`size` 返回分页结构。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                    ],
                    None,
                    with_ok(ok(Some(item_or_page(
                        reference("RustupChannelPointerView"),
                        "PageResult",
                    )))),
                ),
            ],
        )
        .documented(
            "/api/rustup/channels/page",
            get(page),
            vec![
                op(
                    HttpMethod::Get,
                    "pageRustupChannels",
                    "rustup 通道",
                    "分页查询 channel 指针",
                    "按通道名升序返回，`size` 默认 20、上限 100。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
            ],
        )
        .documented(
            "/api/rustup/channels/{snapshot_id}/promote",
            post(promote),
            vec![
                op(
                    HttpMethod::Post,
                    "promoteRustupChannel",
                    "rustup 通道",
                    "提升快照为 channel 指针",
                    "要求快照状态为成功、manifest 存在且全部可用包文件已下载并校验通过，否则返回 `RUSTUP_SNAPSHOT_INCOMPLETE`。",
                    vec![path_id("snapshot_id", "快照 ID")],
                    Some(json_body(promote_body, true)),
                    with_ok(ok(Some(reference("RustupChannelPointerView")))),
                ),
            ],
        )
}

fn service(state: &AppState) -> Result<RustupChannelService, ApiError> {
    Ok(RustupChannelService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().clone(),
    ))
}

/// 列出指针：`GET /api/rustup/channels`。
///
/// 未提供 `page` 与 `size` 时返回全量数组，保持旧客户端兼容；只要出现任一参数
/// 就返回分页结构，与 Java 版同一路径上的双映射保持一致。
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ChannelPageQuery>,
) -> Result<Response, ApiError> {
    if query.page.is_none() && query.size.is_none() {
        let data = service(&state)?.list().await?;
        return Ok(Json(ApiResult::ok(data, current_request_id().into_string())).into_response());
    }
    let page = rsp_common::normalize_page(query.page.unwrap_or(1));
    let size = rsp_common::normalize_size(query.size.unwrap_or(20));
    let data = service(&state)?.page(page, size).await?;
    Ok(Json(ApiResult::ok(data, current_request_id().into_string())).into_response())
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
