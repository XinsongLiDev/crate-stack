//! 运行指标接口集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

mod common;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use serde_json::Value;

use sea_orm::DatabaseConnection;

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    common::prepare_database(common::EnvOptions::new(
        "跳过指标域集成测试",
        "cratestack_metrics_it",
    ))
    .await
}

/// 构造指向测试库的配置。
fn test_config() -> Config {
    let mut config = Config::default();
    config.database.url = cratestack_infra::testing::database_url();
    // 指标接口本身不需要库，但保持与生产一致的构造路径。
    config
}

/// 用指定配置与数据库构造测试服务器。
fn server(config: Config, database: DatabaseConnection) -> TestServer {
    let state = AppState::with_database(config, database);
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败")
}

/// 用配置里的 root 账号登录并返回会话 Cookie 的原始值（name=value）。
async fn login_cookie(server: &TestServer) -> String {
    let response = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "root", "password": "root-pass" }))
        .await;
    response.assert_status_ok();
    response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn metrics_reports_requests_and_host_fields() {
    let Some(database) = prepare().await else {
        return;
    };
    let server = server(test_config(), database);

    let response = server.get("/api/system/metrics").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];

    // 主机字段：即使采集失败也必须给出完整结构，不能缺键。
    assert!(data["platform"].is_string());
    assert!(data["startedAt"].is_string());
    assert!(data["uptimeSeconds"].is_i64());
    for key in ["host", "cpu", "memory", "disks", "requests", "available"] {
        assert!(!data[key].is_null(), "缺少字段 {key}");
    }
    assert!(data["host"]["logicalCoreCount"].is_i64());
    assert!(data["cpu"]["perCoreUsagePercent"].is_array());
    assert!(data["memory"]["totalBytes"].is_i64());
    assert!(data["disks"].is_array());

    // 请求字段：快照在响应发出之前生成，因此**本次调用自身不计入**窗口与累计值，
    // 只会体现在 inFlight；这里先做一次热身调用，再读一次验证计数生效。
    assert_eq!(data["requests"]["windowSeconds"], 60);
    assert_eq!(data["requests"]["inFlight"], 1, "当前请求应计入并发数");

    let second: Value = server.get("/api/system/metrics").await.json();
    let requests = &second["data"]["requests"];
    assert!(
        requests["windowRequests"].as_u64().unwrap_or(0) >= 1,
        "窗口内请求数未增长：{requests}"
    );
    assert!(requests["totalRequests"].as_u64().unwrap_or(0) >= 1);
    assert!(requests["qps"].is_number());
    assert!(requests["avgLatencyMs"].is_number());
}

#[tokio::test]
async fn metrics_counts_failed_requests() {
    let Some(database) = prepare().await else {
        return;
    };
    let server = server(test_config(), database);

    let first: Value = server.get("/api/system/metrics").await.json();
    let before = &first["data"]["requests"];
    let before_total = before["totalRequests"].as_u64().unwrap_or(0);
    let before_errors = before["totalErrors"].as_u64().unwrap_or(0);
    let before_client = before["clientErrors"].as_u64().unwrap_or(0);

    // 打一个不存在的路径，触发 404。
    let missing = server.get("/api/definitely-not-exists").await;
    missing.assert_status_not_found();

    let second: Value = server.get("/api/system/metrics").await.json();
    let after = &second["data"]["requests"];
    let after_total = after["totalRequests"].as_u64().unwrap_or(0);
    let after_errors = after["totalErrors"].as_u64().unwrap_or(0);
    let after_client = after["clientErrors"].as_u64().unwrap_or(0);

    // 两次读指标 + 一次 404，但第二次读的快照里不含它自己：累计值恰好多 2。
    assert_eq!(
        after_total,
        before_total + 2,
        "累计请求数不符合预期：{before_total} -> {after_total}"
    );
    assert_eq!(after_client, before_client + 1, "404 应计入客户端错误");
    assert_eq!(after_errors, before_errors + 1, "404 应计入累计错误");
    assert!(after["totalErrorRatePercent"].is_number());
    assert!(after["windowErrorRatePercent"].is_number());
}

#[tokio::test]
async fn metrics_route_is_protected_like_other_system_routes() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
    let server = server(config, database);

    let anonymous = server.get("/api/system/metrics").await;
    anonymous.assert_status_unauthorized();

    let cookie = login_cookie(&server).await;
    let authorized = server
        .get("/api/system/metrics")
        .add_header("cookie", cookie.as_str())
        .await;
    authorized.assert_status_ok();
}
