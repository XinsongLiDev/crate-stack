//! Cargo registry 协议集成测试：`config.json` 与 sparse index。
//!
//! 需要本地 PostgreSQL（同 repository.rs）。数据库不可用时跳过。

use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::crate_version;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait, Set};
use serde_json::Value;

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过 Cargo 协议集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let schema = format!(
        "rsp_cargo_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 Cargo 协议集成测试：准备 schema 失败");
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
            eprintln!("跳过 Cargo 协议集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 Cargo 协议集成测试：迁移失败");
        return None;
    }
    let mut config = Config::default();
    config.database.url = url;
    let state = AppState::with_database(config, database.clone());
    Some((state, database))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一条 crate 版本记录并返回 ID。
async fn seed_version(
    database: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    version: &str,
    yanked: bool,
) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let active = crate_version::ActiveModel {
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(crate_name.to_owned())),
        crate_version: Set(version.to_owned()),
        semver_key: Set(Some(version.to_owned())),
        dependencies_json: Set("[]".to_owned()),
        features_json: Set("{}".to_owned()),
        features2_json: Set(None),
        links: Set(None),
        rust_version: Set(None),
        description: Set(None),
        yanked: Set(yanked),
        size_bytes: Set(1024),
        sha256: Set("a".repeat(64)),
        file_name: Set(format!("{crate_name}-{version}.crate")),
        storage_path: Set(format!("cargo/hosted/{crate_name}/{version}.crate")),
        source: Set(1),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    crate_version::Entity::insert(active)
        .exec_with_returning(database)
        .await
        .expect("插入 crate 版本失败")
        .id
}

#[tokio::test]
async fn config_json_exposes_cargo_registry_endpoints() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    // 未配置 public_base_url 时由 Host 头推导对外地址。
    let server = server(state);
    let response = server.get("/api/cargo/hosted/config.json").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["api"], "http://localhost/api/cargo/hosted");
    assert_eq!(
        body["dl"],
        "http://localhost/api/cargo/hosted/api/v1/crates/{crate}/{version}/download"
    );
    assert_eq!(body["auth-required"], false);
}

#[tokio::test]
async fn config_json_honours_public_base_url() {
    let Some((_state, database)) = prepare().await else {
        return;
    };
    let mut config = Config::default();
    config.server.public_base_url = Some("https://cargo.example.com/".to_owned());
    config.database.url = database_url();
    let state = AppState::with_database(config, database);
    let server = server(state);
    let response = server.get("/api/cargo/hosted/config.json").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["api"], "https://cargo.example.com/api/cargo/hosted");
}

#[tokio::test]
async fn index_returns_lines_sorted_for_registry_output() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "hosted", "cfg-if", "1.0.0", false).await;
    seed_version(&database, "hosted", "cfg-if", "0.1.10", false).await;
    seed_version(&database, "hosted", "cfg-if", "0.2.0", true).await;
    let server = server(state);
    let response = server.get("/api/cargo/hosted/cf/g-/cfg-if").await;
    response.assert_status_ok();
    assert!(response.headers().get("etag").is_some());
    assert!(response.headers().get("last-modified").is_some());
    let body = response.text();
    let versions: Vec<String> = body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: Value = serde_json::from_str(line).expect("索引行必须是 JSON");
            value["vers"].as_str().expect("缺少 vers").to_owned()
        })
        .collect();
    assert_eq!(versions, vec!["1.0.0", "0.1.10", "0.2.0"]);
}

#[tokio::test]
async fn index_returns_304_when_etag_matches() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "hosted", "cfg-if", "1.0.0", false).await;
    let server = server(state);
    let first = server.get("/api/cargo/hosted/cf/g-/cfg-if").await;
    first.assert_status_ok();
    let etag = first
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .expect("缺少 ETag")
        .to_owned();
    let second = server
        .get("/api/cargo/hosted/cf/g-/cfg-if")
        .add_header("if-none-match", etag.as_str())
        .await;
    second.assert_status(axum::http::StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn unknown_crate_returns_cargo_error_shape() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/cargo/hosted/cf/g-/cfg-if").await;
    response.assert_status(axum::http::StatusCode::NOT_FOUND);
    let body: Value = response.json();
    assert_eq!(body["errors"][0]["detail"], "crate index 不存在");
}

#[tokio::test]
async fn mismatched_index_path_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/cargo/hosted/cf/g-/cfg").await;
    response.assert_status(axum::http::StatusCode::BAD_REQUEST);
    let body: Value = response.json();
    assert_eq!(
        body["errors"][0]["detail"],
        "Cargo index 路径与 crate 名称不匹配"
    );
}

#[tokio::test]
async fn index_excludes_proxy_cache_versions() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "hosted", "cfg-if", "1.0.0", false).await;
    let id = seed_version(&database, "hosted", "cfg-if", "2.0.0", false).await;
    let active = crate_version::ActiveModel {
        id: Set(id),
        source: Set(4),
        ..Default::default()
    };
    crate_version::Entity::update(active)
        .exec(&database)
        .await
        .expect("更新来源失败");
    let server = server(state);
    let response = server.get("/api/cargo/hosted/cf/g-/cfg-if").await;
    response.assert_status_ok();
    let body = response.text();
    assert_eq!(body.lines().count(), 1);
    assert!(body.contains("1.0.0"));
}
