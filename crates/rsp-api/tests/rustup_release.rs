//! rustup 发布版本目录集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_snapshot.rs）。数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::rustup_release_version;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
    EntityTrait, PaginatorTrait, QueryFilter, Set,
};
use serde_json::Value;

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

/// 准备独立 schema 与独立存储根目录。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过 rustup release 集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rustup_release_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup release 集成测试：准备 schema 失败");
        return None;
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
            eprintln!("跳过 rustup release 集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup release 集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-rustup-release-it-{}-{seq}",
        std::process::id()
    ));
    let mut config = Config::default();
    config.database.url = url;
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.server.public_base_url = Some("https://mirror.example.com".to_owned());
    config.storage.root = root.clone();
    let state = AppState::with_database(config, database.clone());
    Some((state, database, root))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一条可用发布版本记录。
async fn seed_release(
    database: &DatabaseConnection,
    version: &str,
    release_date: &str,
    available: bool,
) {
    let now = chrono::Utc::now().fixed_offset();
    rustup_release_version::ActiveModel {
        version: Set(version.to_owned()),
        channel: Set("stable".to_owned()),
        release_date: Set(Some(release_date.to_owned())),
        announcement_url: Set(Some(format!(
            "https://blog.rust-lang.org/{release_date}/Rust-{version}.html"
        ))),
        manifest_path: Set(format!("channel-rust-{version}.toml")),
        available: Set(available),
        source: Set("seed".to_owned()),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入发布版本失败");
}

#[tokio::test]
async fn list_returns_paged_releases_sorted_by_date() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_release(&database, "1.80.0", "2024/07/25", true).await;
    seed_release(&database, "1.81.0", "2024/09/05", true).await;
    seed_release(&database, "1.82.0", "2024/10/17", false).await;
    let response = server(state)
        .get("/api/rustup/releases")
        .add_query_param("page", "1")
        .add_query_param("size", "10")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let items = body["data"]["items"].as_array().expect("items 必须是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["version"], "1.81.0");
    assert_eq!(items[1]["version"], "1.80.0");
    assert_eq!(body["data"]["total"], 2);
    assert_eq!(body["data"]["hasNext"], false);
}

#[tokio::test]
async fn list_filters_by_keyword() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_release(&database, "1.80.0", "2024/07/25", true).await;
    seed_release(&database, "1.81.0", "2024/09/05", true).await;
    let response = server(state)
        .get("/api/rustup/releases")
        .add_query_param("keyword", "1.81")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("items 必须是数组");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["version"], "1.81.0");
    assert_eq!(items[0]["manifestPath"], "channel-rust-1.81.0.toml");
}

#[tokio::test]
async fn list_imports_bundled_catalog_when_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/rustup/releases").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("items 必须是数组");
    assert!(!items.is_empty(), "空目录应自动导入内置目录");
    assert_eq!(items[0]["source"], "bundled-release-catalog");
}

#[tokio::test]
async fn sync_bundled_imports_without_overwriting() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_release(&database, "1.80.0", "2024/07/25", true).await;
    let response = server(state)
        .post("/api/rustup/releases/sync-bundled")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["sourceKind"], 2);
    assert_eq!(body["data"]["fallbackUsed"], false);
    assert_eq!(body["data"]["updated"], 0);
    let imported = body["data"]["imported"].as_i64().unwrap_or(0);
    let total = body["data"]["total"].as_i64().unwrap_or(0);
    // 与 Java 一致：total 是内置目录条目数，imported 只统计新插入的行，
    // 已存在的 1.80.0 被跳过（overwriteExisting=false），因此 imported = total - 1。
    assert_eq!(total, 58);
    assert_eq!(imported, total - 1);
    let existing = rustup_release_version::Entity::find()
        .filter(rustup_release_version::Column::Version.eq("1.80.0"))
        .one(&database)
        .await
        .expect("查询失败")
        .expect("记录应存在");
    assert_eq!(existing.source, "seed");
}

#[tokio::test]
async fn sync_official_falls_back_to_bundled_catalog() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    // 官方发布页在测试机上通常可达，这里显式指向不可达地址以稳定触发内置目录兜底。
    let mut config = state.config().clone();
    config.rustup_release_sync.official_releases_url = "http://127.0.0.1:1/releases/".to_owned();
    let database = state.require_database().expect("数据库应可用").clone();
    let offline_official = AppState::with_database(config, database.clone());
    let response = server(offline_official)
        .post("/api/rustup/releases/sync")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["fallbackUsed"], true);
    assert_eq!(body["data"]["sourceKind"], 2);
    let message = body["data"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("内置版本目录兜底"), "实际消息: {message}");
    let count = rustup_release_version::Entity::find()
        .count(&database)
        .await
        .expect("统计失败");
    assert!(count > 0);
}

#[tokio::test]
async fn sync_official_is_rejected_when_offline_lock_enabled() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let mut config = state.config().clone();
    config.deployment.offline_lock = true;
    let database = state.require_database().expect("数据库应可用").clone();
    let offline = AppState::with_database(config, database);
    let response = server(offline).post("/api/rustup/releases/sync").await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "DEPLOYMENT_ONLINE_RUSTUP_DISABLED");
}

#[tokio::test]
async fn sync_bundled_requires_admin_token_when_enabled() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let mut config = state.config().clone();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "secret-token".to_owned();
    let database = state.require_database().expect("数据库应可用").clone();
    let guarded = AppState::with_database(config, database);
    let response = server(guarded.clone())
        .post("/api/rustup/releases/sync-bundled")
        .await;
    response.assert_status_unauthorized();
    let allowed = server(guarded)
        .post("/api/rustup/releases/sync-bundled")
        .add_header("authorization", "Bearer secret-token")
        .await;
    allowed.assert_status_ok();
    let body: Value = allowed.json();
    assert!(body["data"]["imported"].as_i64().unwrap_or(0) > 0);
}
