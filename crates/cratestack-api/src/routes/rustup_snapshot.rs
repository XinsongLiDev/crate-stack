//! rustup 快照查询与删除路由。
//!
//! 列表、详情、包文件、矩阵、选择项与删除。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_rustup::{
    CreateRustupSyncTaskRequest, PullRustupSnapshotMissingRequest, RustupMatrixView,
    RustupSnapshotDeleteView, RustupSnapshotFileQuery, RustupSnapshotFilesPageView,
    RustupSnapshotOptionsView, RustupSnapshotService, RustupSnapshotSupplementPreviewView,
    RustupSnapshotView, RustupSyncTaskView,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::params::Int32NoFormat;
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
    /// 是否属于当前选择范围。
    pub selected: Option<bool>,
    /// 是否可用。
    pub available: Option<bool>,
    /// 包文件状态。
    pub status: Option<i32>,
    /// 包名精确过滤。
    pub package_name: Option<String>,
    /// 组件类型精确过滤。
    pub component_kind: Option<String>,
    /// host triple 精确过滤。
    pub host_triple: Option<String>,
    /// target triple 精确过滤。
    pub target_triple: Option<String>,
    /// 缓存状态过滤。
    pub cache_state: Option<i32>,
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
        .utoipa(routes!(preview_supplement))
        .utoipa(routes!(supplement))
        .utoipa(routes!(pull_missing))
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
    )
    .with_import_scan_gate(std::sync::Arc::clone(state.rustup_snapshot_import_gate())))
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
        ("selected" = Option<bool>, Query, description = "是否属于当前选择范围"),
        ("available" = Option<bool>, Query, description = "是否可用"),
        ("status" = inline(Option<Int32NoFormat>), Query, description = "包文件状态码"),
        ("packageName" = Option<String>, Query, description = "包名"),
        ("componentKind" = Option<String>, Query, description = "组件类型"),
        ("hostTriple" = Option<String>, Query, description = "host triple"),
        ("targetTriple" = Option<String>, Query, description = "target triple"),
        ("cacheState" = inline(Option<Int32NoFormat>), Query, description = "缓存状态：0 未知、1 已缓存、2 缺失、3 不一致、4 失败"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 50，上限 200"),
    ),
    responses(ApiOk<RustupSnapshotFilesPageView>)
)]
async fn files(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    Query(query): Query<SnapshotFileQuery>,
) -> Result<Json<ApiResult<RustupSnapshotFilesPageView>>, ApiError> {
    let data = service(&state)?
        .list_package_files_page(
            snapshot_id,
            RustupSnapshotFileQuery {
                keyword: query.keyword,
                selected: query.selected,
                available: query.available,
                status: query.status,
                package_name: query.package_name,
                component_kind: query.component_kind,
                host_triple: query.host_triple,
                target_triple: query.target_triple,
                cache_state: query.cache_state,
                page: query.page.unwrap_or(1),
                size: query.size.unwrap_or(50),
            },
        )
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 预检快照补拉范围：POST /api/rustup/snapshots/{snapshotId}/supplement/preview。
#[utoipa::path(
    post,
    path = "/api/rustup/snapshots/{snapshot_id}/supplement/preview",
    operation_id = "previewRustupSnapshotSupplement",
    tag = "rustup 快照",
    summary = "预检快照补拉范围",
    description = "比较当前快照范围与请求范围，返回合并后的范围、新增文件数、已缓存数量、预计下载字节与告警。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    request_body(content = ref("#/components/schemas/CreateRustupSyncTaskRequest")),
    responses(ApiOk<RustupSnapshotSupplementPreviewView>)
)]
async fn preview_supplement(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<RustupSnapshotSupplementPreviewView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let request = body.map(|Json(request)| request);
    let data = service
        .preview_snapshot_supplement(snapshot_id, request)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 补拉快照范围：POST /api/rustup/snapshots/{snapshotId}/supplement。
#[utoipa::path(
    post,
    path = "/api/rustup/snapshots/{snapshot_id}/supplement",
    operation_id = "supplementRustupSnapshot",
    tag = "rustup 快照",
    summary = "追加快照补拉范围",
    description = "沿用快照版本与同一快照记录，合并请求范围并创建同步任务。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    request_body(content = ref("#/components/schemas/CreateRustupSyncTaskRequest")),
    responses(ApiOk<RustupSyncTaskView>)
)]
async fn supplement(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    crate::routes::rustup_sync_task::ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let request = body.map(|Json(request)| request);
    let data = service.supplement_snapshot(snapshot_id, request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 补齐当前范围缺失缓存：POST /api/rustup/snapshots/{snapshotId}/pull-missing。
#[utoipa::path(
    post,
    path = "/api/rustup/snapshots/{snapshot_id}/pull-missing",
    operation_id = "pullRustupSnapshotMissing",
    tag = "rustup 快照",
    summary = "补齐当前范围缺失缓存",
    description = "不扩大选择范围，仅针对当前范围内缺失或不一致的文件创建下载任务。",
    params(
        ("snapshot_id" = i64, Path, description = "快照 ID"),
    ),
    request_body(content = ref("#/components/schemas/PullRustupSnapshotMissingRequest")),
    responses(ApiOk<RustupSyncTaskView>)
)]
async fn pull_missing(
    State(state): State<Arc<AppState>>,
    Path(snapshot_id): Path<i64>,
    body: Option<Json<PullRustupSnapshotMissingRequest>>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    crate::routes::rustup_sync_task::ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let data = service.pull_snapshot_missing(snapshot_id, request).await?;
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
