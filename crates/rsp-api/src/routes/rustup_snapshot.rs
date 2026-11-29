//! rustup 快照查询与删除路由。
//!
//! 对齐 Java 版 RustupSnapshotController：列表、详情、包文件、矩阵、选择项与删除。

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use rsp_common::{ApiResult, PageResult};
use rsp_rustup::{
    RustupMatrixView, RustupPackageFileView, RustupSnapshotDeleteView, RustupSnapshotOptionsView,
    RustupSnapshotService, RustupSnapshotView,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 快照列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotListQuery {
    /// 版本关键字。
    pub keyword: Option<String>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

/// 快照内包文件查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileQuery {
    /// 关键字。
    pub keyword: Option<String>,
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

/// 快照删除查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDeleteQuery {
    /// 是否强制删除被 channel 指针引用的快照。
    pub force: Option<bool>,
}

/// 组装快照路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/rustup/snapshots", get(list))
        .route(
            "/api/rustup/snapshots/{snapshot_id}",
            get(get_one).delete(delete),
        )
        .route("/api/rustup/snapshots/{snapshot_id}/files", get(files))
        .route("/api/rustup/snapshots/{snapshot_id}/matrix", get(matrix))
        .route("/api/rustup/snapshots/{snapshot_id}/options", get(options))
}

fn service(state: &AppState) -> Result<RustupSnapshotService, ApiError> {
    Ok(RustupSnapshotService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        std::sync::Arc::clone(state.search_cache()),
    ))
}

/// 分页查询快照：GET /api/rustup/snapshots。
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SnapshotListQuery>,
) -> Result<Json<ApiResult<PageResult<RustupSnapshotView>>>, ApiError> {
    let data = service(&state)?
        .list(
            query.keyword.as_deref(),
            query.page.unwrap_or(1),
            query.size.unwrap_or(20),
        )
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 查询快照详情：GET /api/rustup/snapshots/{snapshotId}。
async fn get_one(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSnapshotView>>, ApiError> {
    let data = service(&state)?.get(snapshot_id).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 分页查询包文件：GET /api/rustup/snapshots/{snapshotId}/files。
async fn files(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    Query(query): Query<SnapshotFileQuery>,
) -> Result<Json<ApiResult<PageResult<RustupPackageFileView>>>, ApiError> {
    let data = service(&state)?
        .list_package_files(
            snapshot_id,
            query.keyword.as_deref(),
            query.page.unwrap_or(1),
            query.size.unwrap_or(50),
        )
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 查询工具链矩阵：GET /api/rustup/snapshots/{snapshotId}/matrix。
async fn matrix(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    Query(query): Query<SnapshotFileQuery>,
) -> Result<Json<ApiResult<RustupMatrixView>>, ApiError> {
    let data = service(&state)?
        .matrix(
            snapshot_id,
            query.keyword.as_deref(),
            query.page.unwrap_or(1),
            query.size.unwrap_or(50),
        )
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 查询选择项：GET /api/rustup/snapshots/{snapshotId}/options。
async fn options(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSnapshotOptionsView>>, ApiError> {
    let data = service(&state)?.options(snapshot_id).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 删除快照：DELETE /api/rustup/snapshots/{snapshotId}。
async fn delete(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    Query(query): Query<SnapshotDeleteQuery>,
) -> Result<Json<ApiResult<RustupSnapshotDeleteView>>, ApiError> {
    let data = service(&state)?
        .delete(snapshot_id, query.force.unwrap_or(false))
        .await?;
    crate::search_cache::invalidate_rustup(&state);
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
