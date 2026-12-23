//! SQLite 后端集成测试。
//!
//! 不依赖 PostgreSQL：每个用例在临时目录创建独立 SQLite 文件，执行 migrations/sqlite/ 下的
//! 迁移后启动完整路由。覆盖健康检查、仓库读写、仪表盘聚合、Cargo 检索计数与 rustup channel
//! 提升（`FOR UPDATE` 的降级路径）。docs/architecture/database.md 要求本文件存在。

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use axum_test::multipart::{MultipartForm, Part};
use cratestack_api::AppState;
use cratestack_config::{Config, DeploymentMode};
use cratestack_infra::entity::{
    artifact, crate_version, repository, rustup_package_file, rustup_snapshot,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

/// 测试文件序号，保证并行测试各用独立 SQLite 文件。
static FILE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// SQLite 连接池上限：文档建议 4 到 8。
const SQLITE_MAX_CONNECTIONS: u32 = 4;

/// 准备独立 SQLite 数据库与独立存储根目录。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let seq = FILE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("cratestack-sqlite-api-it-{}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(&directory) {
        return cratestack_infra::testing::skip(format!(
            "跳过 SQLite 后端集成测试：创建临时目录失败（{error}）"
        ));
    }
    let database_path = directory.join(format!("cratestack-{seq}.db"));
    let storage_root = directory.join(format!("storage-{seq}"));

    let mut config = Config::default();
    config.database.url = format!("sqlite://{}", database_path.display());
    config.database.max_connections = SQLITE_MAX_CONNECTIONS;
    config.deployment.mode = DeploymentMode::Mixed;
    config.server.public_base_url = Some("https://mirror.example.com".to_owned());
    config.storage.root = storage_root.clone();
    config.export_capacity.min_free_bytes = 0;

    let database = match cratestack_infra::connect(&config).await {
        Ok(connection) => connection,
        Err(error) => {
            return cratestack_infra::testing::skip(format!(
                "跳过 SQLite 后端集成测试：无法连接数据库（{error}）"
            ));
        }
    };
    if let Err(error) = cratestack_infra::run_migrations(&database).await {
        return cratestack_infra::testing::skip(format!(
            "跳过 SQLite 后端集成测试：迁移失败（{error}）"
        ));
    }
    let state = AppState::with_database(config, database.clone());
    Some((state, database, storage_root))
}

/// 构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一个制品登记行。
async fn seed_artifact(database: &DatabaseConnection, kind: i32, storage_path: &str, size: i64) {
    let now = cratestack_common::time::now().fixed_offset();
    let inserted = artifact::ActiveModel {
        kind: Set(kind),
        source: Set(1),
        package_name: Set(Some("demo".to_owned())),
        package_version: Set(Some("0.1.0".to_owned())),
        file_name: Set(format!("demo-{size}.crate")),
        storage_path: Set(storage_path.to_owned()),
        size_bytes: Set(size),
        // artifact 上有 (kind, sha256) 唯一索引，每个制品需要独立的摘要。
        sha256: Set(format!(
            "{:064x}",
            ARTIFACT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )),
        content_type: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await;
    assert!(inserted.is_ok(), "插入制品失败");
}

/// 制品摘要生成序号，避免 (kind, sha256) 唯一索引冲突。
static ARTIFACT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 插入一条 crate 版本登记行。
async fn seed_crate_version(
    database: &DatabaseConnection,
    crate_name: &str,
    version: &str,
    source: i32,
) {
    let now = cratestack_common::time::now().fixed_offset();
    let inserted = crate_version::ActiveModel {
        registry_code: Set("hosted".to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(crate_name.to_owned())),
        crate_version: Set(version.to_owned()),
        semver_key: Set(Some(version.to_owned())),
        dependencies_json: Set("[]".to_owned()),
        features_json: Set("{}".to_owned()),
        features2_json: Set(None),
        links: Set(None),
        rust_version: Set(None),
        description: Set(None),
        yanked: Set(false),
        size_bytes: Set(16),
        sha256: Set(format!(
            "{:064x}",
            ARTIFACT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )),
        file_name: Set(format!("{crate_name}-{version}.crate")),
        storage_path: Set(format!(
            "cargo/hosted/hosted/{crate_name}/{version}/{crate_name}-{version}.crate"
        )),
        source: Set(source),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await;
    assert!(inserted.is_ok(), "插入 crate 版本失败: {inserted:?}");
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

/// 写入 manifest 与包文件，返回 (manifest 相对路径, 包文件相对路径)。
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

/// 插入一个可用快照与对应的包文件。
async fn seed_snapshot(database: &DatabaseConnection, root: &std::path::Path) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let body = manifest_text();
    let package = b"fake-rust-package";
    let (manifest_relative, package_relative) = write_snapshot_files(root, &body, package);
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some("1.79.0".to_owned())),
        version: Set("1.79.0".to_owned()),
        version_key: Set(Some("1.79.0".to_owned())),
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
    let file = rustup_package_file::ActiveModel {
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
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await;
    assert!(file.is_ok(), "插入包文件失败");
    snapshot.id
}

#[tokio::test]
async fn health_check_works_on_sqlite() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/health").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["status"], "ok");
    assert_eq!(body["data"]["service"], "cratestack-server");
}

#[tokio::test]
async fn repository_crud_works_on_sqlite() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let created: Value = server
        .post("/api/repositories")
        .json(&json!({
            "code": "  Hosted ",
            "name": " 本地仓库 ",
            "kind": 1,
            "description": " 说明 ",
            "enabled": true
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK");
    assert_eq!(created["data"]["code"], "hosted");
    assert_eq!(created["data"]["description"], "说明");

    let list: Value = server.get("/api/repositories?page=1&size=20").await.json();
    assert_eq!(list["data"]["total"], 1);
    assert_eq!(list["data"]["items"][0]["code"], "hosted");

    let rows = repository::Entity::find().all(&database).await;
    assert!(rows.is_ok(), "读取仓库失败");
    assert_eq!(rows.map(|rows| rows.len()).unwrap_or_default(), 1);
}

#[tokio::test]
async fn dashboard_aggregates_on_sqlite() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_artifact(&database, 1, "cargo/hosted/a.crate", 100).await;
    seed_artifact(&database, 1, "cargo/hosted/a.crate", 100).await;
    seed_artifact(&database, 2, "rustup/dist/a.tar.xz", 40).await;
    let response = server(state).get("/api/dashboard").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["cargoArtifacts"], 2);
    assert_eq!(data["rustupArtifacts"], 1);
    // 同一 storage_path 只计一次：100 + 40。
    assert_eq!(data["storageBytes"], 140);
}

#[tokio::test]
async fn cargo_search_counts_on_sqlite() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_crate_version(&database, "serde", "1.0.0", 1).await;
    seed_crate_version(&database, "serde", "1.0.1", 1).await;
    seed_crate_version(&database, "serde", "9.9.9", 4).await;
    let server = server(state);

    let response = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["meta"]["total"], json!(1));
    assert_eq!(body["crates"][0]["name"], json!("serde"));
    // 索引合并开启时与稀疏索引同口径，代理缓存行参与检索。
    assert_eq!(body["crates"][0]["max_version"], json!("9.9.9"));

    let proxied = server
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=ser")
        .await;
    proxied.assert_status_ok();
    let body: Value = proxied.json();
    assert_eq!(body["crates"][0]["max_version"], json!("9.9.9"));
}

#[tokio::test]
async fn rustup_channel_promote_works_without_row_lock() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root).await;
    let server = server(state);
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "description": "首次提升" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["snapshotId"], json!(snapshot_id));
    assert_eq!(body["data"]["status"], json!(4));

    let list: Value = server.get("/api/rustup/channels").await.json();
    assert_eq!(list["data"]["total"], json!(1));
    assert_eq!(list["data"]["items"][0]["channel"], json!("stable"));
}
/// rustup 仓库包重复导入在 SQLite 上必须走复用分支且不触发嵌套写锁。
#[tokio::test]
async fn rustup_bundle_repeated_import_reuses_files_on_sqlite() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &_root).await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();

    rustup_package_file::Entity::delete_many()
        .exec(&database)
        .await
        .expect("清理包文件失败");
    rustup_snapshot::Entity::delete_many()
        .exec(&database)
        .await
        .expect("清理快照失败");

    for expected_imported in [1, 0] {
        let form = MultipartForm::new()
            .add_part("file", Part::bytes(bundle.clone()).file_name("bundle.tar"));
        let response = server
            .post("/api/rustup-repositories/rustup/import")
            .multipart(form)
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        assert_eq!(body["data"][0]["importedFiles"], json!(expected_imported));
        if expected_imported == 0 {
            assert_eq!(body["data"][0]["reusedFiles"], json!(1));
            assert_eq!(body["data"][0]["duplicateFiles"], json!(0));
        }
    }

    let files = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::Status.eq(3))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1, "重复导入不应新增包文件");
}
