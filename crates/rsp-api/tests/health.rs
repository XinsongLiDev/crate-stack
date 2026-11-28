//! 健康检查端点的集成测试。

use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;

fn server() -> TestServer {
    let state = AppState::new(Config::default());
    TestServer::new(rsp_api::build_router(Arc::clone(&state))).expect("测试服务器应可创建")
}

#[tokio::test]
async fn health_returns_unified_envelope() {
    let response = server().get("/api/health").await;
    response.assert_status_ok();

    let body: serde_json::Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["message"], "操作成功");
    assert_eq!(body["data"]["status"], "ok");
    assert_eq!(body["data"]["service"], "rsp-server");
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
async fn unknown_route_is_404() {
    let response = server().get("/api/unknown").await;
    response.assert_status_not_found();
}
