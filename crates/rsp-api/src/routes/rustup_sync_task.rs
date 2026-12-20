//! rustup 同步任务端点。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::environment::EnvironmentService;
use rsp_rustup::{
    CreateRustupSyncTaskRequest, RustupMetadataCheckRequest, RustupMetadataCheckService,
    RustupMetadataCheckView, RustupSyncTaskControlView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskView,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, int64, integer, json_body, obj, ok, ok_page_of, op, path_id, query_param,
    reference, string, with_ok,
};
use crate::state::AppState;

/// 注册 rustup 同步任务路由。
pub fn routes() -> DocumentedRoutes {
    let create = obj(
        &[
            ("channel", string()),
            ("target", string()),
            ("version", string()),
            ("mode", integer()),
            ("includeRustup", boolean()),
            ("hostTriples", array(string())),
            ("targetTriples", array(string())),
            ("components", array(string())),
            ("proxySelectionMode", integer()),
            ("proxyRepositoryIds", array(int64())),
        ],
        &[],
    );

    let metadata_check = obj(
        &[
            ("channel", string()),
            ("version", string()),
            ("proxySelectionMode", integer()),
            ("proxyRepositoryIds", array(int64())),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/rustup/metadata-check",
            post(check_metadata),
            vec![op(
                HttpMethod::Post,
                "checkRustupMetadata",
                "rustup 同步",
                "预检代理元数据",
                "在创建任务前逐个代理拉取 manifest，返回每个代理的可用性、耗时与解析结果；\
                 只读上游，不写缓存、不改快照。",
                vec![],
                Some(json_body(metadata_check, false)),
                with_ok(ok(Some(reference("RustupMetadataCheckView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks",
            post(create_task).get(list_tasks),
            vec![
                op(
                    HttpMethod::Post,
                    "createRustupSyncTask",
                    "rustup 同步",
                    "创建同步任务",
                    "解析版本、创建快照并生成下载任务；`proxySelectionMode` 取 1 自动、2 指定。",
                    vec![],
                    Some(json_body(create.clone(), false)),
                    with_ok(ok(Some(reference("RustupSyncTaskView")))),
                ),
                op(
                    HttpMethod::Get,
                    "listRustupSyncTasks",
                    "rustup 同步",
                    "分页查询同步任务",
                    "`status` 为任务状态稳定 code；按创建时间倒序。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                        query_param("status", "任务状态稳定 code", integer()),
                    ],
                    None,
                    with_ok(ok_page_of(reference("RustupSyncTaskView"))),
                ),
            ],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}",
            get(get_task).delete(delete_task),
            vec![
                op(
                    HttpMethod::Get,
                    "getRustupSyncTask",
                    "rustup 同步",
                    "查询同步任务详情",
                    "返回任务状态、阶段、文件计数与暂停/停止标记。",
                    vec![path_id("task_id", "同步任务 ID")],
                    None,
                    with_ok(ok(Some(reference("RustupSyncTaskView")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteRustupSyncTask",
                    "rustup 同步",
                    "删除同步任务",
                    "`force=true` 时先停止任务再删除。",
                    vec![
                        path_id("task_id", "同步任务 ID"),
                        query_param("force", "强制删除，缺省 false", boolean()),
                    ],
                    None,
                    with_ok(ok(None)),
                ),
            ],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/files",
            get(list_files),
            vec![op(
                HttpMethod::Get,
                "listRustupSyncTaskFiles",
                "rustup 同步",
                "分页查询任务文件",
                "`status` 为文件状态稳定 code；返回下载进度与最近一次失败原因。",
                vec![
                    path_id("task_id", "同步任务 ID"),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                    query_param("status", "文件状态稳定 code", integer()),
                ],
                None,
                with_ok(ok_page_of(reference("RustupSyncTaskFileView"))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/live",
            get(live_task),
            vec![op(
                HttpMethod::Get,
                "getRustupSyncTaskLive",
                "rustup 同步",
                "查询任务实时视图",
                "一次返回任务本体、可选维度与当前可用操作，供前端轮询。",
                vec![
                    path_id("task_id", "同步任务 ID"),
                    query_param("filePage", "文件页码，默认 1", int64()),
                    query_param("fileSize", "文件每页数量，默认 20", int64()),
                    query_param("fileStatus", "文件状态过滤", integer()),
                ],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskLiveView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/pause",
            post(pause_task),
            vec![op(
                HttpMethod::Post,
                "pauseRustupSyncTask",
                "rustup 同步",
                "暂停同步任务",
                "请求置位后，下载执行器在当前文件结束时挂起。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/resume",
            post(resume_task),
            vec![op(
                HttpMethod::Post,
                "resumeRustupSyncTask",
                "rustup 同步",
                "恢复同步任务",
                "清除暂停标记并继续下载剩余文件。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/stop",
            post(stop_task),
            vec![op(
                HttpMethod::Post,
                "stopRustupSyncTask",
                "rustup 同步",
                "停止同步任务",
                "置位停止标记，任务转为已停止，可后续重试失败文件。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/cancel",
            post(cancel_task),
            vec![op(
                HttpMethod::Post,
                "cancelRustupSyncTask",
                "rustup 同步",
                "取消同步任务",
                "取消后任务不可恢复，需重新创建。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/retry-failed",
            post(retry_failed),
            vec![op(
                HttpMethod::Post,
                "retryRustupSyncTaskFailed",
                "rustup 同步",
                "重试失败文件",
                "把失败文件重置为待下载并重新入队。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            )],
        )
        .documented(
            "/api/rustup/sync-tasks/{task_id}/supplement",
            post(supplement_task),
            vec![op(
                HttpMethod::Post,
                "supplementRustupSyncTask",
                "rustup 同步",
                "补拉同步任务",
                "为已结束的同步任务追加平台或组件并新建补拉任务；固定沿用源任务解析版本，\
                 合并源任务范围，已缓存且校验通过的文件直接跳过。",
                vec![path_id("task_id", "源同步任务 ID")],
                Some(json_body(create, false)),
                with_ok(ok(Some(reference("RustupSyncTaskView")))),
            )],
        )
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
    .with_health(Arc::clone(state.proxy_health()));
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let view = service.check(&request).await?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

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
    };
    environment.require_online_rustup_allowed().await?;
    Ok(())
}
