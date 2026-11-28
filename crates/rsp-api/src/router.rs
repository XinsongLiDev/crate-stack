//! 路由装配。
//!
//! 领域路由先在各自的 crate 内组装成 Router，最终由 build_router 合并并统一套上
//! 通用中间件。中间件顺序：请求链路 ID 最先执行，保证任何失败响应都带 requestId。

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use rsp_common::ApiResult;
use tower_http::catch_panic::CatchPanicLayer;

use crate::error;
use crate::middleware::{RequestIdLayer, current_request_id};
use crate::routes;
use crate::state::AppState;

/// 构建全部路由（已套通用中间件）。
pub fn build_router(state: Arc<AppState>) -> Router {
    with_common_layers(build_routes(state))
}

/// 只构建路由，不套中间件；供测试合并自定义路由后统一套层。
pub fn build_routes(state: Arc<AppState>) -> Router {
    let state_for_health = Arc::clone(&state);
    Router::new()
        .route("/api/health", get(health))
        .merge(routes::repository::routes())
        .merge(routes::proxy::routes())
        .merge(routes::system::routes())
        .fallback(error::not_found)
        .method_not_allowed_fallback(error::method_not_allowed)
        .with_state(state_for_health)
}

/// 给任意路由套上通用中间件。
///
/// 领域路由合并后必须再调用一次，确保中间件覆盖全部路径。
pub fn with_common_layers(router: Router) -> Router {
    router
        .layer(CatchPanicLayer::custom(|_| {
            error::internal_error_response()
        }))
        .layer(RequestIdLayer)
}

/// 健康检查响应体。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthBody {
    /// 固定为 ok。
    pub status: &'static str,
    /// 服务名。
    pub service: &'static str,
    /// 当前版本。
    pub version: &'static str,
    /// 启动时间，RFC 3339 UTC。
    pub started_at: chrono::DateTime<chrono::Utc>,
}

async fn health(State(state): State<Arc<AppState>>) -> axum::Json<ApiResult<HealthBody>> {
    let body = HealthBody {
        status: "ok",
        service: "rsp-server",
        version: env!("CARGO_PKG_VERSION"),
        started_at: state.started_at(),
    };
    axum::Json(ApiResult::ok(body, current_request_id().into_string()))
}
