//! rustup 发布版本目录集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_snapshot.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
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

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::rustup_release_version;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    Set,
};
use serde_json::Value;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup release 集成测试",
            "cratestack_rustup_release_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 插入一条可用发布版本记录。
async fn seed_release(
    database: &DatabaseConnection,
    version: &str,
    release_date: &str,
    available: bool,
) {
    let now = cratestack_common::time::now().fixed_offset();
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
    // total 是内置目录条目数，imported 只统计新插入的行，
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
    assert_eq!(body["code"], "40009");
}

#[tokio::test]
async fn sync_bundled_requires_admin_login_when_enabled() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let mut config = state.config().clone();
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
    let database = state.require_database().expect("数据库应可用").clone();
    let guarded = AppState::with_database(config, database);
    let guarded_server = server(guarded);
    let response = guarded_server
        .post("/api/rustup/releases/sync-bundled")
        .await;
    response.assert_status_unauthorized();
    let cookie = login_cookie(&guarded_server).await;
    let allowed = guarded_server
        .post("/api/rustup/releases/sync-bundled")
        .add_header("cookie", cookie.as_str())
        .await;
    allowed.assert_status_ok();
    let body: Value = allowed.json();
    assert!(body["data"]["imported"].as_i64().unwrap_or(0) > 0);
}
