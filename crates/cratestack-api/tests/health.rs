//! 健康检查与错误响应端点的集成测试。

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_common::ErrorCode;
use cratestack_config::Config;

async fn panic_handler() -> axum::http::StatusCode {
    panic!("模拟 panic，验证统一 500 响应");
}

fn server() -> TestServer {
    let state = AppState::new(Config::default());
    TestServer::new(cratestack_api::build_router(Arc::clone(&state))).expect("测试服务器应可创建")
}

fn server_with_cors(origin: &str) -> TestServer {
    let mut config = Config::default();
    config.server.cors.allowed_origins = vec![origin.to_owned()];
    let state = AppState::new(config);
    TestServer::new(cratestack_api::build_router(Arc::clone(&state))).expect("测试服务器应可创建")
}

fn server_with_extra_routes() -> TestServer {
    let state = AppState::new(Config::default());
    let extra = Router::new()
        .route(
            "/api/boom",
            get(|| async { cratestack_api::ApiError::new(ErrorCode::ArtifactFileNotFound) }),
        )
        .route("/api/panic", get(panic_handler));
    let app = cratestack_api::with_common_layers(
        cratestack_api::build_routes(Arc::clone(&state)).merge(extra),
    );
    TestServer::new(app).expect("测试服务器应可创建")
}

#[tokio::test]
async fn health_returns_unified_envelope() {
    let response = server().get("/api/health").await;
    response.assert_status_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["message"], "操作成功");
    assert_eq!(body["data"]["status"], "ok");
    assert_eq!(body["data"]["service"], "cratestack-server");
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));
}

#[tokio::test]
async fn health_echoes_incoming_request_id() {
    let response = server()
        .get("/api/health")
        .add_header("x-request-id", "trace-123")
        .await;
    response.assert_status_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["requestId"], "trace-123");
    assert_eq!(response.header("x-request-id"), "trace-123");
}

#[tokio::test]
async fn unknown_route_returns_unified_404() {
    let response = server().get("/api/unknown").await;
    response.assert_status_not_found();

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "40403");
    assert!(body.get("data").is_none());
    assert!(
        response
            .header("x-request-id")
            .to_str()
            .is_ok_and(|v| !v.is_empty())
    );
}

#[tokio::test]
async fn wrong_method_returns_unified_405() {
    let response = server().post("/api/health").await;
    response.assert_status(axum::http::StatusCode::METHOD_NOT_ALLOWED);

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "40501");
}

#[tokio::test]
async fn app_error_maps_to_status_and_code() {
    let response = server_with_extra_routes().get("/api/boom").await;
    response.assert_status(axum::http::StatusCode::NOT_FOUND);

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "40402");
    assert_eq!(body["message"], "制品文件不存在");
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn panic_is_caught_and_returns_unified_500() {
    let response = server_with_extra_routes().get("/api/panic").await;
    response.assert_status_internal_server_error();

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "50001");
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn success_envelope_is_camel_case() {
    let response = server().get("/api/health").await;
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "OK");
    assert!(body.get("requestId").is_some());
    assert!(body.get("request_id").is_none());
}

#[tokio::test]
async fn cors_whitelist_allows_configured_origin() {
    let server = server_with_cors("https://repo.example.com");
    let response = server
        .get("/api/health")
        .add_header("origin", "https://repo.example.com")
        .await;
    response.assert_status_ok();
    assert_eq!(
        response.header("access-control-allow-origin"),
        "https://repo.example.com"
    );
}

#[tokio::test]
async fn cors_whitelist_rejects_unknown_origin() {
    let server = server_with_cors("https://repo.example.com");
    let response = server
        .get("/api/health")
        .add_header("origin", "https://evil.example.com")
        .await;
    response.assert_status_ok();
    assert!(
        response
            .maybe_header("access-control-allow-origin")
            .is_none()
    );
}

#[tokio::test]
async fn cors_preflight_returns_allowed_methods() {
    let server = server_with_cors("https://repo.example.com");
    let response = server
        .method(axum::http::Method::OPTIONS, "/api/health")
        .add_header("origin", "https://repo.example.com")
        .add_header("access-control-request-method", "GET")
        .await;
    response.assert_status_ok();
    assert_eq!(
        response.header("access-control-allow-origin"),
        "https://repo.example.com"
    );
    assert!(
        response
            .header("access-control-allow-methods")
            .to_str()
            .is_ok_and(|methods| methods.contains("GET"))
    );
}

#[tokio::test]
async fn cors_disabled_by_default() {
    let server = server();
    let response = server
        .get("/api/health")
        .add_header("origin", "https://repo.example.com")
        .await;
    response.assert_status_ok();
    assert!(
        response
            .maybe_header("access-control-allow-origin")
            .is_none()
    );
}

fn server_with_timeout(timeout_ms: u64) -> TestServer {
    let state = AppState::new(Config::default());
    let extra = Router::new().route(
        "/api/slow",
        get(|| async {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            "late"
        }),
    );
    let layer = cratestack_api::middleware::RequestTimeoutLayer::new(
        std::time::Duration::from_millis(timeout_ms),
    );
    let app = cratestack_api::with_layers(
        cratestack_api::build_routes(Arc::clone(&state)).merge(extra),
        Some(layer),
    );
    TestServer::new(app).expect("测试服务器应可创建")
}

#[tokio::test]
async fn timeout_returns_unified_408_with_request_id() {
    let response = server_with_timeout(50)
        .get("/api/slow")
        .add_header("x-request-id", "timeout-1")
        .await;
    response.assert_status(axum::http::StatusCode::REQUEST_TIMEOUT);

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "40801");
    assert_eq!(body["message"], "请求处理超时");
    assert_eq!(body["requestId"], "timeout-1");
    assert!(body.get("data").is_none());
    assert_eq!(response.header("x-request-id"), "timeout-1");
}

async fn slow_handler() -> &'static str {
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    "late"
}

fn server_with_skipped_prefix(timeout_ms: u64) -> TestServer {
    let state = AppState::new(Config::default());
    let extra = Router::new()
        .route("/api/slow2", get(slow_handler))
        .route("/api/chunk-uploads/slow2", get(slow_handler));
    let layer = cratestack_api::middleware::RequestTimeoutLayer::new(
        std::time::Duration::from_millis(timeout_ms),
    )
    .without_paths(["/api/chunk-uploads"]);
    let app = cratestack_api::with_layers(
        cratestack_api::build_routes(Arc::clone(&state)).merge(extra),
        Some(layer),
    );
    TestServer::new(app).expect("测试服务器应可创建")
}

/// 冷缓存下公开代理路径（rustup dist/update、cargo 协议）必须跳过全局超时，
/// 否则首次回源大文件超过 30 秒会被 408 截断；他们由代理自身超时兜底。
#[test]
fn global_timeout_excludes_public_proxy_prefixes() {
    use cratestack_api::GLOBAL_TIMEOUT_EXCLUDED_PREFIXES;
    for prefix in [
        "/api/rustup/dist",
        "/api/rustup/update",
        "/api/rustup/metadata-check",
        "/api/cargo/",
        "/api/chunk-uploads",
        "/api/local-scans",
    ] {
        assert!(
            GLOBAL_TIMEOUT_EXCLUDED_PREFIXES.contains(&prefix),
            "全局超时排除表缺少 {prefix}"
        );
    }
}

/// 分片上传前缀必须跳过全局超时，改由该前缀自己的超时层计时。
#[tokio::test]
async fn timeout_layer_skips_excluded_prefix() {
    let server = server_with_skipped_prefix(50);
    server
        .get("/api/slow2")
        .await
        .assert_status(axum::http::StatusCode::REQUEST_TIMEOUT);
    let response = server.get("/api/chunk-uploads/slow2").await;
    response.assert_status_ok();
    assert_eq!(response.text(), "late");
}

/// 就绪检查测试的独立数据库序号。
static READINESS_DB_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn readiness_database() -> Option<(sea_orm::DatabaseConnection, u64)> {
    let seq = READINESS_DB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match cratestack_infra::testing::connect_test_database("cratestack_health_ready_it", seq, 2)
        .await
    {
        Ok(database) => Some((database, seq)),
        Err(error) => {
            let _ = cratestack_infra::testing::skip::<()>(format!(
                "跳过就绪检查测试：无法连接测试数据库（{error}）"
            ));
            None
        }
    }
}

fn readiness_server(state: Arc<AppState>) -> TestServer {
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器应可创建")
}

#[tokio::test]
async fn readiness_reports_ready_with_database_and_writable_storage() {
    let Some((database, seq)) = readiness_database().await else {
        return;
    };
    let root = std::env::temp_dir().join(format!(
        "cratestack-health-ready-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("创建存储根目录失败");
    let mut config = Config::default();
    config.storage.root = root.clone();
    let state = AppState::with_database(config, database);
    let response = readiness_server(state).get("/api/health/ready").await;
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["status"], "ready");
    assert_eq!(body["data"]["checks"]["database"], "ok");
    assert_eq!(body["data"]["checks"]["storage"], "ok");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn readiness_returns_503_without_database() {
    let response = server().get("/api/health/ready").await;
    response.assert_status(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "50302");
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn readiness_returns_503_when_storage_root_is_unavailable() {
    let Some((database, seq)) = readiness_database().await else {
        return;
    };
    let missing = std::env::temp_dir().join(format!(
        "cratestack-health-missing-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&missing);
    let mut config = Config::default();
    config.storage.root = missing;
    let state = AppState::with_database(config, database);
    let response = readiness_server(state).get("/api/health/ready").await;
    response.assert_status(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "50302");
    assert!(body.get("data").is_none());
}
