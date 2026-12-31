//! 用户、角色与权限管理集成测试。
//!
//! 覆盖内置角色同步、自定义角色创建、库内用户登录、按权限粒度放行与拒绝、
//! 删除仍被引用的角色、停用用户后旧会话立即失效。数据库不可用时整体跳过。

mod common;

use axum_test::TestServer;
use cratestack_common::Permission;
use cratestack_config::Config;
use serde_json::Value;

/// 在现有测试配置上启用认证并预置超级用户 root，保留公共夹具的临时存储根与数据库配置。
fn apply_root(config: &mut Config) {
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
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
            apply_root(config);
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
    assert_eq!(body["code"], "40303");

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
            apply_root(config);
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
            apply_root(config);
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

#[tokio::test]
async fn role_database_failure_is_rejected_with_server_error() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过角色表故障测试", "cratestack_admin_role_failure_it"),
        |config| {
            apply_root(config);
        },
    )
    .await
    else {
        return;
    };
    cratestack_api::ensure_builtin_roles(&env.state)
        .await
        .expect("内置角色同步失败");
    let server = common::server(env.state.clone());
    let root = login_cookie(&server, "root", "root-pass").await;
    let created: Value = server
        .post("/api/admin/users")
        .add_header("cookie", root.as_str())
        .json(&serde_json::json!({
            "username": "role-outage",
            "password": "role-outage-pass",
            "roleCode": "viewer",
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK", "创建用户失败：{created}");
    let user_cookie = login_cookie(&server, "role-outage", "role-outage-pass").await;
    server
        .get("/api/jobs")
        .add_header("cookie", user_cookie.as_str())
        .await
        .assert_status_ok();

    // 模拟角色表故障：认证必须显式失败，绝不能回退到内置角色权限。
    use sea_orm::ConnectionTrait;
    env.database
        .execute_unprepared("DROP TABLE admin_role")
        .await
        .expect("删除 admin_role 表失败");

    let protected = server
        .get("/api/jobs")
        .add_header("cookie", user_cookie.as_str())
        .await;
    assert_eq!(
        protected.status_code().as_u16(),
        500,
        "角色查询失败必须返回 500，不能回退权限"
    );
    let body: Value = protected.json();
    assert_eq!(body["code"], "50001");

    let status = server
        .get("/api/admin/session")
        .add_header("cookie", user_cookie.as_str())
        .await;
    assert_eq!(
        status.status_code().as_u16(),
        500,
        "会话状态查询必须暴露角色存储故障，不能伪装成匿名"
    );

    let login = server
        .post("/api/admin/session")
        .json(&serde_json::json!({
            "username": "role-outage",
            "password": "role-outage-pass",
        }))
        .await;
    assert_eq!(
        login.status_code().as_u16(),
        500,
        "角色解析失败时登录不得签发会话"
    );
}
