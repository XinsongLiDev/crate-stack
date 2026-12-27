//! rustup 同步任务端点。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::environment::EnvironmentService;
use cratestack_rustup::{
    CreateRustupSyncTaskRequest, RustupMetadataCheckRequest, RustupMetadataCheckService,
    RustupMetadataCheckView, RustupSyncTaskControlView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskView,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::params::Int32NoFormat;
use crate::openapi::responses::{ApiNoData, ApiOk, ApiPage};
use crate::state::AppState;

/// 注册 rustup 同步任务路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(check_metadata))
        .utoipa(routes!(create_task, list_tasks))
        .utoipa(routes!(get_task, delete_task))
        .utoipa(routes!(list_files))
        .utoipa(routes!(live_task))
        .utoipa(routes!(pause_task))
        .utoipa(routes!(resume_task))
        .utoipa(routes!(stop_task))
        .utoipa(routes!(cancel_task))
        .utoipa(routes!(retry_failed))
        .utoipa(routes!(supplement_task))
}

/// 任务列表查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskListQuery {
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
    /// 任务状态过滤。
    pub status: Option<i32>,
}

/// 任务文件列表查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFileQuery {
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
    /// 文件状态过滤。
    pub status: Option<i32>,
}

/// 实时视图查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskLiveQuery {
    /// 文件页码。
    pub file_page: Option<u64>,
    /// 文件每页数量。
    pub file_size: Option<u64>,
    /// 文件状态过滤。
    pub file_status: Option<i32>,
}

/// 删除任务查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDeleteQuery {
    /// 是否强制删除。
    pub force: Option<bool>,
}

#[utoipa::path(
    post,
    path = "/api/rustup/metadata-check",
    operation_id = "checkRustupMetadata",
    tag = "rustup 同步",
    summary = "预检代理元数据",
    description = "在创建任务前逐个代理拉取 manifest，返回每个代理的可用性、耗时与解析结果；只读上游，不写缓存、不改快照。",
    request_body(content = ref("#/components/schemas/RustupMetadataCheckRequest")),
    responses(ApiOk<RustupMetadataCheckView>)
)]
async fn check_metadata(
    State(state): State<Arc<AppState>>,
    body: Option<Json<RustupMetadataCheckRequest>>,
) -> Result<Json<ApiResult<RustupMetadataCheckView>>, ApiError> {
    ensure_online(&state).await?;
    let service = RustupMetadataCheckService::new(
        state.require_database()?.clone(),
        state.config().clone(),
        state.storage().clone(),
    )
    .with_health(Arc::clone(state.proxy_health()))
    .with_runtime(Arc::clone(state.proxy_runtime()));
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let view = service.check(&request).await?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks",
    operation_id = "createRustupSyncTask",
    tag = "rustup 同步",
    summary = "创建同步任务",
    description = "解析版本、创建快照并生成下载任务；`proxySelectionMode` 取 1 自动、2 指定。",
    request_body(content = ref("#/components/schemas/CreateRustupSyncTaskRequest")),
    responses(ApiOk<RustupSyncTaskView>)
)]
async fn create_task(
    State(state): State<Arc<AppState>>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let request = body.map(|Json(request)| request);
    let task = service.create_task(request).await?;
    Ok(Json(ApiResult::ok(
        task,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/supplement",
    operation_id = "supplementRustupSyncTask",
    tag = "rustup 同步",
    summary = "补拉同步任务",
    description = "为已结束的同步任务追加平台或组件并新建补拉任务；固定沿用源任务解析版本，合并源任务范围，已缓存且校验通过的文件直接跳过。",
    params(
        ("task_id" = i64, Path, description = "源同步任务 ID"),
    ),
    request_body(content = ref("#/components/schemas/CreateRustupSyncTaskRequest")),
    responses(ApiOk<RustupSyncTaskView>)
)]
async fn supplement_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let request = body.map(|Json(request)| request);
    let task = service.supplement_task(task_id, request).await?;
    Ok(Json(ApiResult::ok(
        task,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/rustup/sync-tasks",
    operation_id = "listRustupSyncTasks",
    tag = "rustup 同步",
    summary = "分页查询同步任务",
    description = "`status` 为任务状态稳定 code；按创建时间倒序。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
        ("status" = inline(Option<Int32NoFormat>), Query, description = "任务状态稳定 code"),
    ),
    responses(ApiPage<RustupSyncTaskView>)
)]
async fn list_tasks(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TaskListQuery>,
) -> Result<Json<ApiResult<PageResult<RustupSyncTaskView>>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let page = service.list(query.page, query.size, query.status).await?;
    Ok(Json(ApiResult::ok(
        page,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/rustup/sync-tasks/{task_id}",
    operation_id = "getRustupSyncTask",
    tag = "rustup 同步",
    summary = "查询同步任务详情",
    description = "返回任务状态、阶段、文件计数与暂停/停止标记。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskView>)
)]
async fn get_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let task = service.get(task_id).await?;
    Ok(Json(ApiResult::ok(
        task,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/rustup/sync-tasks/{task_id}/files",
    operation_id = "listRustupSyncTaskFiles",
    tag = "rustup 同步",
    summary = "分页查询任务文件",
    description = "`status` 为文件状态稳定 code；返回下载进度与最近一次失败原因。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
        ("status" = inline(Option<Int32NoFormat>), Query, description = "文件状态稳定 code"),
    ),
    responses(ApiPage<RustupSyncTaskFileView>)
)]
async fn list_files(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
    Query(query): Query<TaskFileQuery>,
) -> Result<Json<ApiResult<PageResult<RustupSyncTaskFileView>>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let page = service
        .list_files(task_id, query.page, query.size, query.status)
        .await?;
    Ok(Json(ApiResult::ok(
        page,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/rustup/sync-tasks/{task_id}/live",
    operation_id = "getRustupSyncTaskLive",
    tag = "rustup 同步",
    summary = "查询任务实时视图",
    description = "一次返回任务本体、可选维度与当前可用操作，供前端轮询。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
        ("filePage" = Option<i64>, Query, description = "文件页码，默认 1"),
        ("fileSize" = Option<i64>, Query, description = "文件每页数量，默认 20"),
        ("fileStatus" = inline(Option<Int32NoFormat>), Query, description = "文件状态过滤"),
    ),
    responses(ApiOk<RustupSyncTaskLiveView>)
)]
async fn live_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
    Query(query): Query<TaskLiveQuery>,
) -> Result<Json<ApiResult<RustupSyncTaskLiveView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let live = service
        .live(task_id, query.file_page, query.file_size, query.file_status)
        .await?;
    Ok(Json(ApiResult::ok(
        live,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/pause",
    operation_id = "pauseRustupSyncTask",
    tag = "rustup 同步",
    summary = "暂停同步任务",
    description = "请求置位后，下载执行器在当前文件结束时挂起。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskControlView>)
)]
async fn pause_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskControlView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let result = service.pause(task_id).await?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/resume",
    operation_id = "resumeRustupSyncTask",
    tag = "rustup 同步",
    summary = "恢复同步任务",
    description = "清除暂停标记并继续下载剩余文件。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskControlView>)
)]
async fn resume_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskControlView>>, ApiError> {
    ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let result = service.resume(task_id).await?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/stop",
    operation_id = "stopRustupSyncTask",
    tag = "rustup 同步",
    summary = "停止同步任务",
    description = "置位停止标记，任务转为已停止，可后续重试失败文件。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskControlView>)
)]
async fn stop_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskControlView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let result = service.stop(task_id).await?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/cancel",
    operation_id = "cancelRustupSyncTask",
    tag = "rustup 同步",
    summary = "取消同步任务",
    description = "取消后任务不可恢复，需重新创建。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskControlView>)
)]
async fn cancel_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskControlView>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    let result = service.cancel(task_id).await?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    post,
    path = "/api/rustup/sync-tasks/{task_id}/retry-failed",
    operation_id = "retryRustupSyncTaskFailed",
    tag = "rustup 同步",
    summary = "重试失败文件",
    description = "把失败文件重置为待下载并重新入队。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
    ),
    responses(ApiOk<RustupSyncTaskControlView>)
)]
async fn retry_failed(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
) -> Result<Json<ApiResult<RustupSyncTaskControlView>>, ApiError> {
    ensure_online(&state).await?;
    let service = state.rustup_sync_task_service()?;
    let result = service.retry_failed(task_id).await?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    delete,
    path = "/api/rustup/sync-tasks/{task_id}",
    operation_id = "deleteRustupSyncTask",
    tag = "rustup 同步",
    summary = "删除同步任务",
    description = "`force=true` 时先停止任务再删除。",
    params(
        ("task_id" = i64, Path, description = "同步任务 ID"),
        ("force" = Option<bool>, Query, description = "强制删除，缺省 false"),
    ),
    responses(ApiNoData)
)]
async fn delete_task(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<i64>,
    Query(query): Query<TaskDeleteQuery>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    let service = state.rustup_sync_task_service()?;
    service
        .delete(task_id, query.force.unwrap_or(false))
        .await?;
    crate::search_cache::invalidate_rustup(&state);
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}

/// 校验当前部署模式允许在线 rustup 同步。
pub(crate) async fn ensure_online(state: &AppState) -> Result<(), ApiError> {
    let environment = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    }
    .with_probe_cache(state.proxy_runtime().probe_cache());
    environment.require_online_rustup_allowed().await?;
    Ok(())
}
