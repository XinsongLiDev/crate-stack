//! rustup 同步任务端点。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_common::{ApiResult, PageResult};
use rsp_config::Config;
use rsp_infra::storage::LocalStorage;
use rsp_platform::environment::EnvironmentService;
use rsp_rustup::{
    CreateRustupSyncTaskRequest, RustupSyncTaskControlView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskService, RustupSyncTaskView,
};
use sea_orm::DatabaseConnection;
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 注册 rustup 同步任务路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/rustup/sync-tasks", post(create_task).get(list_tasks))
        .route(
            "/api/rustup/sync-tasks/{task_id}",
            get(get_task).delete(delete_task),
        )
        .route("/api/rustup/sync-tasks/{task_id}/files", get(list_files))
        .route("/api/rustup/sync-tasks/{task_id}/live", get(live_task))
        .route("/api/rustup/sync-tasks/{task_id}/pause", post(pause_task))
        .route("/api/rustup/sync-tasks/{task_id}/resume", post(resume_task))
        .route("/api/rustup/sync-tasks/{task_id}/stop", post(stop_task))
        .route("/api/rustup/sync-tasks/{task_id}/cancel", post(cancel_task))
        .route(
            "/api/rustup/sync-tasks/{task_id}/retry-failed",
            post(retry_failed),
        )
}

/// 任务列表查询参数。
#[derive(Debug, Deserialize)]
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
pub struct TaskDeleteQuery {
    /// 是否强制删除。
    pub force: Option<bool>,
}

/// 构造 rustup 同步任务服务，注入进程内任务队列。
pub(crate) fn service(state: &AppState) -> Result<RustupSyncTaskService, ApiError> {
    let database: &DatabaseConnection = state.require_database()?;
    let storage: &LocalStorage = state.storage();
    let config: &Config = state.config();
    Ok(
        RustupSyncTaskService::new(database.clone(), config.clone(), storage.clone())
            .with_queue(state.job_queue().cloned()),
    )
}

async fn create_task(
    State(state): State<Arc<AppState>>,
    body: Option<Json<CreateRustupSyncTaskRequest>>,
) -> Result<Json<ApiResult<RustupSyncTaskView>>, ApiError> {
    ensure_online(&state).await?;
    let service = service(&state)?;
    let request = body.map(|Json(request)| request);
    let task = service.create_task(request).await?;
    Ok(Json(ApiResult::ok(
        task,
        current_request_id().into_string(),
    )))
}

async fn list_tasks(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TaskListQuery>,
) -> Result<Json<ApiResult<PageResult<RustupSyncTaskView>>>, ApiError> {
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
    let service = service(&state)?;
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
