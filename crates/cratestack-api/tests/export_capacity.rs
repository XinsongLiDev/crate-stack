//! 导出容量保护集成测试。
//!
//! 覆盖两个拒绝路径：可用空间不足（`EXPORT_CAPACITY_INSUFFICIENT`）与并发导出占满许可
//! （`EXPORT_CAPACITY_BUSY`）。需要本地 PostgreSQL，数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use cratestack_infra::entity::{rustup_package_file, rustup_snapshot};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过导出容量集成测试", "cratestack_export_capacity_it"),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 写入可导出的快照与包文件，保证导出计划非空。
async fn seed_snapshot(database: &DatabaseConnection, root: &std::path::Path, version: &str) {
    let now = cratestack_common::time::now().fixed_offset();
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
    config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
    config.storage.root = root.clone();
    config.export_capacity.min_free_bytes = i64::MAX / 2;
    let state = AppState::with_database(config, database.clone());
    let response = server(state)
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(response.status_code(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "40903");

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
        .await
        .expect("首次申请容量租约应成功");
    let response = server(Arc::clone(&state))
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(response.status_code(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "40902");

    drop(lease);
    let retried = server(Arc::clone(&state))
        .get("/api/rustup-repositories/rustup/export")
        .await;
    assert_eq!(retried.status_code(), 200);

    let _ = std::fs::remove_dir_all(&root);
}
