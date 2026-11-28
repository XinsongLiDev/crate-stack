//! rustup 快照查询与删除集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{
    rustup_channel_pointer, rustup_package_file, rustup_snapshot, rustup_target_matrix,
};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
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
            eprintln!("跳过 rustup snapshot 集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rustup_snapshot_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup snapshot 集成测试：准备 schema 失败");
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
            eprintln!("跳过 rustup snapshot 集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup snapshot 集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-rustup-snapshot-it-{}-{seq}",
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

/// 插入快照、一个包文件与两条矩阵项，返回快照 ID。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
    status: i32,
) -> i64 {
    let now = chrono::Utc::now().fixed_offset();
    let package = b"fake-rust-package";
    let package_relative = format!("rustup/dist-cache/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, package).expect("写入包文件失败");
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
        manifest_path: Set(None),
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
        file_name: Set(format!("rustc-{version}-x86_64.tar.xz")),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/{version}/rustc.tar.xz"
        )),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some("b".repeat(64))),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入包文件失败");
    for (target, component) in [
        ("x86_64-unknown-linux-gnu", "rustc"),
        ("aarch64-unknown-linux-gnu", "cargo"),
    ] {
        rustup_target_matrix::ActiveModel {
            snapshot_id: Set(snapshot.id),
            host_triple: Set("x86_64-unknown-linux-gnu".to_owned()),
            target_triple: Set(target.to_owned()),
            component_name: Set(component.to_owned()),
            component_kind: Set("target".to_owned()),
            available: Set(true),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(database)
        .await
        .expect("插入矩阵项失败");
    }
    snapshot.id
}

/// 绑定 channel 指针，使快照被引用。
async fn seed_pointer(database: &DatabaseConnection, snapshot_id: i64, version: &str) {
    let now = chrono::Utc::now().fixed_offset();
    rustup_channel_pointer::ActiveModel {
        channel: Set("stable".to_owned()),
        version: Set(version.to_owned()),
        snapshot_id: Set(snapshot_id),
        status: Set(4),
        manifest_path: Set(None),
        description: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入 channel 指针失败");
}

#[tokio::test]
async fn list_and_detail_return_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let list = server.get("/api/rustup/snapshots?page=1&size=20").await;
    list.assert_status_ok();
    let body: Value = list.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["hasNext"], json!(false));
    assert_eq!(body["data"]["items"][0]["version"], "1.79.0");
    assert_eq!(body["data"]["items"][0]["releaseStatus"], json!(3));

    let detail = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    detail.assert_status_ok();
    let body: Value = detail.json();
    assert_eq!(body["data"]["id"], json!(snapshot_id));
    assert_eq!(body["data"]["totalFiles"], json!(1));
}

#[tokio::test]
async fn list_filters_by_keyword() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0", 3).await;
    seed_snapshot(&database, &root, "1.80.0", 3).await;
    let server = server(state);
    let response = server
        .get("/api/rustup/snapshots?keyword=1.80&page=1&size=20")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["items"][0]["version"], "1.80.0");
}

#[tokio::test]
async fn detail_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/snapshots/999999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_SNAPSHOT_NOT_FOUND");
}

#[tokio::test]
async fn files_returns_package_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/files"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    let item = &body["data"]["items"][0];
    assert_eq!(item["packageName"], "rustc");
    assert_eq!(item["sizeBytes"], json!(17));
    assert_eq!(item["available"], json!(true));

    let filtered = server
        .get(&format!(
            "/api/rustup/snapshots/{snapshot_id}/files?keyword=cargo"
        ))
        .await;
    filtered.assert_status_ok();
    let body: Value = filtered.json();
    assert_eq!(body["data"]["total"], json!(0));
}

#[tokio::test]
async fn matrix_returns_full_axis_and_filtered_entries() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!(
            "/api/rustup/snapshots/{snapshot_id}/matrix?keyword=cargo"
        ))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["entries"][0]["componentName"], "cargo");
    let targets = body["data"]["targets"].as_array().expect("targets 数组");
    assert_eq!(targets.len(), 2);
    let hosts = body["data"]["hosts"].as_array().expect("hosts 数组");
    assert_eq!(hosts.len(), 1);
}

#[tokio::test]
async fn options_return_sorted_distinct_values() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/options"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["packages"], json!(["rustc"]));
    let components = body["data"]["components"]
        .as_array()
        .expect("components 数组");
    assert_eq!(components[0], "cargo");
    assert_eq!(components[1], "rustc");
}

#[tokio::test]
async fn delete_removes_metadata_and_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let package_path = root.join("rustup/dist-cache/1.79.0/rustc-1.79.0-x86_64.tar.xz");
    assert!(package_path.exists());
    let server = server(state);
    let response = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["snapshotId"], json!(snapshot_id));
    assert_eq!(body["data"]["deletedFiles"], json!(1));
    assert_eq!(body["data"]["deletedBytes"], json!(17));
    assert!(!package_path.exists());

    let detail = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    detail.assert_status_not_found();
}

#[tokio::test]
async fn delete_rejects_referenced_snapshot_without_force() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    seed_pointer(&database, snapshot_id, "1.79.0").await;
    let server = server(state);
    let response = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "SNAPSHOT_IN_USE");

    let forced = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}?force=true"))
        .await;
    forced.assert_status_ok();
    let body: Value = forced.json();
    assert_eq!(body["data"]["deletedFiles"], json!(1));
}

#[tokio::test]
async fn delete_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.delete("/api/rustup/snapshots/999999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "SNAPSHOT_NOT_FOUND");
}
