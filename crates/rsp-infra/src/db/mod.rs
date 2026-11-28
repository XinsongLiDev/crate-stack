//! 数据库连接池与迁移执行。
//!
//! 连接参数来自 `database` 配置段，连接池上限与获取超时见 `docs/protocols/config.md`。

pub mod migrate;

use std::time::Duration;

use rsp_config::Config;
use sea_orm::{ConnectOptions, Database, DatabaseConnection, DbErr};

pub use migrate::run_migrations;

/// 建立数据库连接池。
pub async fn connect(config: &Config) -> Result<DatabaseConnection, DbErr> {
    let mut options = ConnectOptions::new(config.database.url.clone());
    options
        .max_connections(config.database.max_connections)
        .min_connections(config.database.min_connections)
        .acquire_timeout(Duration::from_millis(config.database.acquire_timeout_ms))
        .sqlx_logging(false)
        .set_schema_search_path("public".to_owned());

    tracing::info!(
        max_connections = config.database.max_connections,
        min_connections = config.database.min_connections,
        acquire_timeout_ms = config.database.acquire_timeout_ms,
        "正在连接数据库"
    );

    Database::connect(options).await
}
