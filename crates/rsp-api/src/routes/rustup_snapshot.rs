//! rustup 快照查询与删除路由。
//!
//! 列表、详情、包文件、矩阵、选择项与删除。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use rsp_common::{ApiResult, PageResult};
use rsp_rustup::{
    RustupMatrixView, RustupPackageFileView, RustupSnapshotDeleteView, RustupSnapshotOptionsView,
    RustupSnapshotService, RustupSnapshotView,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    boolean, int64, ok, ok_page_of, op, path_id, query_param, reference, string, with_ok,
};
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
        .documented(
            "/api/rustup/snapshots",
            get(list),
            vec![op(
                HttpMethod::Get,
                "listRustupSnapshots",
                "rustup 快照",
                "分页查询快照",
                "`keyword` 匹配请求版本、解析版本与 channel；按创建时间倒序。",
                vec![
                    query_param("keyword", "关键字，匹配版本与 channel", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("RustupSnapshotView"))),
            )],
        )
        .documented(
            "/api/rustup/snapshots/{snapshot_id}",
            get(get_one).delete(delete),
            vec![
                op(
                    HttpMethod::Get,
                    "getRustupSnapshot",
                    "rustup 快照",
                    "查询快照详情",
                    "返回版本、channel、状态、发布状态与文件/字节计数。",
                    vec![path_id("snapshot_id", "快照 ID")],
                    None,
                    with_ok(ok(Some(reference("RustupSnapshotView")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteRustupSnapshot",
                    "rustup 快照",
                    "删除快照",
                    "`force=true` 时忽略未完成任务直接删除；物理文件在事务提交后清理。",
                    vec![
                        path_id("snapshot_id", "快照 ID"),
                        query_param("force", "强制删除，缺省 false", boolean()),
                    ],
                    None,
                    with_ok(ok(Some(reference("RustupSnapshotDeleteView")))),
                ),
            ],
        )
        .documented(
            "/api/rustup/snapshots/{snapshot_id}/files",
            get(files),
            vec![op(
                HttpMethod::Get,
                "listRustupSnapshotFiles",
                "rustup 快照",
                "分页查询快照包文件",
                "按组件与目标过滤包文件，返回下载状态与校验摘要。",
                vec![
                    path_id("snapshot_id", "快照 ID"),
                    query_param("keyword", "关键字，匹配包名与文件名", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 50，上限 200", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("RustupPackageFileView"))),
            )],
        )
        .documented(
            "/api/rustup/snapshots/{snapshot_id}/matrix",
            get(matrix),
            vec![op(
                HttpMethod::Get,
                "getRustupSnapshotMatrix",
                "rustup 快照",
                "查询目标矩阵",
                "返回全量 host/target/component 去重列表与分页的矩阵条目。",
                vec![
                    path_id("snapshot_id", "快照 ID"),
                    query_param("keyword", "关键字", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupMatrixView")))),
            )],
        )
        .documented(
            "/api/rustup/snapshots/{snapshot_id}/options",
            get(options),
            vec![op(
                HttpMethod::Get,
                "getRustupSnapshotOptions",
                "rustup 快照",
                "查询快照可选维度",
                "返回可用于筛选同步任务的 host、target 与 component 列表。",
                vec![path_id("snapshot_id", "快照 ID")],
                None,
                with_ok(ok(Some(reference("RustupSnapshotOptionsView")))),
            )],
        )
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
