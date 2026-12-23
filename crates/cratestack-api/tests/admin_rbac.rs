//! 用户、角色与权限管理集成测试。
//!
//! 覆盖内置角色同步、自定义角色创建、库内用户登录、按权限粒度放行与拒绝、
//! 删除仍被引用的角色、停用用户后旧会话立即失效。数据库不可用时整体跳过。

mod common;

use axum_test::TestServer;
use cratestack_common::Permission;
use cratestack_config::Config;
use serde_json::Value;

/// 构造启用认证并预置超级用户 root 的配置。
fn config_with_root() -> Config {
    let mut config = Config::default();
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
    config
}

/// 登录并返回会话 Cookie 原始值（name=value）。
async fn login_cookie(server: &TestServer, username: &str, password: &str) -> String {
    let response = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": username, "password": password }))
        .await;
    response.assert_status_ok();
    extract_cookie(&response)
}

/// 从 Set-Cookie 头取出 name=value。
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
async fn custom_role_scopes_a_database_user() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过角色权限测试", "cratestack_admin_rbac_it"),
        |config| {
            *config = config_with_root();
        },
    )
    .await
    else {
        return;
    };
    cratestack_api::ensure_builtin_roles(&env.state)
        .await
        .expect("内置角色同步失败");
    let server = common::server(env.state);
    let root = login_cookie(&server, "root", "root-pass").await;

    // 内置角色已经写入数据库，且编码与级别固定。
    let roles: Value = server
        .get("/api/admin/roles")
        .add_header("cookie", root.as_str())
        .await
        .json();
    assert_eq!(roles["code"], "OK");
    let items = roles["data"].as_array().expect("角色列表必须是数组");
    assert_eq!(items.len(), 3, "内置角色应为 3 个：{items:?}");
    let codes: Vec<&str> = items
        .iter()
        .filter_map(|item| item["code"].as_str())
        .collect();
    assert!(codes.contains(&"super_admin"));
    assert!(codes.contains(&"operator"));
    assert!(codes.contains(&"viewer"));

    // 创建自定义角色：只能读仓库与运行状态。
    let created: Value = server
        .post("/api/admin/roles")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({
            "code": "auditor",
            "name": "稽核员",
            "description": "只读仓库与运行状态",
            "level": 1,
            "permissions": [Permission::RepositoryRead.code(), Permission::JobRead.code(), Permission::SystemRead.code()],
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK", "创建角色失败：{created}");
    assert_eq!(created["data"]["builtin"], false);

    // 创建数据库用户并绑定该角色。
    let user: Value = server
        .post("/api/admin/users")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({
            "username": "audit",
            "password": "audit-pass",
            "roleCode": "auditor",
            "displayName": "稽核账号",
        }))
        .await
        .json();
    assert_eq!(user["code"], "OK", "创建用户失败：{user}");
    assert_eq!(user["data"]["roleCode"], "auditor");
    assert_eq!(user["data"]["roleName"], "稽核员");
    assert_eq!(user["data"]["passwordHash"], Value::Null);

    // 库内用户可登录，会话视图带角色编码与权限列表。
    let session: Value = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "audit", "password": "audit-pass" }))
        .await
        .json();
    assert_eq!(session["data"]["authenticated"], true);
    assert_eq!(session["data"]["roleCode"], "auditor");
    assert_eq!(session["data"]["level"], 1);
    let audit = {
        let response = server
            .post("/api/admin/session")
            .json(&serde_json::json!({ "username": "audit", "password": "audit-pass" }))
            .await;
        extract_cookie(&response)
    };

    // 有 RepositoryRead / JobRead：可读。
    for path in ["/api/repositories", "/api/jobs"] {
        server
            .get(path)
            .add_header("cookie", audit.as_str())
            .await
            .assert_status_ok();
    }
    // 缺 RepositoryWrite：写被拒，且错误码指出所需权限。
    let denied = server
        .post("/api/repositories")
        .add_header("cookie", audit.as_str())
        .json(&serde_json::json!({}))
        .await;
    assert_eq!(denied.status_code().as_u16(), 403, "缺少写权限应拒绝");
    let body: Value = denied.json();
    assert_eq!(body["code"], "40301");

    // 缺 UserRead：用户管理接口拒绝。
    let denied = server
        .get("/api/admin/users")
        .add_header("cookie", audit.as_str())
        .await;
    assert_eq!(denied.status_code().as_u16(), 403);

    // 角色仍被引用时不可删除。
    let in_use = server
        .delete("/api/admin/roles/auditor")
        .add_header("cookie", root.as_str())
        .await;
    assert_eq!(in_use.status_code().as_u16(), 409);
    let body: Value = in_use.json();
    assert_eq!(body["code"], "40901");

    // 停用用户后旧会话立即失效。
    server
        .patch("/api/admin/users/audit")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({ "enabled": false }))
        .await
        .assert_status_ok();
    let stale = server
        .get("/api/jobs")
        .add_header("cookie", audit.as_str())
        .await;
    assert_eq!(stale.status_code().as_u16(), 401, "停用后的旧会话必须失效");

    // 内置角色不可删除。
    let builtin = server
        .delete("/api/admin/roles/viewer")
        .add_header("cookie", root.as_str())
        .await;
    assert_eq!(builtin.status_code().as_u16(), 400);
    let body: Value = builtin.json();
    assert_eq!(body["code"], "40002");
}

#[tokio::test]
async fn permission_catalog_is_exposed() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过权限目录测试", "cratestack_admin_perm_is"),
        |config| {
            *config = config_with_root();
        },
    )
    .await
    else {
        return;
    };
    let server = common::server(env.state);
    let root = login_cookie(&server, "root", "root-pass").await;
    let body: Value = server
        .get("/api/admin/permissions")
        .add_header("cookie", root.as_str())
        .await
        .json();
    assert_eq!(body["code"], "OK");
    let items = body["data"].as_array().expect("权限目录必须是数组");
    assert_eq!(items.len(), Permission::ALL.len());
    assert_eq!(items[0]["name"], "REPOSITORY_READ");
    assert_eq!(items[0]["code"], Permission::RepositoryRead.code());
    // 响应只下发稳定键，展示文案由前端按 code 本地化。
    assert_eq!(items[0]["categoryCode"], "repository");
    assert!(items[0].get("description").is_none());
    let last = &items[items.len() - 1];
    assert_eq!(last["code"], Permission::RoleWrite.code());
    assert_eq!(last["categoryCode"], "identity");
}
#[tokio::test]
async fn database_user_password_change_and_delete_invalidate_sessions() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过数据库会话失效测试", "cratestack_admin_session_it"),
        |config| {
            *config = config_with_root();
        },
    )
    .await
    else {
        return;
    };
    cratestack_api::ensure_builtin_roles(&env.state)
        .await
        .expect("内置角色同步失败");
    let server = common::server(env.state);
    let root = login_cookie(&server, "root", "root-pass").await;

    let created: Value = server
        .post("/api/admin/users")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({
            "username": "session-user",
            "password": "first-pass",
            "roleCode": "viewer",
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK", "创建用户失败：{created}");

    let old_cookie = login_cookie(&server, "session-user", "first-pass").await;
    server
        .get("/api/jobs")
        .add_header("cookie", old_cookie.as_str())
        .await
        .assert_status_ok();

    // 改口令后旧会话立即失效，新口令可以登录。
    server
        .patch("/api/admin/users/session-user")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({ "password": "second-pass" }))
        .await
        .assert_status_ok();
    let stale = server
        .get("/api/jobs")
        .add_header("cookie", old_cookie.as_str())
        .await;
    assert_eq!(
        stale.status_code().as_u16(),
        401,
        "数据库账号改口令后旧会话必须失效"
    );
    let new_cookie = login_cookie(&server, "session-user", "second-pass").await;
    server
        .get("/api/jobs")
        .add_header("cookie", new_cookie.as_str())
        .await
        .assert_status_ok();

    // 删除账号后旧会话同样失效，不允许回落到令牌里的角色。
    server
        .delete("/api/admin/users/session-user")
        .add_header("cookie", root.as_str())
        .await
        .assert_status_ok();
    let deleted = server
        .get("/api/jobs")
        .add_header("cookie", new_cookie.as_str())
        .await;
    assert_eq!(
        deleted.status_code().as_u16(),
        401,
        "数据库账号删除后旧会话必须失效"
    );
}
