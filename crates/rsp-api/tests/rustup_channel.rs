//! rustup channel 指针集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{rustup_channel_pointer, rustup_package_file, rustup_snapshot};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
    Set,
};
use serde_json::{Value, json};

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
            eprintln!("跳过 rustup channel 集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rustup_channel_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup channel 集成测试：准备 schema 失败");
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
            eprintln!("跳过 rustup channel 集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup channel 集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-rustup-channel-it-{}-{seq}",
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

/// 最小 channel manifest，含一个 xz 下载地址。
fn manifest_text() -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str("xz_hash = \"");
    text.push_str(&"a".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text
}

/// 写入 manifest 与包文件，返回 manifest 相对路径。
fn write_snapshot_files(root: &std::path::Path, body: &str, package: &[u8]) -> (String, String) {
    let manifest_relative = "rustup/dist-cache/2024-06-13/channel-rust-stable.toml".to_owned();
    let package_relative =
        "rustup/dist-cache/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned();
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, body).expect("写入 manifest 失败");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, package).expect("写入包文件失败");
    (manifest_relative, package_relative)
}

/// 插入快照与一个可用包文件。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    status: i32,
    package_status: i32,
    version: &str,
) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let body = manifest_text();
    let package = b"fake-rust-package";
    let (manifest_relative, package_relative) = write_snapshot_files(root, &body, package);
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        status: Set(status),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(1),
        downloaded_files: Set(1),
        failed_files: Set(0),
        total_bytes: Set(package.len() as i64),
        downloaded_bytes: Set(package.len() as i64),
        manifest_path: Set(Some(manifest_relative)),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入快照失败");
    rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned()),
        upstream_url: Set("https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned()),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(package)))),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(package_status),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入包文件失败");
    snapshot.id
}

#[tokio::test]
async fn promote_snapshot_creates_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let server = server(state);
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "description": "首次提升" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["channel"], "stable");
    assert_eq!(body["data"]["snapshotId"], json!(snapshot_id));
    assert_eq!(body["data"]["status"], json!(4));
    assert_eq!(body["data"]["description"], "首次提升");

    let list = server.get("/api/rustup/channels").await;
    list.assert_status_ok();
    let body: Value = list.json();
    assert_eq!(body["data"].as_array().expect("数组").len(), 1);

    let page = server.get("/api/rustup/channels/page?page=1&size=20").await;
    page.assert_status_ok();
    let body: Value = page.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["hasNext"], json!(false));
}

#[tokio::test]
async fn promote_rejects_unsupported_channel() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "nightly-x86" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_CHANNEL_INVALID");
}

#[tokio::test]
async fn promote_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/rustup/channels/9999/promote")
        .json(&json!({ "channel": "beta" }))
        .await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_SNAPSHOT_NOT_FOUND");
}

#[tokio::test]
async fn promote_rejects_incomplete_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 1, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_SNAPSHOT_INCOMPLETE");
}

#[tokio::test]
async fn promote_rejects_failed_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 4, 3, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_SNAPSHOT_NOT_READY");
}

#[tokio::test]
async fn promoting_second_snapshot_replaces_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let first = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let second = seed_snapshot(&database, &root, 3, 3, "1.80.0").await;
    let server = server(state.clone());
    let response = server
        .post(&format!("/api/rustup/channels/{first}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
    let response = server
        .post(&format!("/api/rustup/channels/{second}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["version"], "1.80.0");

    let pointers = rustup_channel_pointer::Entity::find()
        .all(&database)
        .await
        .expect("查询指针失败");
    assert_eq!(pointers.len(), 1);
    assert_eq!(pointers[0].snapshot_id, second);

    let first_snapshot = rustup_snapshot::Entity::find_by_id(first)
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照存在");
    assert_eq!(first_snapshot.promoted_channel, None);
    assert_eq!(first_snapshot.release_status, Some(3));
}

#[tokio::test]
async fn promote_requires_admin_token_when_enabled() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let mut config = (*state.config()).clone();
    config.admin.auth.enabled = true;
    config.admin.auth.token = "s3cret".to_owned();
    let state = AppState::with_database(config, database);
    let server = server(state);
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_unauthorized();
    let body: Value = response.json();
    assert_eq!(body["code"], "ADMIN_UNAUTHORIZED");

    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .add_header("authorization", "Bearer s3cret")
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
}
