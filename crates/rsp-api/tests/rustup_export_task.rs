//! rustup 导出任务集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{rustup_package_file, rustup_snapshot};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过 rustup 导出任务集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rustup_export_task_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup 导出任务集成测试：准备 schema 失败");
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
            eprintln!("跳过 rustup 导出任务集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup 导出任务集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-rustup-export-task-it-{}-{seq}",
        std::process::id()
    ));
    let mut config = Config::default();
    config.database.url = url;
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.storage.root = root.clone();
    // 集成测试运行在 tmpfs 上，默认 10 GiB 最小保留空间会直接拒绝导出。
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

async fn seed_snapshot(database: &DatabaseConnection, root: &std::path::Path, version: &str) {
    let now = chrono::Utc::now().fixed_offset();
    let package = format!("rust-package-{version}").into_bytes();
    let package_relative =
        format!("rustup/dist-cache/dist/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, &package).expect("写入包文件失败");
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

/// 轮询任务直到终态，返回任务视图。
async fn wait_task(server: &TestServer, job_id: i64) -> Value {
    for _ in 0..100 {
        let response = server
            .get(&format!("/api/rustup/export-tasks/{job_id}"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        let status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("rustup 导出任务在超时内未结束");
}

#[tokio::test]
async fn create_export_task_rejects_versions_mode_without_versions() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 2 }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_VERSIONS_EMPTY");
}

#[tokio::test]
async fn create_export_task_rejects_small_volume_size() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1, "maxVolumeSizeBytes": 1024 }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_VOLUME_SIZE_TOO_SMALL");
}

#[tokio::test]
async fn export_task_not_found_returns_error() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/export-tasks/9999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_TASK_NOT_FOUND");
}

#[tokio::test]
async fn export_task_download_requires_success() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1 }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("任务 ID");
    assert_eq!(body["data"]["type"], json!(4));

    let finished = wait_task(&server, job_id).await;
    assert_eq!(finished["data"]["status"], json!(3), "导出任务应成功");
    let result: Value =
        serde_json::from_str(finished["data"]["resultJson"].as_str().expect("结果 JSON"))
            .expect("解析结果 JSON 失败");
    assert!(result["fileName"].as_str().is_some());
    assert_eq!(result["snapshotCount"], json!(1));
    assert_eq!(result["artifacts"][0]["kind"], json!(1));

    let downloaded = server
        .get(&format!("/api/rustup/export-tasks/{job_id}/download"))
        .await;
    downloaded.assert_status_ok();
    let bytes = downloaded.as_bytes().to_vec();
    assert!(bytes.len() > 512, "导出的 tar 包过小");

    let file_name = result["fileName"].as_str().expect("文件名");
    let artifact = server
        .get(&format!(
            "/api/rustup/export-tasks/{job_id}/artifacts/{file_name}/download"
        ))
        .await;
    artifact.assert_status_ok();
    assert_eq!(artifact.as_bytes().to_vec(), bytes);
}

#[tokio::test]
async fn export_task_artifact_name_is_validated() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1 }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("任务 ID");
    let finished = wait_task(&server, job_id).await;
    assert_eq!(finished["data"]["status"], json!(3));

    let response = server
        .get(&format!(
            "/api/rustup/export-tasks/{job_id}/artifacts/..%2Fevil/download"
        ))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_FILE_NAME_INVALID");
}
