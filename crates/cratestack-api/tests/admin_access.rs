//! 超级用户管理模式集成测试。
//!
//! 覆盖匿名 / 只读 / 操作员 / 超级用户四级授权、用户名口令登录以及运行日志查看接口。
//! 数据库不可用时整体跳过。

mod common;

use std::sync::Arc;

use axum::Extension;
use axum::extract::ConnectInfo;
use axum_test::TestServer;
use cratestack_config::{AdminUserConfig, Config};
use serde_json::Value;

/// 在现有测试配置上启用认证，并预置超级用户 root 与两个下级账号。
///
/// 只覆盖认证字段，保留公共夹具设置的临时存储根、数据库 URL 与容量阈值，
/// 避免测试写入仓库目录。
fn apply_roles(config: &mut Config) {
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
    config.admin.auth.users = vec![
        AdminUserConfig {
            username: "ops".to_owned(),
            password: "ops-pass".to_owned(),
            role: "operator".to_owned(),
        },
        AdminUserConfig {
            username: "guest".to_owned(),
            password: "guest-pass".to_owned(),
            role: "viewer".to_owned(),
        },
    ];
}

/// 用 root 账号登录并返回会话 Cookie 的原始值（name=value）。
async fn login_cookie(server: &TestServer, username: &str, password: &str) -> String {
    let response = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": username, "password": password }))
        .await;
    response.assert_status_ok();
    extract_cookie(&response)
}

/// 从 Set-Cookie 响应头取出 name=value 部分。
fn extract_cookie(response: &axum_test::TestResponse) -> String {
    let raw = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    raw.split(';')
        .next()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn anonymous_reaches_only_search_endpoints() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过超管授权测试", "cratestack_admin_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);

    server.get("/api/rustup/snapshots").await.assert_status_ok();

    // 快照前缀下的写接口必须登录；匿名只能读取列表/详情。
    for (method, path) in [
        ("DELETE", "/api/rustup/snapshots/999999"),
        ("POST", "/api/rustup/snapshots/999999/supplement"),
        ("POST", "/api/rustup/snapshots/999999/pull-missing"),
    ] {
        let response = match method {
            "DELETE" => server.delete(path).await,
            _ => server.post(path).await,
        };
        assert_eq!(
            response.status_code().as_u16(),
            401,
            "匿名 {method} {path} 应要求登录"
        );
        let body: Value = response.json();
        assert_eq!(body["code"], "40101", "匿名 {method} {path}");
    }

    for path in [
        "/api/dashboard",
        "/api/jobs",
        "/api/repositories",
        "/api/system/logs",
        "/api/system/metrics",
        "/api/rustup/catalog",
    ] {
        let response = server.get(path).await;
        assert_eq!(response.status_code().as_u16(), 401, "{path} 应要求登录");
        let body: Value = response.json();
        assert_eq!(body["code"], "40101", "{path}");
    }
}

#[tokio::test]
async fn viewer_can_read_but_not_write() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过只读账号测试", "cratestack_admin_viewer_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);
    let cookie = login_cookie(&server, "guest", "guest-pass").await;

    server
        .get("/api/rustup/snapshots")
        .add_header("cookie", cookie.as_str())
        .await
        .assert_status_ok();

    let denied = server
        .post("/api/webhooks")
        .add_header("cookie", cookie.as_str())
        .json(&serde_json::json!({}))
        .await;
    assert_eq!(denied.status_code().as_u16(), 403);
    let body: Value = denied.json();
    assert_eq!(body["code"], "40303");
}

#[tokio::test]
async fn operator_can_operate_but_not_configure() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过操作员账号测试", "cratestack_admin_operator_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);
    let cookie = login_cookie(&server, "ops", "ops-pass").await;

    for path in ["/api/jobs", "/api/dashboard"] {
        server
            .get(path)
            .add_header("cookie", cookie.as_str())
            .await
            .assert_status_ok();
    }

    // 运行状态与运行日志属于只读资源，操作员可看。
    for path in ["/api/system/logs", "/api/system/memory"] {
        server
            .get(path)
            .add_header("cookie", cookie.as_str())
            .await
            .assert_status_ok();
    }

    // 仓库域属运维范围：可读可改。
    for path in ["/api/repositories", "/api/proxy-repositories"] {
        server
            .get(path)
            .add_header("cookie", cookie.as_str())
            .await
            .assert_status_ok();
    }

    // 账号与角色管理不在运维范围内，只对超级用户开放。
    for path in ["/api/admin/users", "/api/admin/roles"] {
        let response = server.get(path).add_header("cookie", cookie.as_str()).await;
        assert_eq!(
            response.status_code().as_u16(),
            403,
            "{path} 仅超级用户可见"
        );
        let body: Value = response.json();
        assert_eq!(body["code"], "40303");
    }
}

#[tokio::test]
async fn superuser_lists_and_reads_runtime_logs() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过运行日志测试", "cratestack_admin_logs_it"),
        |config| {
            apply_roles(config);
            config.logging.directory = config.storage.root.join("logs");
        },
    )
    .await
    else {
        return;
    };
    let logs = env.state.config().logging.directory.clone();
    std::fs::create_dir_all(&logs).expect("创建日志目录失败");
    std::fs::write(
        logs.join("cratestack-2026-12-07.log"),
        "alpha
beta
",
    )
    .expect("写日志失败");
    std::fs::write(logs.join("notes.txt"), "ignore").expect("写无关文件失败");

    let server = common::server(env.state);
    let cookie = login_cookie(&server, "root", "root-pass").await;

    let listed: Value = server
        .get("/api/system/logs")
        .add_header("cookie", cookie.as_str())
        .await
        .json();
    assert_eq!(listed["code"], "OK");
    let items = listed["data"]["items"]
        .as_array()
        .expect("items 必须是数组");
    assert_eq!(items.len(), 1, "无关文件应被忽略：{items:?}");
    assert_eq!(items[0]["name"], "cratestack-2026-12-07.log");
    assert_eq!(items[0]["compressed"], false);

    let tail: Value = server
        .get("/api/system/logs/cratestack-2026-12-07.log?maxBytes=4")
        .add_header("cookie", cookie.as_str())
        .await
        .json();
    assert_eq!(tail["code"], "OK");
    assert_eq!(tail["data"]["content"], "eta\n");
    assert_eq!(tail["data"]["truncated"], true);

    let missing = server
        .get("/api/system/logs/cratestack-2026-12-08.log")
        .add_header("cookie", cookie.as_str())
        .await;
    assert_eq!(missing.status_code().as_u16(), 404);
    let body: Value = missing.json();
    assert_eq!(body["code"], "40402");
}

/// 构造带指定 TCP 来源地址的测试服务器，用于验证按 IP 隔离的登录限流。
fn server_with_ip(state: Arc<cratestack_api::AppState>, ip: [u8; 4]) -> TestServer {
    let address = std::net::SocketAddr::from((ip, 40000));
    let router = cratestack_api::build_router(state).layer(Extension(ConnectInfo(address)));
    TestServer::new(router).expect("测试服务器构建失败")
}

#[tokio::test]
async fn login_failures_are_locked_per_ip_and_username() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过登录限流测试", "cratestack_admin_throttle_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let first_ip = server_with_ip(Arc::clone(&env.state), [192, 0, 2, 10]);
    for attempt in 1..=5 {
        let response = first_ip
            .post("/api/admin/session")
            .json(&serde_json::json!({ "username": "guest", "password": "wrong-pass" }))
            .await;
        assert_eq!(
            response.status_code().as_u16(),
            401,
            "第 {attempt} 次失败应返回 401"
        );
        let body: Value = response.json();
        assert_eq!(body["code"], "40101");
    }

    let locked = first_ip
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "guest", "password": "guest-pass" }))
        .await;
    assert_eq!(
        locked.status_code().as_u16(),
        429,
        "锁定期内正确口令也应被拒绝"
    );
    assert!(
        locked.headers().get("retry-after").is_some(),
        "锁定响应应带 Retry-After"
    );
    let body: Value = locked.json();
    assert_eq!(body["code"], "42902");

    let other_ip = server_with_ip(Arc::clone(&env.state), [192, 0, 2, 11]);
    let allowed = other_ip
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "guest", "password": "guest-pass" }))
        .await;
    allowed.assert_status_ok();

    let other_user = first_ip
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "ops", "password": "ops-pass" }))
        .await;
    other_user.assert_status_ok();
}

#[tokio::test]
async fn login_rejects_oversized_credentials_before_throttling() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过登录输入校验测试", "cratestack_admin_login_input_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let server = server_with_ip(Arc::clone(&env.state), [192, 0, 2, 20]);
    let oversized_username = "u".repeat(129);
    for _ in 0..6 {
        let response = server
            .post("/api/admin/session")
            .json(&serde_json::json!({ "username": oversized_username, "password": "wrong-pass" }))
            .await;
        assert_eq!(response.status_code().as_u16(), 400);
        let body: Value = response.json();
        assert_eq!(body["code"], "40008");
    }
    let oversized_password = "p".repeat(1025);
    for _ in 0..6 {
        let response = server
            .post("/api/admin/session")
            .json(&serde_json::json!({ "username": "root", "password": oversized_password }))
            .await;
        assert_eq!(response.status_code().as_u16(), 400);
        let body: Value = response.json();
        assert_eq!(body["code"], "40008");
    }
    let allowed = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "guest", "password": "guest-pass" }))
        .await;
    allowed.assert_status_ok();
}

#[tokio::test]
async fn login_ip_backstop_locks_username_rotation() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过登录 IP 兜底限流测试", "cratestack_admin_login_ip_it"),
        |config| {
            apply_roles(config);
        },
    )
    .await
    else {
        return;
    };
    let server = server_with_ip(Arc::clone(&env.state), [192, 0, 2, 30]);
    for index in 0..20 {
        let username = format!("rotating-{index}");
        let response = server
            .post("/api/admin/session")
            .json(&serde_json::json!({ "username": username, "password": "wrong-pass" }))
            .await;
        assert_eq!(
            response.status_code().as_u16(),
            401,
            "第 {} 次未知用户登录应返回 401",
            index + 1
        );
        let body: Value = response.json();
        assert_eq!(body["code"], "40101");
    }
    let locked = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "guest", "password": "guest-pass" }))
        .await;
    assert_eq!(locked.status_code().as_u16(), 429);
    assert!(locked.headers().get("retry-after").is_some());
    let body: Value = locked.json();
    assert_eq!(body["code"], "42902");
}
