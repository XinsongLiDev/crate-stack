//! 路由装配。
//!
//! 领域路由先在各自的 crate 内组装成 Router，最终由 build_router 合并并统一套上
//! 通用中间件。中间件顺序：请求链路 ID 最先执行，保证任何失败响应都带 requestId；
//! 管理端认证在其后，失败时同样携带 requestId。

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use cratestack_cargo::{MAX_CRATE_BYTES, MAX_METADATA_BYTES};
use cratestack_platform::AdminAuth;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tracing::Instrument as _;

use crate::auth::AdminAuthLayer;
use crate::error;
use crate::metrics::MetricsLayer;
use crate::middleware::{RequestIdLayer, RequestTimeoutLayer};
use crate::openapi::documented::paths_from;
use crate::routes;
use crate::state::AppState;

/// 分片上传路径前缀；该前缀由分片上传专用超时单独计时。
const CHUNK_UPLOAD_PREFIX: &str = "/api/chunk-uploads";
/// rustup 仓库包路径前缀；单卷可达数 GiB，弱网下一个请求远超全局 30 秒，改由上传超时层计时。
const RUSTUP_UPLOAD_PREFIX: &str = "/api/rustup-repositories";
/// Cargo 仓库包路径前缀；离线包与多卷包体积可达数百 GiB，单请求耗时远超全局超时。
const CARGO_REPOSITORY_PREFIX: &str = "/api/cargo-repositories";
/// 通用仓库包路径前缀；与专用仓库包前缀一样可传 GiB 级离线包。
const REPOSITORY_PREFIX: &str = "/api/repositories";
/// 本地扫描路径前缀；全局超时跳过，由 `local_scan.sync_request_timeout_ms` 单独计时。
const LOCAL_SCAN_PREFIX: &str = "/api/local-scans";
/// rustup 代理路径前缀；冷缓存首次回源大文件（rustc 约 84 MiB）可能远超全局 30 秒。
/// 该前缀由代理自身的 read_timeout / download_total_timeout_ms 兜底，不叠加请求超时层。
const RUSTUP_PROXY_PREFIX: &str = "/api/rustup/dist";
/// rustup update 通道前缀；rustup-init 约 21 MiB，与 dist 通道同理跳过全局超时。
const RUSTUP_UPDATE_PROXY_PREFIX: &str = "/api/rustup/update";
/// rustup 元数据预检路径；会并发探测全部候选代理，单次探测由端点超时兜底。
const RUSTUP_METADATA_CHECK_PATH: &str = "/api/rustup/metadata-check";
/// Cargo 协议路径前缀；sparse index 与 crate 下载在冷缓存回源时可能超过全局 30 秒。
const CARGO_PROTOCOL_PREFIX: &str = "/api/cargo/";

/// 全局单请求超时跳过的路径前缀。
///
/// `/api/chunk-uploads`、`/api/rustup-repositories`、`/api/cargo-repositories`、
/// `/api/repositories` 与 `/api/cargo/` 由 `chunk_upload.request_timeout_ms` 单独计时，
/// `/api/local-scans` 由 `local_scan.sync_request_timeout_ms` 单独计时，公开代理前缀与
/// 元数据预检交由代理端点自身的超时兜底。
pub const GLOBAL_TIMEOUT_EXCLUDED_PREFIXES: [&str; 9] = [
    CHUNK_UPLOAD_PREFIX,
    RUSTUP_UPLOAD_PREFIX,
    CARGO_REPOSITORY_PREFIX,
    REPOSITORY_PREFIX,
    LOCAL_SCAN_PREFIX,
    RUSTUP_PROXY_PREFIX,
    RUSTUP_UPDATE_PROXY_PREFIX,
    RUSTUP_METADATA_CHECK_PATH,
    CARGO_PROTOCOL_PREFIX,
];

/// 成功只读请求也不记录的耗时阈值（毫秒）。
///
/// 静态资源、会话检查与轮询 GET 即使成功也频繁发生；只有超过该阈值的慢请求
/// 才值得写入访问日志，供定位慢接口使用。
const ACCESS_LOG_SLOW_THRESHOLD_MS: u64 = 3_000;

/// 保证该状态的后台任务处理器已注册。
///
/// 处理器按状态挂接：每个队列实例都要注册一次，重复注册只是覆盖同键的映射值。
/// 队列缺少处理器时提交入口会直接把任务标记失败，而不是退回不受并发约束的执行路径，
/// 因此路由构建与 `cratestack-server` 启动都必须保证这一步发生。
fn ensure_job_handlers(state: &Arc<AppState>) {
    crate::job_handlers::register_handlers(state);
}

/// 构建全部路由（已套通用中间件）。
///
/// 后台任务处理器在这里注册，使 `cratestack-server` 启动与集成测试走同一入口。
pub fn build_router(state: Arc<AppState>) -> Router {
    ensure_job_handlers(&state);
    let auth = crate::routes::admin::admin_auth(&state);
    let timeout_ms = state.config().server.request_timeout_ms;
    // 认证层必须位于请求链路 ID 层之内，否则 401 响应体拿不到本次请求的 requestId。
    let cors = cors_layer(&state.config().server.cors.allowed_origins);
    let metrics = MetricsLayer::new(Arc::clone(state.metrics()));
    // 指标层必须位于最外层：它能统计到超时、panic 兜底与认证拒绝产生的响应，
    // 否则错误率会漏掉这几类最常见的失败。
    with_configured_layers(
        with_admin_auth(build_routes(state), auth),
        timeout_layer(timeout_ms)
            .map(|layer| layer.without_paths(GLOBAL_TIMEOUT_EXCLUDED_PREFIXES)),
        cors,
    )
    .layer(metrics)
}

/// 只构建路由，不套中间件；供测试合并自定义路由后统一套层。
///
/// 处理器注册与 `build_router` 一致：并行组装路由时也必须保证后台任务入口可用。
pub fn build_routes(state: Arc<AppState>) -> Router {
    ensure_job_handlers(&state);
    // 全局超时被跳过的长请求前缀（仓库包/分片/本地扫描）在此统一叠加专用超时。
    let upload_timeout = upload_timeout_layer(&state);
    // Cargo 原生协议路由单独套 Cargo token 认证，与管理端会话 Cookie 完全分离。
    // 发布端点按 Cargo 协议约束单独放开请求体上限：元数据 1 MiB + crate 256 MiB。
    let mut cargo = routes::cargo::routes()
        .layer(DefaultBodyLimit::max(
            usize::try_from(MAX_METADATA_BYTES + MAX_CRATE_BYTES + 8).unwrap_or(usize::MAX),
        ))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            crate::cargo_auth::cargo_auth,
        ));
    // `/api/cargo/**` 被全局超时跳过，冷缓存回源大文件仍需请求预算约束，沿用分片上传的
    // `chunk_upload.request_timeout_ms`（默认 300 秒，0 表示不限制）。
    if let Some(timeout) = upload_timeout.clone() {
        cargo = cargo.layer(timeout);
    }
    // Cargo 仓库离线包导入与打包需要大请求体，按配置覆盖 axum 默认的 2 MiB 上限。
    // 与 rustup 上传同理必须叠加专用超时，否则全局跳过该前缀后长请求无任何超时。
    let mut cargo_repository = routes::cargo_repository::routes().layer(
        routes::cargo_repository::body_limit_layer(state.config().server.request_body_limit_bytes),
    );
    if let Some(timeout) = upload_timeout.clone() {
        cargo_repository = cargo_repository.layer(timeout);
    }
    // 分片上传单请求最大 512 MiB；rustup 离线包导入单卷可达数 GiB，同样需要放开默认上限。
    let mut rustup_repository = routes::rustup_repository::routes().layer(
        routes::rustup_repository::rustup_bundle_body_limit_layer(
            state.config().server.request_body_limit_bytes,
        ),
    );
    // 整卷上传与卷内分片沿用分片上传的超时口径：全局 30 秒对弱网下的 GiB 级请求不够。
    // 与 chunk_upload 同理，必须在合并进总路由之前单独叠加。
    if let Some(timeout) = upload_timeout.clone() {
        rustup_repository = rustup_repository.layer(timeout);
    }
    // 通用仓库接口接受整包上传/导出，与 cargo/rustup 专用前缀同口径放开请求体上限与超时。
    let mut generic_repository = routes::repository::routes().layer(
        routes::cargo_repository::body_limit_layer(state.config().server.request_body_limit_bytes),
    );
    if let Some(timeout) = upload_timeout.clone() {
        generic_repository = generic_repository.layer(timeout);
    }
    let mut chunk_upload =
        routes::chunk_upload::routes().layer(routes::chunk_upload::chunk_body_limit_layer(
            state.config().server.request_body_limit_bytes,
        ));
    // 分片上传按单个分片的最坏传输时间单独计时；全局 30 秒对弱网下的 64 MiB 分片不够。
    // 必须在这里叠加：合并进总路由后无法只对某个前缀加层。
    if let Some(timeout) = upload_timeout {
        chunk_upload = chunk_upload.layer(timeout);
    }
    // 本地扫描前缀被全局超时跳过，这里叠加独立的 `local_scan.sync_request_timeout_ms`
    // （默认 30 分钟，0 表示不限制），避免同步扫描请求无限挂起；更长的扫描应使用异步任务端点
    // POST /api/local-scans/tasks，由任务队列与取消接口管理生命周期。
    let mut local_scans = routes::local_scan::routes();
    if let Some(timeout) = local_scan_timeout_layer(&state) {
        local_scans = local_scans.layer(timeout);
    }
    // 各模块自己声明路由与文档条目，这里只做合并，保证文档与路由同源。
    let modules = [
        routes::admin::routes(),
        routes::admin_role::routes(),
        routes::admin_user::routes(),
        routes::artifact::routes(),
        cargo,
        cargo_repository,
        routes::cargo_user::routes(),
        chunk_upload,
        routes::job::routes(),
        local_scans,
        routes::proxy::routes(),
        generic_repository,
        routes::rustup::routes(),
        routes::rustup_cache::routes(),
        routes::rustup_catalog::routes(),
        routes::rustup_channel::routes(),
        routes::rustup_export_task::routes(),
        routes::rustup_release::routes(),
        rustup_repository,
        routes::rustup_snapshot::routes(),
        routes::rustup_sync_task::routes(),
        routes::system::routes(),
        routes::webhook::routes(),
    ];
    let mut router = Router::new();
    let mut entries = Vec::new();
    for module in modules {
        let (part, part_entries) = module.into_parts();
        router = router.merge(part);
        entries.extend(part_entries);
    }
    router = router.merge(crate::openapi::routes(crate::openapi::document(
        paths_from(entries),
    )));
    // 内嵌的 Web 管理端挂在站点根下，必须在 fallback 之前合并：它的 /{*path}
    // 同时承担单页应用回退，但会跳过 /api 与 /swagger-ui 前缀。
    if state.config().server.embed_web && crate::web_assets::embedded() {
        router = router.merge(crate::web_assets::routes());
    }
    router
        .fallback(error::not_found)
        .method_not_allowed_fallback(error::method_not_allowed)
        .with_state(state)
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
    let router = router.layer(axum::middleware::from_fn(
        crate::middleware::normalize_extractor_rejections,
    ));
    let router = router.layer(CatchPanicLayer::custom(|_| {
        error::internal_error_response()
    }));
    let router = match cors {
        Some(layer) => router.layer(layer),
        None => router,
    };
    router
        .layer(axum::middleware::from_fn(access_log))
        .layer(RequestIdLayer)
}

/// 判断一条已完成的请求是否需要写访问日志。
///
/// - 4xx/5xx 失败请求始终记录，便于排查异常；
/// - 成功写请求（非 `GET`/`HEAD`/`OPTIONS`）记录，保留操作轨迹；
/// - 成功只读请求默认静默，只记录耗时达到阈值的慢请求。
fn should_log_access(method: &Method, status: StatusCode, latency_ms: u64) -> bool {
    if status.is_client_error() || status.is_server_error() {
        return true;
    }
    !matches!(method, &Method::GET | &Method::HEAD | &Method::OPTIONS)
        || latency_ms >= ACCESS_LOG_SLOW_THRESHOLD_MS
}

/// 访问日志中间件：复用请求链路 ID 并按下发规则仅记录有价值的请求。
///
/// 必须位于 `RequestIdLayer` 之内，扩展尚未写入时退化为空值 `-`。
async fn access_log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let version = request.version();
    let request_id = request
        .extensions()
        .get::<cratestack_common::RequestId>()
        .map(cratestack_common::RequestId::as_str)
        .unwrap_or("-")
        .to_owned();
    let span = tracing::info_span!(
        "http",
        method = %method,
        uri = %uri,
        version = ?version,
        request_id = %request_id
    );
    let started = Instant::now();
    let response = next.run(request).instrument(span.clone()).await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let status = response.status();
    if should_log_access(&method, status, latency_ms) {
        let _entered = span.enter();
        if status.is_client_error() || status.is_server_error() {
            tracing::warn!(
                status = status.as_u16(),
                latency_ms,
                request_id = %request_id,
                "请求处理完成"
            );
        } else {
            tracing::info!(
                status = status.as_u16(),
                latency_ms,
                request_id = %request_id,
                "请求处理完成"
            );
        }
    }
    response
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

/// 按配置构造分片上传专用超时层；0 表示不限制，交由全局层跳过该前缀。
fn upload_timeout_layer(state: &AppState) -> Option<RequestTimeoutLayer> {
    let timeout_ms = state.config().chunk_upload.request_timeout_ms;
    (timeout_ms > 0).then(|| RequestTimeoutLayer::new(Duration::from_millis(timeout_ms)))
}

/// 按配置构造本地扫描同步端点超时层；0 表示不限制。
fn local_scan_timeout_layer(state: &AppState) -> Option<RequestTimeoutLayer> {
    timeout_layer(state.config().local_scan.sync_request_timeout_ms)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct RequiredPayload {
        #[allow(dead_code)]
        name: String,
    }

    async fn required_payload_handler(
        axum::Json(_payload): axum::Json<RequiredPayload>,
    ) -> &'static str {
        "ok"
    }

    async fn slow_scan_handler() -> &'static str {
        tokio::time::sleep(Duration::from_millis(300)).await;
        "late"
    }

    #[tokio::test(start_paused = true)]
    async fn local_scan_timeout_layer_bounds_slow_requests() {
        let mut config = cratestack_config::Config::default();
        config.local_scan.sync_request_timeout_ms = 50;
        let state = AppState::new(config);
        let layer = local_scan_timeout_layer(&state).expect("正数超时应构造超时层");
        let app = crate::openapi::documented::DocumentedRoutes::new()
            .undocumented(
                "/api/local-scans/slow",
                axum::routing::get(slow_scan_handler),
            )
            .layer(layer)
            .into_router()
            .with_state(state);
        let server =
            axum_test::TestServer::new(with_common_layers(app)).expect("测试服务器应可创建");
        let response = server.get("/api/local-scans/slow").await;
        response.assert_status(axum::http::StatusCode::REQUEST_TIMEOUT);
        let body: serde_json::Value = response.json();
        assert_eq!(body["code"], "40801");
    }

    #[test]
    fn local_scan_timeout_zero_disables_layer() {
        let mut config = cratestack_config::Config::default();
        config.local_scan.sync_request_timeout_ms = 0;
        let state = AppState::new(config);
        assert!(local_scan_timeout_layer(&state).is_none());
    }

    #[test]
    fn access_log_skips_successful_reads_and_keeps_failures_writes_and_slow_reads() {
        assert!(!should_log_access(&Method::GET, StatusCode::OK, 10));
        assert!(!should_log_access(
            &Method::GET,
            StatusCode::NOT_MODIFIED,
            10
        ));
        assert!(!should_log_access(&Method::GET, StatusCode::OK, 2_999));
        assert!(!should_log_access(&Method::HEAD, StatusCode::OK, 10));
        assert!(!should_log_access(
            &Method::OPTIONS,
            StatusCode::NO_CONTENT,
            10
        ));

        assert!(should_log_access(&Method::GET, StatusCode::OK, 3_000));
        assert!(should_log_access(&Method::POST, StatusCode::OK, 10));
        assert!(should_log_access(
            &Method::DELETE,
            StatusCode::NO_CONTENT,
            10
        ));
        assert!(should_log_access(&Method::GET, StatusCode::NOT_FOUND, 1));
        assert!(should_log_access(
            &Method::GET,
            StatusCode::INTERNAL_SERVER_ERROR,
            1
        ));
    }

    #[tokio::test]
    async fn extractor_rejections_use_unified_error_body() {
        let app = Router::new().route(
            "/api/test/payload",
            axum::routing::post(required_payload_handler),
        );
        let server =
            axum_test::TestServer::new(with_common_layers(app)).expect("测试服务器应可创建");
        let response = server
            .post("/api/test/payload")
            .json(&serde_json::json!({}))
            .await;
        response.assert_status(axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        let body: serde_json::Value = response.json();
        assert_eq!(body["code"], "40008");
        assert!(
            body["requestId"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        );
    }

    #[tokio::test]
    async fn cargo_extractor_rejections_use_native_error_body() {
        let app = Router::new().route(
            "/api/cargo/demo/api/v1/crates/new",
            axum::routing::post(required_payload_handler),
        );
        let server =
            axum_test::TestServer::new(with_common_layers(app)).expect("测试服务器应可创建");
        let response = server
            .post("/api/cargo/demo/api/v1/crates/new")
            .json(&serde_json::json!({}))
            .await;
        response.assert_status(axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        let body: serde_json::Value = response.json();
        assert!(body["errors"][0]["detail"].is_string());
        assert!(body.get("code").is_none());
    }
}
