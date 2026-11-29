//! 仓库域集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::proxy_repository;
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};
use serde_json::{Value, json};

/// 测试 schema 序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    rsp_infra::testing::database_url()
}

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            return rsp_infra::testing::skip(format!(
                "跳过仓库域集成测试：无法连接数据库（{error}）"
            ));
        }
    };
    // 每个测试使用独立 schema，避免并行执行时互相清理表。
    let schema = format!(
        "rsp_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if let Err(error) = admin.execute_unprepared(&drop_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过仓库域集成测试：清理 schema 失败（{error}）"
        ));
    }
    if let Err(error) = admin.execute_unprepared(&create_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过仓库域集成测试：创建 schema 失败（{error}）"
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
                "跳过仓库域集成测试：连接 schema 失败（{error}）"
            ));
        }
    };
    if let Err(error) = rsp_infra::run_migrations(&database).await {
        return rsp_infra::testing::skip(format!("跳过仓库域集成测试：迁移失败（{error}）"));
    }

    let mut config = Config::default();
    config.database.url = url;
    let state = AppState::with_database(config, database.clone());
    Some((state, database))
}

/// 构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一个代理仓库并返回 ID。
async fn seed_proxy(database: &DatabaseConnection, code: &str, protocol_type: i32) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let active = proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("代理 {code}")),
        protocol_type: Set(protocol_type),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(database).await.expect("插入代理仓库失败").id
}

#[tokio::test]
async fn list_returns_empty_page() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/repositories?page=1&size=20").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["page"], 1);
    assert_eq!(body["data"]["size"], 20);
    assert_eq!(body["data"]["total"], 0);
    assert_eq!(body["data"]["hasNext"], false);
}

#[tokio::test]
async fn create_repository_returns_view() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories")
        .json(&json!({
            "code": "  Hosted ",
            "name": " 本地仓库 ",
            "kind": 1,
            "description": "  说明  ",
            "enabled": true
        }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["code"], "hosted");
    assert_eq!(body["data"]["name"], "本地仓库");
    assert_eq!(body["data"]["description"], "说明");
    assert_eq!(body["data"]["kind"], 1);
}

#[tokio::test]
async fn create_duplicate_code_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let payload = json!({
        "code": "hosted",
        "name": "本地仓库",
        "kind": 1,
        "enabled": true
    });
    server
        .post("/api/repositories")
        .json(&payload)
        .await
        .assert_status_ok();
    let response = server.post("/api/repositories").json(&payload).await;
    // Java REPOSITORY_CODE_EXISTS 为 409。
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "REPOSITORY_CODE_EXISTS");
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn create_with_invalid_code_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories")
        .json(&json!({
            "code": "bad code",
            "name": "非法编码",
            "kind": 1,
            "enabled": true
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "CODE_INVALID");
}

#[tokio::test]
async fn update_kind_is_immutable() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let created: Value = server
        .post("/api/repositories")
        .json(&json!({
            "code": "custom",
            "name": "自定义仓库",
            "kind": 1,
            "enabled": true
        }))
        .await
        .json();
    let id = created["data"]["id"].as_i64().expect("缺少 id");

    let response = server
        .put(&format!("/api/repositories/{id}/config"))
        .json(&json!({
            "code": "custom",
            "name": "自定义仓库",
            "kind": 2,
            "enabled": true
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "REPOSITORY_KIND_IMMUTABLE");
}

#[tokio::test]
async fn delete_default_repository_is_denied() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let created: Value = server
        .post("/api/repositories")
        .json(&json!({
            "code": "rustup",
            "name": "rustup 仓库",
            "kind": 2,
            "enabled": true
        }))
        .await
        .json();
    let id = created["data"]["id"].as_i64().expect("缺少 id");

    let response = server
        .delete(&format!("/api/repositories/{id}/config"))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "DEFAULT_REPOSITORY_DELETE_DENIED");
}

#[tokio::test]
async fn unknown_repository_returns_not_found() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/repositories/999999/config").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "REPOSITORY_NOT_FOUND");
    assert_eq!(body["message"], "本地仓库不存在");
}

#[tokio::test]
async fn config_lists_members_and_available_proxies() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let proxy_id = seed_proxy(&database, "crates-io", 1).await;
    let other_id = seed_proxy(&database, "rustup-cn", 2).await;
    let server = server(state);

    let created: Value = server
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": proxy_id, "priority": 10, "enabled": true }
            ]
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK");
    let members = created["data"]["proxyMembers"]
        .as_array()
        .expect("缺少 proxyMembers");
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["failoverPolicy"], "FIRST_SUCCESS");
    assert_eq!(members[0]["proxyRepository"]["code"], "crates-io");

    let available = created["data"]["availableProxyRepositories"]
        .as_array()
        .expect("缺少 availableProxyRepositories");
    assert!(available.is_empty(), "同协议代理已被绑定");

    let id = created["data"]["repository"]["id"]
        .as_i64()
        .expect("缺少 id");
    let updated: Value = server
        .put(&format!("/api/repositories/{id}/config"))
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": []
        }))
        .await
        .json();
    let available = updated["data"]["availableProxyRepositories"]
        .as_array()
        .expect("缺少 availableProxyRepositories");
    assert_eq!(available.len(), 1);
    assert_eq!(available[0]["id"], proxy_id);
    assert_ne!(available[0]["id"], other_id);
}

#[tokio::test]
async fn proxy_member_protocol_mismatch_is_rejected() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let rustup_proxy = seed_proxy(&database, "rustup-cn", 2).await;
    let response = server(state)
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": rustup_proxy, "priority": 1, "enabled": true }
            ]
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "REPOSITORY_PROXY_PROTOCOL_MISMATCH");
}

#[tokio::test]
async fn missing_proxy_member_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": 424242, "priority": 1, "enabled": true }
            ]
        }))
        .await;
    // Java PROXY_REPOSITORY_NOT_FOUND 为 404。
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "PROXY_REPOSITORY_NOT_FOUND");
}
