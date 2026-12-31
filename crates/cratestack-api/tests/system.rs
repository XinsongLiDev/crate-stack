//! 仪表盘与网络环境集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

mod common;

/// 测试数据库连接串，来自 `cratestack_infra::testing`。
fn database_url() -> String {
    cratestack_infra::testing::database_url()
}

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::{Config, DeploymentMode};
use cratestack_infra::entity::{artifact, repository};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::Value;

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    common::prepare_database(common::EnvOptions::new(
        "跳过系统域集成测试",
        "cratestack_system_it",
    ))
    .await
}

/// 构造指向测试库的配置。
fn test_config() -> Config {
    let mut config = Config::default();
    config.database.url = database_url();
    config
}

/// 用指定配置与数据库构造测试服务器。
fn server(config: Config, database: DatabaseConnection) -> TestServer {
    let state = AppState::with_database(config, database);
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一个制品登记行。
async fn seed_artifact(
    database: &DatabaseConnection,
    kind: i32,
    storage_path: &str,
    size_bytes: i64,
) {
    let now = cratestack_common::time::now().fixed_offset();
    let inserted = artifact::ActiveModel {
        kind: Set(kind),
        source: Set(1),
        package_name: Set(Some("demo".to_owned())),
        package_version: Set(Some("0.1.0".to_owned())),
        file_name: Set(format!("demo-{size_bytes}.crate")),
        storage_path: Set(storage_path.to_owned()),
        size_bytes: Set(size_bytes),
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

/// 插入一个本地仓库登记行。
async fn seed_repository(database: &DatabaseConnection, code: &str) {
    let now = cratestack_common::time::now().fixed_offset();
    let inserted = repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("仓库 {code}")),
        kind: Set(1),
        description: Set(None),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await;
    assert!(inserted.is_ok(), "插入仓库失败");
}

#[tokio::test]
async fn dashboard_returns_zero_metrics_on_empty_database() {
    let Some(database) = prepare().await else {
        return;
    };
    let response = server(test_config(), database).get("/api/dashboard").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];
    assert_eq!(data["cargoArtifacts"], 0);
    assert_eq!(data["cargoRegistryVersions"], 0);
    assert_eq!(data["rustupArtifacts"], 0);
    assert_eq!(data["repositories"], 0);
    assert_eq!(data["storageBytes"], 0);
}

#[tokio::test]
async fn dashboard_counts_artifacts_and_deduplicates_storage_bytes() {
    let Some(database) = prepare().await else {
        return;
    };
    seed_artifact(&database, 1, "cargo/hosted/a.crate", 100).await;
    seed_artifact(&database, 1, "cargo/hosted/a.crate", 100).await;
    seed_artifact(&database, 2, "rustup/dist/a.tar.xz", 40).await;
    seed_repository(&database, "hosted").await;
    let response = server(test_config(), database).get("/api/dashboard").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["cargoArtifacts"], 2);
    assert_eq!(data["rustupArtifacts"], 1);
    assert_eq!(data["repositories"], 1);
    assert_eq!(data["storageBytes"], 140);
}

#[tokio::test]
async fn dashboard_requires_database() {
    let state = AppState::new(Config::default());
    let server = TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败");
    let response = server.get("/api/dashboard").await;
    assert_eq!(response.status_code().as_u16(), 500);
    let body: Value = response.json();
    assert_eq!(body["code"], "50001");
}

#[tokio::test]
async fn network_environment_internet_mode_allows_online_capabilities() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.mode = DeploymentMode::Internet;
    let response = server(config, database)
        .get("/api/system/network-environment")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["deploymentMode"], 3);
    assert_eq!(data["environment"], 2);
    assert_eq!(data["offlineLock"], false);
    assert_eq!(data["directUploadAllowed"], true);
    assert_eq!(data["onlineRustupAllowed"], true);
    assert_eq!(data["cargoProxyFetchAllowed"], true);
    assert_eq!(data["reasons"][0], "配置指定 internet 模式");
}

#[tokio::test]
async fn network_environment_intranet_mode_denies_online_capabilities() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.mode = DeploymentMode::Intranet;
    let response = server(config, database)
        .get("/api/system/network-environment")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["deploymentMode"], 2);
    assert_eq!(data["environment"], 1);
    assert_eq!(data["directUploadAllowed"], false);
    assert_eq!(data["onlineRustupAllowed"], false);
    assert_eq!(data["cargoProxyFetchAllowed"], false);
}

#[tokio::test]
async fn network_environment_offline_lock_forces_everything_off() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.mode = DeploymentMode::Internet;
    config.deployment.offline_lock = true;
    let response = server(config, database)
        .get("/api/system/network-environment")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["environment"], 4);
    assert_eq!(data["offlineLock"], true);
    assert_eq!(data["directUploadAllowed"], false);
    assert_eq!(data["onlineRustupAllowed"], false);
    assert_eq!(data["cargoProxyFetchAllowed"], false);
    assert_eq!(
        data["reasons"][0],
        "offline-lock 已启用，所有直传和外联能力被强制关闭"
    );
}

#[tokio::test]
async fn network_environment_auto_mode_without_probe_reports_unknown() {
    let Some(database) = prepare().await else {
        return;
    };
    let mut config = test_config();
    config.deployment.mode = DeploymentMode::Auto;
    config.deployment.network_probe_enabled = false;
    let response = server(config, database)
        .get("/api/system/network-environment")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["deploymentMode"], 1);
    assert_eq!(data["environment"], 0);
    assert_eq!(data["directUploadAllowed"], false);
    assert_eq!(data["onlineRustupAllowed"], false);
    assert_eq!(
        data["reasons"][0],
        "auto 模式未启用网络探测，按未知内网安全策略处理"
    );
}

#[tokio::test]
async fn memory_endpoint_reports_process_and_cache_metrics() {
    let mut config = Config::default();
    config.search.cache_max_entries = 7;
    let state = AppState::new(config);
    let server = TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败");
    let response = server.get("/api/system/memory").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];
    assert_eq!(data["platform"], std::env::consts::OS);
    assert_eq!(data["searchCacheMaxEntries"], 7);
    assert_eq!(data["searchCacheEntries"], 0);
    if cfg!(target_os = "linux") {
        assert_eq!(data["available"], true);
        assert!(data["rssBytes"].as_u64().unwrap_or(0) > 0);
    }
}

/// 把字节写入指定路径，自动建父目录。
fn write_bytes(path: &std::path::Path, len: usize) {
    if let Some(parent) = path.parent() {
        assert!(std::fs::create_dir_all(parent).is_ok(), "创建测试目录失败");
    }
    let bytes = vec![b'x'; len];
    assert!(std::fs::write(path, bytes).is_ok(), "写入测试文件失败");
}

#[tokio::test]
async fn storage_usage_fast_mode_reads_database_without_scanning() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过存储统计集成测试", "cratestack_storage_it")
            .subdirs(&["cargo/hosted", "exports"]),
        |config| {
            // 日志目录固定到测试根下，避免扫描到运行目录。
            config.logging.directory = config.storage.root.join("logs");
        },
    )
    .await
    else {
        return;
    };
    write_bytes(&env.root.join("cargo/hosted/a.crate"), 100);
    write_bytes(&env.root.join("cargo/hosted/b.crate"), 50);
    write_bytes(&env.root.join("exports/out.zip"), 30);
    seed_artifact(&env.database, 1, "cargo/hosted/a.crate", 100).await;

    // 缺省请求即低 IO 模式：不遍历磁盘，只读文件系统容量与数据库登记值。
    let response = common::server(env.state.clone())
        .get("/api/system/storage")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];
    assert_eq!(data["mode"], "fast");
    assert_eq!(data["cached"], false);
    // storageRoot 必须是规范化后的绝对路径，避免前端显示 ./data 这类相对路径。
    let expected_root = std::fs::canonicalize(&env.root).expect("规范化测试根目录");
    let expected_root = expected_root.to_string_lossy();
    // Windows 的 canonicalize 会加 `\\?\` 前缀，服务端统一去掉以保持展示一致。
    let expected_root = expected_root
        .strip_prefix(r"\\?\")
        .unwrap_or(&expected_root);
    assert_eq!(
        data["storageRoot"].as_str().unwrap_or_default(),
        expected_root
    );
    // 没有遍历磁盘，真实字节与未登记差额都无从得出。
    assert_eq!(data["totalBytes"], 0);
    assert_eq!(data["managedBytes"], 0);
    assert!(
        data["unregisteredBytes"].is_null(),
        "低 IO 模式不给未登记差额"
    );
    assert_eq!(data["databaseBytes"], 100);
    if cfg!(unix) {
        assert!(data["filesystem"]["totalBytes"].as_u64().unwrap_or(0) > 0);
        assert!(data["filesystem"]["availableBytes"].as_u64().unwrap_or(0) > 0);
    }

    let entries = data["entries"].as_array().expect("entries 必须是数组");
    let cargo = entries
        .iter()
        .find(|entry| entry["key"] == "cargo")
        .expect("缺少 cargo 条目");
    assert_eq!(cargo["bytes"], 0, "低 IO 模式不做遍历");
    assert_eq!(cargo["scanned"], false);
    assert_eq!(cargo["fileCount"], 1, "文件数取登记记录数");
    assert_eq!(cargo["databaseBytes"], 100);
    assert_eq!(cargo["exists"], true);
    assert_eq!(cargo["external"], false);
    let exports = entries
        .iter()
        .find(|entry| entry["key"] == "exports")
        .expect("缺少 exports 条目");
    assert_eq!(exports["exists"], true);
    assert_eq!(exports["databaseBytes"], 0);
    for entry in entries {
        let path = entry["path"].as_str().expect("path 必须是字符串");
        assert!(
            std::path::Path::new(path).is_absolute(),
            "条目路径必须是绝对路径：{path}"
        );
    }
    let logs = entries
        .iter()
        .find(|entry| entry["key"] == "logs")
        .expect("缺少 logs 条目");
    assert_eq!(logs["exists"], false);
    assert_eq!(logs["external"], false);
}

#[tokio::test]
async fn storage_usage_scan_mode_counts_real_disk_bytes() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过存储统计集成测试", "cratestack_storage_it")
            .subdirs(&["cargo/hosted", "exports"]),
        |config| {
            config.logging.directory = config.storage.root.join("logs");
        },
    )
    .await
    else {
        return;
    };
    write_bytes(&env.root.join("cargo/hosted/a.crate"), 100);
    write_bytes(&env.root.join("cargo/hosted/b.crate"), 50);
    write_bytes(&env.root.join("exports/out.zip"), 30);
    seed_artifact(&env.database, 1, "cargo/hosted/a.crate", 100).await;

    let response = common::server(env.state.clone())
        .get("/api/system/storage?scan=true")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    let data = &body["data"];
    assert_eq!(data["mode"], "scan");
    assert_eq!(data["databaseBytes"], 100);
    // cargo 下两个文件共 150 字节，登记值只有 100，差额即未登记文件。
    assert_eq!(data["managedBytes"], 150);
    assert_eq!(data["unregisteredBytes"], 50);
    assert_eq!(data["totalBytes"], 180);
    assert_eq!(data["truncated"], false);

    let entries = data["entries"].as_array().expect("entries 必须是数组");
    let cargo = entries
        .iter()
        .find(|entry| entry["key"] == "cargo")
        .expect("缺少 cargo 条目");
    assert_eq!(cargo["bytes"], 150);
    assert_eq!(cargo["scanned"], true);
    assert_eq!(cargo["fileCount"], 2);
    assert_eq!(cargo["directoryCount"], 1);
    assert_eq!(cargo["databaseBytes"], 100);
    let exports = entries
        .iter()
        .find(|entry| entry["key"] == "exports")
        .expect("缺少 exports 条目");
    assert_eq!(exports["bytes"], 30);
    assert_eq!(exports["databaseBytes"], 0);
    for entry in entries {
        let path = entry["path"].as_str().expect("path 必须是字符串");
        assert!(
            std::path::Path::new(path).is_absolute(),
            "条目路径必须是绝对路径：{path}"
        );
    }
    let logs = entries
        .iter()
        .find(|entry| entry["key"] == "logs")
        .expect("缺少 logs 条目");
    assert_eq!(logs["exists"], false);
    assert_eq!(logs["external"], false);
    if cfg!(unix) {
        assert!(data["filesystem"]["totalBytes"].as_u64().unwrap_or(0) > 0);
        assert!(data["filesystem"]["availableBytes"].as_u64().unwrap_or(0) > 0);
    }
}

#[tokio::test]
async fn storage_usage_reports_absent_directories() {
    let Some(env) = common::prepare(common::EnvOptions::new(
        "跳过存储统计集成测试",
        "cratestack_storage_it",
    ))
    .await
    else {
        return;
    };
    let response = common::server(env.state.clone())
        .get("/api/system/storage")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["totalBytes"], 0);
    assert_eq!(data["databaseBytes"], 0);
    for key in [
        "cargo",
        "rustup",
        "exports",
        "imports",
        "import-inbox",
        "tmp",
    ] {
        let entry = data["entries"]
            .as_array()
            .expect("entries 必须是数组")
            .iter()
            .find(|entry| entry["key"] == key)
            .unwrap_or_else(|| panic!("缺少 {key} 条目"));
        assert_eq!(entry["exists"], false, "{key} 不应存在");
        assert_eq!(entry["bytes"], 0);
    }
}

#[tokio::test]
async fn storage_usage_serves_cached_scan_until_refresh() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过存储统计集成测试", "cratestack_storage_it")
            .subdirs(&["cargo/hosted"]),
        |config| {
            config.logging.directory = config.storage.root.join("logs");
            // 缓存一分钟，第二次请求应命中缓存而不是重新遍历磁盘。
            config.storage.usage_cache_ttl_ms = 60000;
        },
    )
    .await
    else {
        return;
    };
    write_bytes(&env.root.join("cargo/hosted/a.crate"), 100);

    let server = common::server(env.state.clone());
    let first: Value = server.get("/api/system/storage?scan=true").await.json();
    assert_eq!(first["data"]["totalBytes"], 100);
    assert_eq!(first["data"]["cached"], false);
    let first_scanned_at = first["data"]["scannedAt"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    // 首次请求之后新增的文件在缓存有效期内不会被统计进来。
    write_bytes(&env.root.join("cargo/hosted/b.crate"), 40);
    let cached: Value = server.get("/api/system/storage?scan=true").await.json();
    assert_eq!(cached["data"]["totalBytes"], 100);
    assert_eq!(cached["data"]["cached"], true);
    assert_eq!(
        cached["data"]["scannedAt"].as_str().unwrap_or_default(),
        first_scanned_at
    );

    // 低 IO 模式读自己的缓存，首次仍只报登记值，且不读取深度扫描缓存。
    let fast: Value = server.get("/api/system/storage").await.json();
    assert_eq!(fast["data"]["mode"], "fast");
    assert_eq!(fast["data"]["cached"], false);
    assert_eq!(fast["data"]["totalBytes"], 0);
    let fast_cached: Value = server.get("/api/system/storage").await.json();
    assert_eq!(fast_cached["data"]["cached"], true);
    let fast_refreshed: Value = server.get("/api/system/storage?refresh=true").await.json();
    assert_eq!(fast_refreshed["data"]["cached"], false);

    // refresh=true 强制重新扫描，新文件被计入。
    let refreshed: Value = server
        .get("/api/system/storage?scan=true&refresh=true")
        .await
        .json();
    assert_eq!(refreshed["data"]["totalBytes"], 140);
    assert_eq!(refreshed["data"]["cached"], false);
    assert_ne!(
        refreshed["data"]["scannedAt"].as_str().unwrap_or_default(),
        first_scanned_at
    );
}

#[tokio::test]
async fn storage_usage_requires_database() {
    let state = AppState::new(Config::default());
    let server = TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败");
    let response = server.get("/api/system/storage").await;
    assert_eq!(response.status_code().as_u16(), 500);
    let body: Value = response.json();
    assert_eq!(body["code"], "50001");
}
