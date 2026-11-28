//! 仓库级离线包导入导出集成测试（`/api/repositories/{kind}/export|import`）。
//!
//! 需要本地 PostgreSQL（同 cargo_repository.rs）。数据库不可用时跳过。

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use axum_test::multipart::{MultipartForm, Part};
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::crate_version;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait, PaginatorTrait,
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
            eprintln!("跳过仓库级离线包集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_repo_bundle_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过仓库级离线包集成测试：准备 schema 失败");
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
            eprintln!("跳过仓库级离线包集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过仓库级离线包集成测试：迁移失败");
        return None;
    }
    let storage_root =
        std::env::temp_dir().join(format!("rsp-repo-bundle-it-{}-{}", std::process::id(), seq));
    if std::fs::create_dir_all(&storage_root).is_err() {
        eprintln!("跳过仓库级离线包集成测试：创建存储目录失败");
        return None;
    }
    let mut config = Config::default();
    config.database.url = url;
    config.storage.root = storage_root.clone();
    let state = AppState::with_database(config, database.clone());
    Some((state, database, storage_root))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 构造一个合法的 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n"
    );
    let mut tar_bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_bytes);
        let mut header = tar::Header::new_gnu();
        header.set_size(manifest.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(
                &mut header,
                format!("{name}-{version}/Cargo.toml"),
                manifest.as_bytes(),
            )
            .expect("写入 tar 失败");
        builder.finish().expect("结束 tar 失败");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("写入 gzip 失败");
    encoder.finish().expect("结束 gzip 失败")
}

/// 写入 crate 文件并登记版本，返回导出所需的相对路径。
async fn seed_demo(state: &AppState, database: &DatabaseConnection) {
    let bytes = crate_archive("demo", "0.1.0");
    let relative = "cargo/hosted/demo/0.1.0/demo-0.1.0.crate".to_owned();
    let storage = state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入 crate 失败");

    let now = chrono::Utc::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set("demo".to_owned()),
        crate_display_name: sea_orm::Set(Some("demo".to_owned())),
        crate_version: sea_orm::Set("0.1.0".to_owned()),
        semver_key: sea_orm::Set(Some("0.1.0".to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(None),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(stored.size as i64),
        sha256: sea_orm::Set(stored.sha256.clone()),
        file_name: sea_orm::Set("demo-0.1.0.crate".to_owned()),
        storage_path: sea_orm::Set(relative),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(database)
    .await
    .expect("插入版本失败");
}

/// 写入 dist manifest 与包文件，并插入快照与包文件记录。
async fn seed_rustup_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
) {
    use rsp_infra::entity::rustup_package_file;
    use rsp_infra::entity::rustup_snapshot;
    use sea_orm::{ActiveModelTrait, Set};
    use sha2::{Digest, Sha256};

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
    let mut hasher = Sha256::new();
    hasher.update(&package);
    let package_sha = hex::encode(hasher.finalize());
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-07-25".to_owned())),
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
        sha256: Set(Some(package_sha)),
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

/// 清空快照与包文件，模拟空库导入。
async fn clear_rustup_snapshots(database: &DatabaseConnection) {
    use rsp_infra::entity::rustup_package_file;
    use rsp_infra::entity::rustup_snapshot;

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
async fn export_and_import_through_repository_kind() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/repositories/cargo/export").await;
    exported.assert_status_ok();
    let bytes = exported.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出结果必须是 zip 包");

    // 导入到新仓库，仓库编码由查询参数指定。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.zip"));
    let imported = server
        .post("/api/repositories/1/import?registryCode=backup")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["repositoryKind"], 1);
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["snapshots"], 0);
    assert_eq!(body["data"]["completeness"]["registryCode"], "backup");

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2);
}

#[tokio::test]
async fn rustup_export_without_snapshots_reports_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let exported = server.get("/api/repositories/rustup/export").await;
    exported.assert_status_bad_request();
    let body: Value = exported.json();
    assert_eq!(body["code"], "RUSTUP_EXPORT_SNAPSHOTS_EMPTY");
}

#[tokio::test]
async fn rustup_export_and_import_through_repository_kind() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_rustup_snapshot(&database, &root, "1.80.0").await;
    let server = server(Arc::clone(&state));

    let exported = server.get("/api/repositories/rustup/export").await;
    exported.assert_status_ok();
    let bytes = exported.as_bytes().to_vec();
    assert!(bytes.len() > 512, "导出的 rustup 包过小");

    clear_rustup_snapshots(&database).await;

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.tar"));
    let imported = server
        .post("/api/repositories/2/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["repositoryKind"], 2);
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["snapshots"], 1);
    assert!(body["data"].get("completeness").is_none());

    let rows = rsp_infra::entity::rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.80.0");
}

#[tokio::test]
async fn empty_import_file_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let form = MultipartForm::new().add_part("file", Part::bytes(Vec::new()));
    let imported = server
        .post("/api/repositories/cargo/import")
        .multipart(form)
        .await;
    imported.assert_status_bad_request();
    let body: Value = imported.json();
    assert_eq!(body["code"], "REPOSITORY_IMPORT_FILE_EMPTY");
    assert_eq!(body["message"], "仓库导入包不能为空");
}

#[tokio::test]
async fn unknown_repository_kind_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let exported = server.get("/api/repositories/unknown/export").await;
    exported.assert_status_bad_request();
    let body: Value = exported.json();
    assert_eq!(body["code"], "VALIDATION_FAILED");
}
