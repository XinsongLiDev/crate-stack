//! 控制台概览与系统环境路由。

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use rsp_common::ApiResult;
use rsp_infra::MemorySnapshot;
use rsp_platform::{DashboardService, DashboardView, EnvironmentService, NetworkEnvironmentView};

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 组装系统域路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/dashboard", get(dashboard))
        .route("/api/system/memory", get(memory))
        .route("/api/system/network-environment", get(network_environment))
}

/// 控制台概览。
async fn dashboard(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<DashboardView>>, ApiError> {
    let service = DashboardService::new(state.require_database()?.clone());
    let view = service.snapshot().await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 当前进程内存快照，供长运行诊断与 RSS 回落观察。
async fn memory(State(state): State<Arc<AppState>>) -> Json<ApiResult<MemorySnapshot>> {
    let mut snapshot = rsp_infra::memory_snapshot();
    let cache = state.search_cache();
    snapshot.search_cache_entries = Some(cache.total_len());
    snapshot.search_cache_max_entries = Some(cache.maximum_size());
    Json(ApiResult::ok(snapshot, current_request_id().into_string()))
}

/// 当前网络环境与部署能力。
async fn network_environment(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<NetworkEnvironmentView>>, ApiError> {
    let service = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    };
    let view = service.current_environment().await;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
