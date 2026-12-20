//! rustup 快照查询与删除路由。
//!
//! 列表、详情、包文件、矩阵、选择项与删除。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use rsp_common::{ApiResult, PageResult};
use rsp_rustup::{
    RustupMatrixView, RustupPackageFileView, RustupSnapshotDeleteView, RustupSnapshotOptionsView,
    RustupSnapshotService, RustupSnapshotView,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage};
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
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list))
        .utoipa(routes!(get_one, delete))
        .utoipa(routes!(files))
        .utoipa(routes!(matrix))
        .utoipa(routes!(options))
}

fn service(state: &AppState) -> Result<RustupSnapshotService, ApiError> {
    Ok(RustupSnapshotService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        std::sync::Arc::clone(state.rustup_snapshots_search_cache()),
        std::sync::Arc::clone(state.rustup_package_files_search_cache()),
        std::sync::Arc::clone(state.rustup_matrix_search_cache()),
    ))
}

/// 分页查询快照：GET /api/rustup/snapshots。
#[utoipa::path(
    get,
    path = "/api/rustup/snapshots",
    operation_id = "listRustupSnapshots",
    tag = "rustup 快照",
    summary = "分页查询快照",
    description = "`keyword` 匹配请求版本、解析版本与 channel；按创建时间倒序。",
    params(
        ("keyword" = Option<String>, Query, description = "关键字，匹配版本与 channel"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<RustupSnapshotView>)
)]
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
#[utoipa::path(
    get,
    path = "/api/rustup/snapshots/{snapshot_id}",
    operation_id = "getRustupSnapshot",
    tag = "rustup 快照",
    summary = "查询快照详情",
    description = "返回版本、channel、状态、发布状态与文件/字节计数。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    responses(ApiOk<RustupSnapshotView>)
)]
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
#[utoipa::path(
    get,
    path = "/api/rustup/snapshots/{snapshot_id}/files",
    operation_id = "listRustupSnapshotFiles",
    tag = "rustup 快照",
    summary = "分页查询快照包文件",
    description = "按组件与目标过滤包文件，返回下载状态与校验摘要。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
        ("keyword" = Option<String>, Query, description = "关键字，匹配包名与文件名"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 50，上限 200"),
    ),
    responses(ApiPage<RustupPackageFileView>)
)]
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
#[utoipa::path(
    get,
    path = "/api/rustup/snapshots/{snapshot_id}/matrix",
    operation_id = "getRustupSnapshotMatrix",
    tag = "rustup 快照",
    summary = "查询目标矩阵",
    description = "返回全量 host/target/component 去重列表与分页的矩阵条目。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
        ("keyword" = Option<String>, Query, description = "关键字"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20"),
    ),
    responses(ApiOk<RustupMatrixView>)
)]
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
#[utoipa::path(
    get,
    path = "/api/rustup/snapshots/{snapshot_id}/options",
    operation_id = "getRustupSnapshotOptions",
    tag = "rustup 快照",
    summary = "查询快照可选维度",
    description = "返回可用于筛选同步任务的 host、target 与 component 列表。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    responses(ApiOk<RustupSnapshotOptionsView>)
)]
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
#[utoipa::path(
    delete,
    path = "/api/rustup/snapshots/{snapshot_id}",
    operation_id = "deleteRustupSnapshot",
    tag = "rustup 快照",
    summary = "删除快照",
    description = "`force=true` 时忽略未完成任务直接删除；物理文件在事务提交后清理。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
        ("force" = Option<bool>, Query, description = "强制删除，缺省 false"),
    ),
    responses(ApiOk<RustupSnapshotDeleteView>)
)]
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
