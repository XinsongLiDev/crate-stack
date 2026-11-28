//! Cargo 仓库离线包导入导出与异步导出任务集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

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
            eprintln!("跳过 Cargo 仓库导入导出集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_bundle_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 Cargo 仓库导入导出集成测试：准备 schema 失败");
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
            eprintln!("跳过 Cargo 仓库导入导出集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 Cargo 仓库导入导出集成测试：迁移失败");
        return None;
    }
    let storage_root =
        std::env::temp_dir().join(format!("rsp-bundle-it-{}-{}", std::process::id(), seq));
    if std::fs::create_dir_all(&storage_root).is_err() {
        eprintln!("跳过 Cargo 仓库导入导出集成测试：创建存储目录失败");
        return None;
    }
    let mut config = Config::default();
    config.database.url = url;
    config.storage.root = storage_root.clone();
    // 集成测试运行在 tmpfs 上，默认 10 GiB 最小保留空间会直接拒绝导出。
    config.export_capacity.min_free_bytes = 0;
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

/// 在存储根目录下写入 crate 文件并返回（相对路径, 大小, SHA-256）。
async fn write_crate(
    state: &AppState,
    registry: &str,
    name: &str,
    version: &str,
) -> (String, i64, String) {
    let bytes = crate_archive(name, version);
    let relative = format!("cargo/{registry}/{name}/{version}/{name}-{version}.crate");
    let storage = state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入 crate 失败");
    (relative, stored.size as i64, stored.sha256)
}

async fn seed_version(
    database: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    version: &str,
    storage_path: &str,
    size_bytes: i64,
    sha256: &str,
) {
    let now = chrono::Utc::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set(registry.to_owned()),
        crate_name: sea_orm::Set(crate_name.to_owned()),
        crate_display_name: sea_orm::Set(Some(crate_name.to_owned())),
        crate_version: sea_orm::Set(version.to_owned()),
        semver_key: sea_orm::Set(Some(version.to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(None),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(size_bytes),
        sha256: sea_orm::Set(sha256.to_owned()),
        file_name: sea_orm::Set(format!("{crate_name}-{version}.crate")),
        storage_path: sea_orm::Set(storage_path.to_owned()),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(database)
    .await
    .expect("插入版本失败");
}

async fn seed_demo(state: &AppState, database: &DatabaseConnection) {
    let (path, size, sha) = write_crate(state, "hosted", "demo", "0.1.0").await;
    seed_version(database, "hosted", "demo", "0.1.0", &path, size, &sha).await;
}

#[tokio::test]
async fn export_then_import_roundtrip() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/cargo-repositories/hosted/export").await;
    exported.assert_status_ok();
    let content_type = exported
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(content_type, "application/octet-stream");
    let bytes = exported.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出结果必须是 zip 包");

    // 导入到同名仓库：版本已存在且摘要一致，应计入 skipped。
    let form =
        MultipartForm::new().add_part("file", Part::bytes(bytes.clone()).file_name("bundle.zip"));
    let imported = server
        .post("/api/cargo-repositories/hosted/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 0);
    assert_eq!(body["data"]["skipped"], 1);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["completeness"]["checkedVersions"], 1);

    // 导入到另一个仓库：应真正写入并登记版本。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.zip"));
    let imported = server
        .post("/api/cargo-repositories/backup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2);
}

#[tokio::test]
async fn pack_then_import_registers_crates() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("beta", "0.2.0")).file_name("beta-0.2.0.crate"),
        );
    let packed = server
        .post("/api/cargo-repositories/packed/bundles/pack")
        .multipart(form)
        .await;
    packed.assert_status_ok();
    let bytes = packed.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "打包结果必须是 zip 包");

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("packed.zip"));
    let imported = server
        .post("/api/cargo-repositories/packed/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 2);
    assert_eq!(body["data"]["conflicts"], 0);
}

#[tokio::test]
async fn export_task_creates_and_downloads_bundle() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let database = state.require_database().expect("数据库未初始化").clone();
    seed_demo(&state, &database).await;
    let server = server(state);

    let created = server
        .post("/api/cargo-repositories/export-tasks")
        .json(&json!({ "registryCode": "hosted" }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["type"], 8);
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let mut status = 0;
    let mut result: Value = Value::Null;
    for _ in 0..100 {
        let fetched = server
            .get(&format!("/api/cargo-repositories/export-tasks/{job_id}"))
            .await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            result = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "导出任务未成功: {result}");

    let downloaded = server
        .get(&format!(
            "/api/cargo-repositories/export-tasks/{job_id}/download"
        ))
        .await;
    downloaded.assert_status_ok();
    let bytes = downloaded.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出任务下载结果必须是 zip 包");

    let result_json = result["resultJson"].as_str().expect("缺少任务结果");
    let parsed: Value = serde_json::from_str(result_json).expect("任务结果不是合法 JSON");
    let artifacts = parsed["artifacts"].as_array().expect("缺少制品列表");
    assert_eq!(artifacts.len(), 1);
    let file_name = artifacts[0]["fileName"].as_str().expect("缺少制品文件名");
    let artifact = server
        .get(&format!(
            "/api/cargo-repositories/export-tasks/{job_id}/artifacts/{file_name}/download"
        ))
        .await;
    artifact.assert_status_ok();
    assert_eq!(&artifact.as_bytes()[..2], b"PK");
    let etag = artifact
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "ETag 必须带引号: {etag}"
    );
}

#[tokio::test]
async fn import_without_file_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_text("note", "empty");
    let response = server
        .post("/api/cargo-repositories/hosted/import")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "UPLOAD_FILE_EMPTY");
}

#[tokio::test]
async fn pack_rejects_non_crate_file() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_part(
        "files",
        Part::bytes(b"not a crate".to_vec()).file_name("readme.txt"),
    );
    let response = server
        .post("/api/cargo-repositories/hosted/bundles/pack")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "CARGO_REPOSITORY_PACK_FILE_INVALID");
}
