//! 仪表盘与网络环境集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::{Config, DeploymentMode};
use rsp_infra::entity::{artifact, repository};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};
use serde_json::Value;

/// 测试 schema 序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    rsp_infra::testing::database_url()
}

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            return rsp_infra::testing::skip(format!(
                "跳过系统域集成测试：无法连接数据库（{error}）"
            ));
        }
    };
    let schema = format!(
        "rsp_system_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if let Err(error) = admin.execute_unprepared(&drop_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过系统域集成测试：清理 schema 失败（{error}）"
        ));
    }
    if let Err(error) = admin.execute_unprepared(&create_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过系统域集成测试：创建 schema 失败（{error}）"
        ));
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
            return rsp_infra::testing::skip(format!(
                "跳过系统域集成测试：连接 schema 失败（{error}）"
            ));
        }
    };
    if let Err(error) = rsp_infra::run_migrations(&database).await {
        return rsp_infra::testing::skip(format!("跳过系统域集成测试：迁移失败（{error}）"));
    }
    Some(database)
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
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 插入一个制品登记行。
async fn seed_artifact(
    database: &DatabaseConnection,
    kind: i32,
    storage_path: &str,
    size_bytes: i64,
) {
    let now = chrono::Utc::now().fixed_offset();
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
    let now = chrono::Utc::now().fixed_offset();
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
    let server = TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败");
    let response = server.get("/api/dashboard").await;
    assert_eq!(response.status_code().as_u16(), 500);
    let body: Value = response.json();
    assert_eq!(body["code"], "INTERNAL_ERROR");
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
