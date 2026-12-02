//! 路由装配。
//!
//! 领域路由先在各自的 crate 内组装成 Router，最终由 build_router 合并并统一套上
//! 通用中间件。中间件顺序：请求链路 ID 最先执行，保证任何失败响应都带 requestId；
//! 管理端认证在其后，失败时同样携带 requestId。

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::routing::get;
use rsp_cargo::{MAX_CRATE_BYTES, MAX_METADATA_BYTES};
use rsp_common::ApiResult;
use rsp_platform::AdminAuth;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::auth::AdminAuthLayer;
use crate::error;
use crate::middleware::{RequestIdLayer, RequestTimeoutLayer, current_request_id};
use crate::routes;
use crate::state::AppState;

/// 构建全部路由（已套通用中间件）。
pub fn build_router(state: Arc<AppState>) -> Router {
    let auth = AdminAuth::new(state.config().admin.auth.clone());
    let timeout_ms = state.config().server.request_timeout_ms;
    // 认证层必须位于请求链路 ID 层之内，否则 401 响应体拿不到本次请求的 requestId。
    let cors = cors_layer(&state.config().server.cors.allowed_origins);
    with_configured_layers(
        with_admin_auth(build_routes(state), auth),
        timeout_layer(timeout_ms),
        cors,
    )
}

/// 只构建路由，不套中间件；供测试合并自定义路由后统一套层。
pub fn build_routes(state: Arc<AppState>) -> Router {
    let state_for_health = Arc::clone(&state);
    // Cargo 原生协议路由单独套 Cargo token 认证，避免与管理端共享 token 混用。
    // 发布端点按 Cargo 协议约束单独放开请求体上限：元数据 1 MiB + crate 256 MiB。
    let cargo_routes = routes::cargo::routes()
        .layer(DefaultBodyLimit::max(
            usize::try_from(MAX_METADATA_BYTES + MAX_CRATE_BYTES + 8).unwrap_or(usize::MAX),
        ))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            crate::cargo_auth::cargo_auth,
        ));
    // Cargo 仓库离线包导入与打包需要大请求体，按配置覆盖 axum 默认的 2 MiB 上限。
    let cargo_repository_routes = routes::cargo_repository::routes().layer(
        routes::cargo_repository::body_limit_layer(state.config().server.request_body_limit_bytes),
    );
    // 分片上传单请求最大 512 MiB，同样需要覆盖 axum 默认的 2 MiB 上限。
    // rustup 离线包导入需要大请求体（单卷 tar 可达数 GiB），同样覆盖默认上限。
    let rustup_repository_routes = routes::rustup_repository::routes().layer(
        routes::rustup_repository::rustup_bundle_body_limit_layer(
            state.config().server.request_body_limit_bytes,
        ),
    );
    let chunk_upload_routes =
        routes::chunk_upload::routes().layer(routes::chunk_upload::chunk_body_limit_layer(
            state.config().server.request_body_limit_bytes,
        ));
    Router::new()
        .route("/api/health", get(health))
        .merge(routes::admin::routes())
        .merge(routes::artifact::routes())
        .merge(routes::cargo_user::routes())
        .merge(cargo_routes)
        .merge(cargo_repository_routes)
        .merge(chunk_upload_routes)
        .merge(routes::job::routes())
        .merge(routes::local_scan::routes())
        .merge(routes::repository::routes())
        .merge(routes::proxy::routes())
        .merge(routes::rustup::routes())
        .merge(routes::rustup_channel::routes())
        .merge(routes::rustup_snapshot::routes())
        .merge(routes::rustup_sync_task::routes())
        .merge(routes::rustup_release::routes())
        .merge(rustup_repository_routes)
        .merge(routes::rustup_export_task::routes())
        .merge(routes::system::routes())
        .merge(crate::openapi::routes())
        .fallback(error::not_found)
        .method_not_allowed_fallback(error::method_not_allowed)
        .with_state(state_for_health)
}

/// 给任意路由套上通用中间件。
///
/// 领域路由合并后必须再调用一次，确保中间件覆盖全部路径。
/// 不含单请求超时层；需要超时的场景使用 with_layers。
pub fn with_common_layers(router: Router) -> Router {
    with_layers(router, None)
}

/// 给任意路由套上通用中间件，并按需附加单请求超时层。
///
/// 层序（从外到内）：请求链路 ID → 访问日志 → panic 兜底 → 单请求超时。
/// 请求链路 ID 必须在最外层，保证超时、panic 与业务错误响应都带同一个 requestId。
pub fn with_layers(router: Router, timeout: Option<RequestTimeoutLayer>) -> Router {
    with_configured_layers(router, timeout, None)
}

/// 给任意路由套上通用中间件，并按需附加单请求超时与 CORS 层。
///
/// 层序（从外到内）：请求链路 ID → 访问日志 → CORS → panic 兜底 → 单请求超时。
pub fn with_configured_layers(
    router: Router,
    timeout: Option<RequestTimeoutLayer>,
    cors: Option<CorsLayer>,
) -> Router {
    let router = match timeout {
        Some(layer) => router.layer(layer),
        None => router,
    };
    let router = router.layer(CatchPanicLayer::custom(|_| {
        error::internal_error_response()
    }));
    let router = match cors {
        Some(layer) => router.layer(layer),
        None => router,
    };
    router
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(RequestIdLayer)
}

/// 按配置构造 CORS 层；白名单为空时不启用。
///
/// 配置校验已保证每个来源以 `http://` 或 `https://` 开头；这里再用 HeaderValue 解析
/// 做一次防御，非法值只记录告警并忽略，避免 Router 构建阶段 panic。
fn cors_layer(origins: &[String]) -> Option<CorsLayer> {
    if origins.is_empty() {
        return None;
    }
    let mut allowed = Vec::with_capacity(origins.len());
    for origin in origins {
        match http::HeaderValue::from_str(origin.trim()) {
            Ok(value) => allowed.push(value),
            Err(error) => tracing::warn!(%error, origin, "忽略非法的 CORS 来源"),
        }
    }
    if allowed.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(allowed))
            .allow_methods(AllowMethods::list([
                http::Method::GET,
                http::Method::HEAD,
                http::Method::POST,
                http::Method::PUT,
                http::Method::PATCH,
                http::Method::DELETE,
                http::Method::OPTIONS,
            ]))
            .allow_headers(AllowHeaders::list([
                http::header::AUTHORIZATION,
                http::header::CONTENT_TYPE,
                http::header::ACCEPT,
                http::header::HeaderName::from_static("x-request-id"),
            ]))
            .expose_headers([http::header::HeaderName::from_static("x-request-id")]),
    )
}

/// 按配置构造单请求超时层；0 表示不限制。
fn timeout_layer(timeout_ms: u64) -> Option<RequestTimeoutLayer> {
    (timeout_ms > 0).then(|| RequestTimeoutLayer::new(Duration::from_millis(timeout_ms)))
}

/// 给路由套上管理端认证中间件。
///
/// 必须在 `with_common_layers` 之前调用，保证 401 响应体与响应头使用同一个 requestId。
pub fn with_admin_auth(router: Router, auth: AdminAuth) -> Router {
    router.layer(AdminAuthLayer::new(auth))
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
