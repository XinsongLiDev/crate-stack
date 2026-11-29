//! 任务与管理端会话集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{job, proxy_repository, repository, repository_proxy_binding};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};
use serde_json::Value;

/// 测试 schema 序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    rsp_infra::testing::database_url()
}

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            return rsp_infra::testing::skip(format!(
                "跳过任务域集成测试：无法连接数据库（{error}）"
            ));
        }
    };
    let schema = format!(
        "rsp_job_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if let Err(error) = admin.execute_unprepared(&drop_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过任务域集成测试：清理 schema 失败（{error}）"
        ));
    }
    if let Err(error) = admin.execute_unprepared(&create_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过任务域集成测试：创建 schema 失败（{error}）"
        ));
    }

    let mut options = ConnectOptions::new(url.clone());
    options
        .max_connections(5)
        .min_connections(1)
        .sqlx_logging(false)
        .set_schema_search_path(schema);
    let database = match Database::connect(options).await {
        Ok(conn) => conn,
        Err(error) => {
            return rsp_infra::testing::skip(format!(
                "跳过任务域集成测试：连接 schema 失败（{error}）"
            ));
        }
    };
    if let Err(error) = rsp_infra::run_migrations(&database).await {
        return rsp_infra::testing::skip(format!("跳过任务域集成测试：迁移失败（{error}）"));
    }
    Some(database)
}

/// 构造指向测试库的配置。
fn test_config() -> Config {
    let mut config = Config::default();
    config.database.url = database_url();
    config
}

/// 用指定配置与数据库构造测试服务器。
fn server(config: Config, database: DatabaseConnection) -> TestServer {
    let state = AppState::with_database(config, database);
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一个任务行。
async fn seed_job(database: &DatabaseConnection, job_type: i32, status: i32, title: &str) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let inserted = job::ActiveModel {
        job_type: Set(job_type),
        status: Set(status),
        title: Set(title.to_owned()),
        progress: Set(0),
        request_json: Set(None),
        result_json: Set(None),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await;
    assert!(inserted.is_ok(), "插入任务失败");
    inserted.expect("插入任务失败").id
}

/// 为 rustup 仓库插入一个可用的 dist 代理绑定。
///
/// rustup 同步任务要求 rustup 仓库存在启用的 RUSTUP_DIST 端点，否则返回
/// RUSTUP_SYNC_PROXY_MISSING（Java ErrorCode.java:509，400）。
async fn seed_rustup_proxy(database: &DatabaseConnection) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let repository_id = repository::ActiveModel {
        code: Set("rustup".to_owned()),
        name: Set("rustup 仓库".to_owned()),
        kind: Set(2),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入仓库失败")
    .id;
    let proxy_id = proxy_repository::ActiveModel {
        code: Set("rust-lang-static".to_owned()),
        name: Set("rustup 官方".to_owned()),
        protocol_type: Set(2),
        rustup_dist_url: Set(Some("https://static.rust-lang.org".to_owned())),
        rustup_update_url: Set(Some("https://static.rust-lang.org/rustup".to_owned())),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理仓库失败")
    .id;
    repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_id),
        proxy_repository_id: Set(proxy_id),
        priority: Set(10),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理绑定失败");
    proxy_id
}

#[tokio::test]
async fn job_list_returns_empty_page() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database).get("/api/jobs").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];
    assert_eq!(data["page"], 1);
    assert_eq!(data["size"], 20);
    assert_eq!(data["total"], 0);
    assert_eq!(data["hasNext"], false);
    assert_eq!(data["items"].as_array().map(Vec::len), Some(0));
}

#[tokio::test]
async fn job_list_orders_by_created_at_desc_and_filters_by_type() {
    let Some(database) = prepare().await else {
        return;
    };
    let first = seed_job(&database, 1, 3, "rustup 同步").await;
    let second = seed_job(&database, 3, 1, "仓库导入").await;
    let response = server(test_config(), database)
        .get("/api/jobs?size=10")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], second);
    assert_eq!(items[1]["id"], first);
    assert_eq!(items[0]["type"], 3);
    assert_eq!(items[0]["status"], 1);
    assert_eq!(items[0]["progress"], 0);
}

#[tokio::test]
async fn job_list_filters_by_type_query() {
    let Some(database) = prepare().await else {
        return;
    };
    seed_job(&database, 1, 3, "rustup 同步").await;
    seed_job(&database, 3, 1, "仓库导入").await;
    let response = server(test_config(), database)
        .get("/api/jobs?type=3")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["type"], 3);
}

#[tokio::test]
async fn job_list_rejects_unknown_type() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database)
        .get("/api/jobs?type=99")
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn job_detail_returns_row() {
    let Some(database) = prepare().await else {
        return;
    };
    let id = seed_job(&database, 2, 2, "Cargo 代理预取").await;
    let response = server(test_config(), database)
        .get(&format!("/api/jobs/{id}"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["id"], id);
    assert_eq!(body["data"]["title"], "Cargo 代理预取");
}

#[tokio::test]
async fn unknown_job_returns_not_found() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database).get("/api/jobs/999").await;
    assert_eq!(response.status_code().as_u16(), 404);
    let body: Value = response.json();
    assert_eq!(body["code"], "JOB_NOT_FOUND");
}

#[tokio::test]
async fn job_list_requires_database() {
    let state = AppState::new(Config::default());
    let server = TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败");
    let response = server.get("/api/jobs").await;
    assert_eq!(response.status_code().as_u16(), 500);
    let body: Value = response.json();
    assert_eq!(body["code"], "INTERNAL_ERROR");
}

#[tokio::test]
async fn admin_session_reports_disabled_auth() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database)
        .get("/api/admin/session")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["enabled"], false);
    assert_eq!(body["data"]["authenticated"], true);
}

#[tokio::test]
async fn admin_session_login_sets_cookie_when_enabled() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let response = server(config, database)
        .post("/api/admin/session")
        .json(&serde_json::json!({ "token": "s3cret" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["enabled"], true);
    assert_eq!(body["data"]["authenticated"], true);
    let cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        cookie.contains("rust_rsp_admin=s3cret"),
        "实际 Cookie: {cookie}"
    );
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.contains("Max-Age=43200"));
}

#[tokio::test]
async fn admin_session_login_rejects_invalid_token() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let response = server(config, database)
        .post("/api/admin/session")
        .json(&serde_json::json!({ "token": "bad" }))
        .await;
    assert_eq!(response.status_code().as_u16(), 401);
    let body: Value = response.json();
    assert_eq!(body["code"], "ADMIN_UNAUTHORIZED");
    assert_eq!(body["message"], "Unauthorized");
}

#[tokio::test]
async fn admin_session_login_rejects_blank_token() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database)
        .post("/api/admin/session")
        .json(&serde_json::json!({ "token": "   " }))
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "VALIDATION_FAILED");
    assert_eq!(body["message"], "管理端 token 不能为空");
}

#[tokio::test]
async fn admin_session_logout_clears_cookie() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let response = server(config, database).delete("/api/admin/session").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["enabled"], true);
    assert_eq!(body["data"]["authenticated"], false);
    let cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(cookie.contains("Max-Age=0"), "实际 Cookie: {cookie}");
}

#[tokio::test]
async fn protected_route_requires_token_when_auth_enabled() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let server = server(config, database);

    let anonymous = server.get("/api/dashboard").await;
    assert_eq!(anonymous.status_code().as_u16(), 401);
    let body: Value = anonymous.json();
    assert_eq!(body["code"], "ADMIN_UNAUTHORIZED");
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));

    let authorized = server
        .get("/api/dashboard")
        .add_header("authorization", "Bearer s3cret")
        .await;
    authorized.assert_status_ok();
}

#[tokio::test]
async fn session_endpoint_stays_public_when_auth_enabled() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let response = server(config, database).get("/api/admin/session").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["enabled"], true);
    assert_eq!(body["data"]["authenticated"], false);
}

#[tokio::test]
async fn create_rustup_sync_rejects_empty_version() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    let response = server(config, database)
        .post("/api/jobs/rustup-sync")
        .json(&serde_json::json!({}))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("RUSTUP_VERSION_INVALID"));
}

#[tokio::test]
async fn create_rustup_sync_requires_online_rustup() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.offline_lock = true;
    let response = server(config, database)
        .post("/api/jobs/rustup-sync")
        .json(&serde_json::json!({ "version": "stable" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(
        body["code"].as_str(),
        Some("DEPLOYMENT_ONLINE_RUSTUP_DISABLED")
    );
}

#[tokio::test]
async fn create_rustup_sync_returns_job_view() {
    let Some(database) = prepare().await else {
        return;
    };
    seed_rustup_proxy(&database).await;
    let mut config = test_config();
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    let response = server(config, database)
        .post("/api/jobs/rustup-sync")
        .json(&serde_json::json!({ "version": "stable", "mode": 1 }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("OK"));
    assert_eq!(body["data"]["type"].as_i64(), Some(1));
    assert_eq!(body["data"]["status"].as_i64(), Some(1));
    assert!(
        body["data"]["title"]
            .as_str()
            .is_some_and(|title| title.starts_with("rustup 同步"))
    );
}
