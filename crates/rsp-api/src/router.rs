//! 路由装配。

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use rsp_common::{ApiResult, RequestId};

use crate::middleware::RequestIdLayer;
use crate::state::AppState;

/// 构建全部路由。
///
/// 中间件顺序：请求链路 ID 必须最先执行，保证后续任何失败响应都带 `requestId`。
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .layer(RequestIdLayer)
        .with_state(state)
}

/// 健康检查响应体。
#[derive(Debug, Clone, serde::Serialize)]
pub struct HealthBody {
    /// 固定为 `ok`。
    pub status: &'static str,
    /// 服务名。
    pub service: &'static str,
    /// 当前版本。
    pub version: &'static str,
    /// 启动时间，RFC 3339 UTC。
    pub started_at: chrono::DateTime<chrono::Utc>,
}

async fn health(
    State(state): State<Arc<AppState>>,
    request_id: Option<axum::Extension<RequestId>>,
) -> axum::Json<ApiResult<HealthBody>> {
    let body = HealthBody {
        status: "ok",
        service: "rsp-server",
        version: env!("CARGO_PKG_VERSION"),
        started_at: state.started_at(),
    };
    let id = request_id
        .map(|axum::Extension(id)| id)
        .unwrap_or_else(RequestId::generate);
    axum::Json(ApiResult::ok(body, id.into_string()))
}
