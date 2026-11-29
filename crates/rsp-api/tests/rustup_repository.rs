//! rustup 仓库离线包（导出 / 导入 / 多卷上传会话）集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use axum_test::multipart::{MultipartForm, Part};
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{rustup_package_file, rustup_snapshot};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
    Set,
};
use serde_json::{Value, json};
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
            eprintln!("跳过 rustup 仓库离线包集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rustup_repository_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup 仓库离线包集成测试：准备 schema 失败");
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
            eprintln!("跳过 rustup 仓库离线包集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup 仓库离线包集成测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!(
        "rsp-rustup-repository-it-{}-{seq}",
        std::process::id()
    ));
    let mut config = Config::default();
    config.database.url = url;
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.server.public_base_url = Some("https://mirror.example.com".to_owned());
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

/// 写入包文件与 dist manifest，并插入快照与包文件记录，返回快照 ID。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
) -> i64 {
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
    snapshot.id
}

/// 清空快照与包文件，模拟空库导入。
async fn clear_snapshots(database: &DatabaseConnection) {
    rustup_package_file::Entity::delete_many()
        .exec(database)
        .await
        .expect("清理包文件失败");
    rustup_snapshot::Entity::delete_many()
        .exec(database)
        .await
        .expect("清理快照失败");
}

#[tokio::test]
async fn export_rejects_unknown_repository_code() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup-repositories/cargo/export").await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_REPOSITORY_CODE_INVALID");
}

#[tokio::test]
async fn export_without_snapshots_reports_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup-repositories/rustup/export").await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_SNAPSHOTS_EMPTY");
}

#[tokio::test]
async fn export_and_import_single_bundle_round_trip() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    assert!(bundle.len() > 512, "导出的 tar 包过小");

    clear_snapshots(&database).await;

    let form = MultipartForm::new().add_part("file", Part::bytes(bundle).file_name("bundle.tar"));
    let imported = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.79.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.79.0");
    assert_eq!(
        rows[0].manifest_path.as_deref(),
        Some("rustup/dist-cache/dist/channel-rust-1.79.0.toml")
    );
    assert_eq!(rows[0].downloaded_files, 1);
}

#[tokio::test]
async fn import_multi_volume_requires_volumes() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_part(
        "manifest",
        Part::bytes(b"{\"format\":\"x\"}".to_vec()).file_name("manifest.json"),
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_REPOSITORY_V2_VOLUMES_EMPTY");
}

#[tokio::test]
async fn download_export_file_rejects_unsafe_name() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .get("/api/rustup-repositories/rustup/exports/bad..name.tar")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_FILE_NAME_INVALID");
}
#[tokio::test]
async fn multi_volume_export_and_upload_session_round_trip() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.80.0").await;
    let server = server(Arc::clone(&state));
    let exported = server
        .get("/api/rustup-repositories/rustup/export-multivolume")
        .await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["totalVolumes"], json!(1));
    let manifest_name = body["data"]["manifestFileName"]
        .as_str()
        .expect("清单文件名")
        .to_owned();
    let volume_name = body["data"]["volumeFileNames"][0]
        .as_str()
        .expect("分卷文件名")
        .to_owned();

    let manifest_response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{manifest_name}"
        ))
        .await;
    manifest_response.assert_status_ok();
    let manifest: Value =
        serde_json::from_slice(manifest_response.as_bytes()).expect("解析多卷清单失败");
    assert_eq!(manifest["totalVolumes"], json!(1));

    let volume_response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{volume_name}"
        ))
        .await;
    volume_response.assert_status_ok();
    let volume = volume_response.as_bytes().to_vec();

    let created = server
        .post("/api/rustup-repositories/rustup/import-multivolume-sessions")
        .json(&json!({ "manifest": manifest }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["code"], "OK");
    let upload_id = body["data"]["uploadId"]
        .as_str()
        .expect("上传会话 ID")
        .to_owned();
    assert_eq!(body["data"]["uploadedVolumes"], json!([]));

    let form =
        MultipartForm::new().add_part("file", Part::bytes(volume).file_name(volume_name.clone()));
    let uploaded = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0"
        ))
        .multipart(form)
        .await;
    uploaded.assert_status_ok();
    let body: Value = uploaded.json();
    assert_eq!(body["data"]["uploadedVolumes"], json!([0]));

    clear_snapshots(&database).await;

    let completed = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/complete"
        ))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.80.0");

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.80.0");

    let missing = server
        .get(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}"
        ))
        .await;
    // Java ErrorCode.RUSTUP_UPLOAD_NOT_FOUND 为 404，会话在 complete 后已清理。
    missing.assert_status_not_found();
    let body: Value = missing.json();
    assert_eq!(body["code"], "RUSTUP_UPLOAD_NOT_FOUND");
}
