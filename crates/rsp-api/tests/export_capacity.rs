//! 导出容量保护集成测试。
//!
//! 覆盖两个拒绝路径：可用空间不足（`EXPORT_CAPACITY_INSUFFICIENT`）与并发导出占满许可
//! （`EXPORT_CAPACITY_BUSY`）。需要本地 PostgreSQL，数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{rustup_package_file, rustup_snapshot};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
            eprintln!("跳过导出容量集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_export_capacity_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过导出容量集成测试：准备 schema 失败");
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
            eprintln!("跳过导出容量集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过导出容量集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-export-capacity-it-{}-{seq}",
        std::process::id()
    ));
    let mut config = Config::default();
    config.database.url = url;
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.storage.root = root.clone();
    // 集成测试运行在 tmpfs 上，默认 10 GiB 最小保留空间会直接拒绝所有导出。
    config.export_capacity.min_free_bytes = 0;
    let state = AppState::with_database(config, database.clone());
    Some((state, database, root))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 写入可导出的快照与包文件，保证导出计划非空。
async fn seed_snapshot(database: &DatabaseConnection, root: &std::path::Path, version: &str) {
    let now = chrono::Utc::now().fixed_offset();
    let package = format!("rust-package-{version}").into_bytes();
    let package_relative =
        format!("rustup/dist-cache/dist/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, &package).expect("写入包文件失败");
    let manifest_relative = format!("rustup/dist-cache/dist/channel-rust-{version}.toml");
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("清单目录")).expect("创建清单目录失败");
    std::fs::write(&manifest_path, format!("manifest-{version}")).expect("写入清单失败");
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        status: Set(3),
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
        file_name: Set(format!("rustc-{version}-x86_64.tar.xz")),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/{version}/rustc-{version}-x86_64.tar.xz"
        )),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some(sha256_hex(&package))),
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
}

#[tokio::test]
async fn export_rejects_insufficient_disk_space() {
    let Some((_state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.81.0").await;

    // 用同一份配置重建状态，只把最小保留空间调到不可能满足的大小。
    let mut config = Config::default();
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.storage.root = root.clone();
    config.export_capacity.min_free_bytes = i64::MAX / 2;
    let state = AppState::with_database(config, database.clone());
    let response = server(state)
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(response.status_code(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "EXPORT_CAPACITY_INSUFFICIENT");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn export_rejects_when_concurrency_limit_is_reached() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.82.0").await;

    // 默认 `max_concurrent_jobs = 1`：先占住唯一许可，再发起导出。
    let export_dir = root.join("exports");
    let lease = state
        .export_capacity()
        .acquire(&export_dir, 1)
        .expect("首次申请容量租约应成功");
    let response = server(Arc::clone(&state))
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(response.status_code(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "EXPORT_CAPACITY_BUSY");

    drop(lease);
    let retried = server(Arc::clone(&state))
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(retried.status_code(), 200);

    let _ = std::fs::remove_dir_all(&root);
}
