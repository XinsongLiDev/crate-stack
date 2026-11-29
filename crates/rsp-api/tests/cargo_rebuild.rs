//! Cargo sparse index 重建集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum_test::TestServer;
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
            eprintln!("跳过 Cargo 重建集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_rebuild_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 Cargo 重建集成测试：准备 schema 失败");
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
            eprintln!("跳过 Cargo 重建集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 Cargo 重建集成测试：迁移失败");
        return None;
    }
    let storage_root =
        std::env::temp_dir().join(format!("rsp-rebuild-it-{}-{}", std::process::id(), seq));
    if std::fs::create_dir_all(&storage_root).is_err() {
        eprintln!("跳过 Cargo 重建集成测试：创建存储目录失败");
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
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n\n[dependencies]\nserde = \"1.0\"\n"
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

/// 在存储根目录下写入一个 crate 文件，返回相对路径。
fn write_crate(root: &Path, relative_dir: &str, name: &str, version: &str) -> String {
    let dir = root.join(relative_dir);
    std::fs::create_dir_all(&dir).expect("创建目录失败");
    let file_name = format!("{name}-{version}.crate");
    std::fs::write(dir.join(&file_name), crate_archive(name, version)).expect("写入 crate 失败");
    format!("{relative_dir}/{file_name}")
}

async fn seed_version(
    database: &DatabaseConnection,
    crate_name: &str,
    version: &str,
    storage_path: &str,
) {
    let now = chrono::Utc::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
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
        size_bytes: sea_orm::Set(1024),
        sha256: sea_orm::Set("a".repeat(64)),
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

#[tokio::test]
async fn rebuild_registers_disk_crate_and_writes_index_file() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    write_crate(&root, "cargo/hosted/hosted/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["registryCode"], "hosted");
    assert_eq!(body["data"]["crateCount"], 1);
    assert_eq!(body["data"]["versionCount"], 1);
    assert_eq!(body["data"]["indexRoot"], "cargo/index/hosted");
    assert_eq!(body["data"]["scannedFileCount"], 1);
    assert_eq!(body["data"]["registeredVersionCount"], 1);
    assert_eq!(body["data"]["prunedVersionCount"], 0);

    let index_file = root.join("cargo/index/hosted/de/mo/demo");
    let content = std::fs::read_to_string(&index_file).expect("索引文件不存在");
    assert!(content.ends_with("\n"), "索引行必须以换行结尾");
    let line: Value = serde_json::from_str(content.trim()).expect("索引行不是合法 JSON");
    assert_eq!(line["name"], "demo");
    assert_eq!(line["vers"], "0.1.0");
    assert_eq!(line["deps"][0]["name"], "serde");

    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 1);

    let served = server.get("/api/cargo/hosted/de/mo/demo").await;
    served.assert_status_ok();
    assert!(served.text().contains("\"vers\":\"0.1.0\""));
}

#[tokio::test]
async fn rebuild_prunes_version_without_file() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_version(
        &database,
        "ghost",
        "1.0.0",
        "cargo/hosted/hosted/ghost/1.0.0/ghost-1.0.0.crate",
    )
    .await;
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["validatedVersionCount"], 1);
    assert_eq!(body["data"]["invalidVersionCount"], 1);
    assert_eq!(body["data"]["prunedVersionCount"], 1);
    assert_eq!(body["data"]["versionCount"], 0);

    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn rebuild_ignores_files_outside_registry_scan_roots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    // 扫描根固定为 cargo/{registry}/uploads、cargo/hosted/{registry}、
    // cargo/mirror/{registry}、cargo/proxy-cache/{registry}/crates 与 imports，
    // 与 Java CargoCrateDiskCatalogService.cargoCrateScanRoots 完全一致；
    // cargo/hosted/acme 不在 hosted 的扫描根内，因此既不计入 scanned 也不计入 skipped。
    write_crate(&root, "cargo/hosted/acme/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFileCount"], 0);
    assert_eq!(body["data"]["skippedFileCount"], 0);
    assert_eq!(body["data"]["registeredVersionCount"], 0);
    assert_eq!(body["data"]["crateCount"], 0);
}

#[tokio::test]
async fn rebuild_scans_files_under_registry_roots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    write_crate(&root, "cargo/hosted/hosted/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFileCount"], 1);
    assert_eq!(body["data"]["skippedFileCount"], 0);
    assert_eq!(body["data"]["registeredVersionCount"], 1);
    assert_eq!(body["data"]["crateCount"], 1);
}

#[tokio::test]
async fn rebuild_rejects_invalid_registry_code() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    // axum-test 在构造请求时校验 URI，空格必须百分号编码才能到达 handler。
    let response = server
        .post("/api/cargo/Bad%20Registry/indexes/rebuild")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "CARGO_REGISTRY_INVALID");
}

#[tokio::test]
async fn rebuild_returns_empty_index_for_unknown_registry() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let response = server.post("/api/cargo/empty/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["crateCount"], 0);
    assert_eq!(body["data"]["versionCount"], 0);
    assert_eq!(body["data"]["indexRoot"], "cargo/index/empty");
    assert!(
        root.join("cargo/index/empty").is_dir(),
        "空 registry 也必须建目录"
    );
}
