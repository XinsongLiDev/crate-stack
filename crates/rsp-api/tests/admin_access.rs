//! 超级用户管理模式集成测试。
//!
//! 覆盖匿名 / 只读 / 操作员 / 超级用户四级授权、用户名口令登录、兼容共享 token
//! 以及运行日志查看接口。数据库不可用时整体跳过。

mod common;

use axum_test::TestServer;
use rsp_config::{AdminUserConfig, Config};
use serde_json::Value;

/// 构造启用认证的配置，预置超级用户 root 与两个下级账号。
fn config_with_roles() -> Config {
    let mut config = Config::default();
    config.admin.auth.enabled = true;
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
    config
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
        common::EnvOptions::new("跳过超管授权测试", "rsp_admin_it"),
        |config| {
            *config = config_with_roles();
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);

    server.get("/api/rustup/snapshots").await.assert_status_ok();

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
        assert_eq!(body["code"], "ADMIN_UNAUTHORIZED", "{path}");
    }
}

#[tokio::test]
async fn viewer_can_read_but_not_write() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过只读账号测试", "rsp_admin_viewer_it"),
        |config| {
            *config = config_with_roles();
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
    assert_eq!(body["code"], "ADMIN_FORBIDDEN");
}

#[tokio::test]
async fn operator_can_operate_but_not_configure() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过操作员账号测试", "rsp_admin_operator_it"),
        |config| {
            *config = config_with_roles();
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
        assert_eq!(body["code"], "ADMIN_FORBIDDEN");
    }
}

#[tokio::test]
async fn superuser_lists_and_reads_runtime_logs() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过运行日志测试", "rsp_admin_logs_it"),
        |config| {
            *config = config_with_roles();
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
        logs.join("rsp-2026-12-07.log"),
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
    assert_eq!(items[0]["name"], "rsp-2026-12-07.log");
    assert_eq!(items[0]["compressed"], false);

    let tail: Value = server
        .get("/api/system/logs/rsp-2026-12-07.log?maxBytes=4")
        .add_header("cookie", cookie.as_str())
        .await
        .json();
    assert_eq!(tail["code"], "OK");
    assert_eq!(tail["data"]["content"], "eta\n");
    assert_eq!(tail["data"]["truncated"], true);

    let missing = server
        .get("/api/system/logs/rsp-2026-12-08.log")
        .add_header("cookie", cookie.as_str())
        .await;
    assert_eq!(missing.status_code().as_u16(), 404);
    let body: Value = missing.json();
    assert_eq!(body["code"], "SYSTEM_LOG_FILE_NOT_FOUND");
}

#[tokio::test]
async fn legacy_shared_token_still_authenticates() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过共享 token 测试", "rsp_admin_legacy_it"),
        |config| {
            config.admin.auth.enabled = true;
            config.admin.auth.token = "legacy-secret".to_owned();
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);

    let response = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "token": "legacy-secret" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["authenticated"], true);
    assert_eq!(body["data"]["role"], "SUPER_ADMIN");
    let cookie = extract_cookie(&response);
    assert!(cookie.starts_with("rust_rsp_admin=v1."), "{cookie}");

    server
        .get("/api/dashboard")
        .add_header("authorization", "Bearer legacy-secret")
        .await
        .assert_status_ok();
}
