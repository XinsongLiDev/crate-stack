//! 本地扫描 rustup 分支集成测试。
//!
//! 覆盖收件箱 rustup 单文件导入、manifest 快照重建与 channel 指针恢复、
//! 正式存储对账三条链路。需要本地 PostgreSQL，数据库不可用时跳过。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::{Config, DeploymentMode};
use rsp_infra::entity::artifact::{Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::rustup_channel_pointer::{Column as PointerColumn, Entity as PointerEntity};
use rsp_infra::entity::rustup_package_file::{Column as FileColumn, Entity as FileEntity};
use rsp_infra::entity::rustup_snapshot::{Column as SnapshotColumn, Entity as SnapshotEntity};
use rsp_infra::entity::rustup_target_matrix::{Column as MatrixColumn, Entity as MatrixEntity};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
    EntityTrait, PaginatorTrait, QueryFilter, Set,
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
            eprintln!("跳过 rustup 本地扫描集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_scan_rustup_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 rustup 本地扫描集成测试：准备 schema 失败");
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
            eprintln!("跳过 rustup 本地扫描集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 rustup 本地扫描集成测试：迁移失败");
        return None;
    }
    let storage_root =
        std::env::temp_dir().join(format!("rsp-scan-rustup-it-{}-{}", std::process::id(), seq));
    if std::fs::create_dir_all(storage_root.join("cargo")).is_err() {
        eprintln!("跳过 rustup 本地扫描集成测试：创建存储目录失败");
        return None;
    }
    let mut config = Config::default();
    config.database.url = url;
    config.storage.root = storage_root.clone();
    config.deployment.mode = DeploymentMode::Mixed;
    config.local_scan.stable_quiet_period_ms = 0;
    config.export_capacity.min_free_bytes = 0;
    let state = AppState::with_database(config, database.clone());
    Some((state, database, storage_root))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

fn inbox_root(state: &AppState) -> PathBuf {
    state
        .config()
        .local_scan
        .effective_import_inbox_root(&state.storage().root().to_path_buf())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

const PACKAGE_NAME: &str = "rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";

/// 生成指向本地包文件的 manifest 文本。
fn manifest_text(package_sha256: &str, package_size: usize) -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str(&format!(
        "xz_url = \"https://static.rust-lang.org/dist/2024-06-13/{PACKAGE_NAME}\"\n"
    ));
    text.push_str(&format!("xz_hash = \"{package_sha256}\"\n"));
    text.push_str(&format!("xz_size = {package_size}\n"));
    text
}

/// 在 dist-cache 写入 manifest 与包文件，返回包文件字节与 sha256。
fn write_manifest_snapshot(root: &std::path::Path) -> (Vec<u8>, String) {
    let package = b"fake-rust-package-bytes".to_vec();
    let sha = sha256_hex(&package);
    let body = manifest_text(&sha, package.len());
    let manifest_path = root.join("rustup/dist-cache/2024-06-13/channel-rust-stable.toml");
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, body).expect("写入 manifest 失败");
    let package_path = root.join("rustup/dist-cache/2024-06-13").join(PACKAGE_NAME);
    std::fs::write(&package_path, &package).expect("写入包文件失败");
    (package, sha)
}

#[tokio::test]
async fn import_inbox_imports_rustup_file() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let files_dir = inbox_root(&state).join("rustup-files");
    std::fs::create_dir_all(&files_dir).expect("创建收件箱目录失败");
    let file = files_dir.join(PACKAGE_NAME);
    std::fs::write(&file, b"rustup-payload").expect("写入 rustup 文件失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 1, "{body}");
    assert_eq!(body["data"]["moved"], 1);
    assert!(!file.exists(), "已导入文件应被归档");

    let artifacts = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(2))
        .all(&database)
        .await
        .expect("查询制品失败");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].file_name, PACKAGE_NAME);
    assert!(artifacts[0].storage_path.starts_with("rustup/uploads/"));
}

#[tokio::test]
async fn storage_reconcile_creates_snapshot_and_promotes_channel() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    write_manifest_snapshot(&root);
    let server = server(Arc::clone(&state));

    // 与 Java 一致：从本地 manifest 重建快照只发生在存储对账流程，元数据重建只刷新已有记录。
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "{body}");
    assert!(body["data"]["imported"].as_i64().unwrap_or(0) > 0, "{body}");

    let snapshots = SnapshotEntity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(snapshots.len(), 1);
    let snapshot = &snapshots[0];
    assert_eq!(snapshot.version, "1.79.0");
    assert_eq!(snapshot.channel, "stable");
    assert_eq!(snapshot.total_files, 1);
    assert_eq!(snapshot.downloaded_files, 1);
    assert_eq!(snapshot.status, 3);
    assert!(snapshot.manifest_path.is_some());

    let files = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 3);
    assert!(files[0].storage_path.is_some());

    let matrix = MatrixEntity::find()
        .filter(MatrixColumn::SnapshotId.eq(snapshot.id))
        .count(&database)
        .await
        .expect("统计矩阵失败");
    assert!(matrix >= 1);

    let pointer = PointerEntity::find()
        .filter(PointerColumn::Channel.eq("stable"))
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("未恢复 channel 指针");
    assert_eq!(pointer.version, "1.79.0");
    assert_eq!(pointer.status, 4);
}

#[tokio::test]
async fn storage_reconcile_relinks_package_file_and_registers_artifact() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let (package, sha) = write_manifest_snapshot(&root);
    let now = chrono::Utc::now().fixed_offset();
    let snapshot = rsp_infra::entity::rustup_snapshot::ActiveModel {
        requested_version: Set(Some("1.79.0".to_owned())),
        version: Set("1.79.0".to_owned()),
        version_key: Set(Some("1.79.0".to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        // 不能用 RUNNING(2)：统计刷新按 Java 语义会跳过运行中的快照。
        status: Set(1),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(0),
        downloaded_files: Set(0),
        failed_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        manifest_path: Set(Some(
            "rustup/dist-cache/2024-06-13/channel-rust-stable.toml".to_owned(),
        )),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照失败");
    FileEntity::insert(rsp_infra::entity::rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set(PACKAGE_NAME.to_owned()),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/2024-06-13/{PACKAGE_NAME}"
        )),
        storage_path: Set(None),
        sha256: Set(Some(sha)),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(1),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec(&database)
    .await
    .expect("插入包文件失败");

    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "{body}");

    let files = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 3, "包文件应被关联为已下载");
    assert_eq!(
        files[0].storage_path.as_deref(),
        Some("rustup/dist-cache/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
    );

    let artifacts = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(2))
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 1, "应补登记直接拷贝的 rustup 文件");

    let refreshed = SnapshotEntity::find()
        .filter(SnapshotColumn::Id.eq(snapshot.id))
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照不存在");
    assert_eq!(refreshed.downloaded_files, 1);
    assert_eq!(refreshed.status, 3);
}
