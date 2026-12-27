//! 数据库连接池与迁移执行。
//!
//! 支持 PostgreSQL 与 SQLite 两个后端，后端由 `database.url` 的 scheme 决定：
//! `postgres://` 走 PostgreSQL，`sqlite:` 走 SQLite。
//! 连接参数与方言差异见 `docs/architecture/database.md`。

pub mod error;
pub mod migrate;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use cratestack_config::Config;
use sea_orm::{
    ConnectOptions, Database, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    EntityTrait, QuerySelect, Select, SqliteTransactionMode, TransactionError, TransactionOptions,
    TransactionTrait,
};
use sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};

pub use migrate::run_migrations;

/// SQLite 连接池空闲连接数：单文件后端不需要常驻连接，固定规整为 1。
const SQLITE_MIN_CONNECTIONS: u32 = 1;

/// 数据库后端。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// PostgreSQL。
    Postgres,
    /// SQLite。
    Sqlite,
}

impl Backend {
    /// 按 `database.url` 的 scheme 判定后端；不支持的 scheme 返回错误。
    ///
    /// 错误信息固定为 `database.url 的 scheme 不受支持`，见 `docs/architecture/database.md`。
    pub fn from_url(url: &str) -> Result<Self, DbErr> {
        let lowered = url.trim().to_ascii_lowercase();
        if lowered.starts_with("postgres://") {
            Ok(Self::Postgres)
        } else if lowered.starts_with("sqlite:") {
            Ok(Self::Sqlite)
        } else {
            Err(DbErr::Custom("database.url 的 scheme 不受支持".to_owned()))
        }
    }

    /// 对应的 sea-orm 方言。
    pub fn driver(self) -> DbBackend {
        match self {
            Self::Postgres => DbBackend::Postgres,
            Self::Sqlite => DbBackend::Sqlite,
        }
    }

    /// 后端名称，用于日志与错误信息。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Sqlite => "sqlite",
        }
    }
}

/// 按方言生成第 `index`（从 1 开始）个 SQL 占位符：PostgreSQL 为 `$index`，SQLite 为 `?`。
pub fn placeholder_of(backend: DbBackend, index: usize) -> String {
    match backend {
        DbBackend::Sqlite => "?".to_owned(),
        _ => format!("${index}"),
    }
}

/// 该方言是否支持 `SELECT ... FOR UPDATE` 行级锁。
///
/// SQLite 不支持行级锁，`lock_exclusive()` 只在返回 `true` 时调用；
/// SQLite 依赖单写者事务与 WAL 的写互斥，语义等价于 `FOR UPDATE` 的串行化效果。
pub fn supports_row_lock(backend: DbBackend) -> bool {
    matches!(backend, DbBackend::Postgres | DbBackend::MySql)
}

/// 按方言决定是否加行级锁：支持 `FOR UPDATE` 的后端加锁，SQLite 原样返回。
///
/// 调用方统一写成 `with_row_lock(rustup_snapshot::Entity::find_by_id(id), backend)`，
/// 既满足「只在支持的方言上加锁」，也避免业务代码散落 `if backend` 分支。
pub fn with_row_lock<E>(query: Select<E>, backend: DbBackend) -> Select<E>
where
    E: EntityTrait,
{
    if supports_row_lock(backend) {
        query.lock_exclusive()
    } else {
        query
    }
}

/// 建立数据库连接池。
///
/// 连接串由 [`DatabaseConfig::resolved_url`] 生成：外置的 `database.username` /
/// `database.password` 会按 userinfo 规则编码后合并进 `database.url`，因此口令里
/// 含 `@`、`:`、`/` 等特殊字符也无需手工转义。
pub async fn connect(config: &Config) -> Result<DatabaseConnection, DbErr> {
    let raw_url = config
        .database
        .resolved_url()
        .map_err(|error| DbErr::Custom(error.to_string()))?;
    let url = normalize_sqlite_url(&raw_url);
    let backend = Backend::from_url(&url)?;
    let acquire_timeout = Duration::from_millis(config.database.acquire_timeout_ms);
    let min_connections = match backend {
        Backend::Postgres => config.database.min_connections,
        Backend::Sqlite => SQLITE_MIN_CONNECTIONS,
    };

    let mut options = ConnectOptions::new(url.clone());
    options
        .max_connections(config.database.max_connections)
        .min_connections(min_connections)
        .acquire_timeout(acquire_timeout)
        .sqlx_logging(false);

    match backend {
        Backend::Postgres => {
            options.set_schema_search_path("public".to_owned());
        }
        Backend::Sqlite => {
            // SQLite 无 schema 概念，不设置 search_path；建库参数一次性固定，避免运行期 drift。
            let file = sqlite_file(&url);
            if let Some(parent) = file.parent()
                && !parent.as_os_str().is_empty()
            {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    DbErr::Custom(format!(
                        "创建 SQLite 数据库目录 {} 失败: {error}",
                        parent.display()
                    ))
                })?;
            }
            options.map_sqlx_sqlite_opts(move |opts| {
                opts.create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal)
                    .synchronous(SqliteSynchronous::Normal)
                    .foreign_keys(true)
                    .busy_timeout(acquire_timeout)
            });
        }
    }

    tracing::info!(
        backend = backend.as_str(),
        max_connections = config.database.max_connections,
        min_connections,
        acquire_timeout_ms = config.database.acquire_timeout_ms,
        "正在连接数据库"
    );

    Database::connect(options).await
}

/// SQLite 写事务的开始模式：立即升级为写锁，避免「先读后写」事务在并发写者
/// 存在时触发 `SQLITE_BUSY_SNAPSHOT`（`database is locked`）。PostgreSQL 忽略该字段。
///
/// 代价是事务开始时就需要写锁；SQLite 单文件后端本身只有一个写者，写事务
/// 通过 `busy_timeout` 排队即可。
fn sqlite_immediate_options() -> TransactionOptions {
    TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..Default::default()
    }
}

/// 执行一个写事务：SQLite 使用 `BEGIN IMMEDIATE`，其它后端使用普通事务。
///
/// 等价于 `TransactionTrait::transaction`，但事务开始前就申请 SQLite 写锁，
/// 把并发写者从「运行中报 `database is locked`」提前为「事务开始处排队等待
/// `busy_timeout`」，避免业务把半途失败误当作成功。
///
/// 代码中任何会产生写入的事务（插入、更新、删除）都应走这里而不是
/// `DatabaseConnection::transaction`。
pub async fn transaction_write<F, T, E>(
    db: &DatabaseConnection,
    callback: F,
) -> Result<T, TransactionError<E>>
where
    F: for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'c>>
        + Send,
    T: Send,
    E: std::fmt::Display + std::fmt::Debug + Send,
{
    let transaction = db
        .begin_with_options(sqlite_immediate_options())
        .await
        .map_err(TransactionError::Connection)?;
    let res = callback(&transaction)
        .await
        .map_err(TransactionError::Transaction);
    if res.is_ok() {
        transaction
            .commit()
            .await
            .map_err(TransactionError::Connection)?;
    } else {
        transaction
            .rollback()
            .await
            .map_err(TransactionError::Connection)?;
    }
    res
}

/// 规范化 SQLite 连接串中的路径分隔符。
///
/// `sqlite:` URL 在交给 SeaORM 做 URL 合法性校验时会拒绝反斜杠；Windows 上
/// `Path::display()` 产生的 `sqlite://C:\\data\\cratestack.db` 需转成
/// `sqlite://C:/data/cratestack.db`，SQLite 驱动随后会把正斜杠路径交给系统 API。
/// PostgreSQL 连接串原样返回，不做改写。
fn normalize_sqlite_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.to_ascii_lowercase().starts_with("sqlite:") {
        trimmed.replace('\\', "/")
    } else {
        trimmed.to_owned()
    }
}

/// 从 `database.url` 解析 SQLite 数据库文件路径。
///
/// `sqlite://data/cratestack.db` 与 `sqlite:data/cratestack.db` 都得到相对路径 `data/cratestack.db`（相对进程工作目录）；
/// 查询参数（`?...`）不参与路径；反斜杠统一视为 `/`。
pub fn sqlite_file(url: &str) -> PathBuf {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("sqlite://")
        .or_else(|| trimmed.strip_prefix("sqlite:"))
        .unwrap_or(trimmed);
    let without_query = without_scheme
        .split_once('?')
        .map(|(path, _)| path)
        .unwrap_or(without_scheme);
    Path::new(&without_query.replace('\\', "/")).to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_is_detected_from_url_scheme() {
        assert_eq!(
            Backend::from_url("postgres://user:pw@127.0.0.1:5432/cratestack").ok(),
            Some(Backend::Postgres)
        );
        assert!(Backend::from_url("postgresql://user:pw@127.0.0.1:5432/cratestack").is_err());
        assert_eq!(
            Backend::from_url("sqlite://data/cratestack.db").ok(),
            Some(Backend::Sqlite)
        );
        assert_eq!(
            Backend::from_url("sqlite::memory:").ok(),
            Some(Backend::Sqlite)
        );
    }

    #[test]
    fn unsupported_scheme_is_rejected_with_documented_message() {
        let error = Backend::from_url("mysql://user@127.0.0.1/cratestack").expect_err("必须拒绝");
        let DbErr::Custom(message) = &error else {
            panic!("必须是 DbErr::Custom，实际: {error:?}");
        };
        assert_eq!(message, "database.url 的 scheme 不受支持");
    }

    #[test]
    fn placeholders_follow_backend_dialect() {
        assert_eq!(placeholder_of(DbBackend::Postgres, 1), "$1");
        assert_eq!(placeholder_of(DbBackend::Postgres, 3), "$3");
        assert_eq!(placeholder_of(DbBackend::Sqlite, 1), "?");
        assert_eq!(placeholder_of(DbBackend::Sqlite, 3), "?");
    }

    #[test]
    fn row_lock_support_matches_sqlite_limitation() {
        assert!(supports_row_lock(DbBackend::Postgres));
        assert!(!supports_row_lock(DbBackend::Sqlite));
    }

    #[test]
    fn sqlite_url_is_reduced_to_a_relative_path() {
        assert_eq!(
            sqlite_file("sqlite://data/cratestack.db"),
            PathBuf::from("data/cratestack.db")
        );
        assert_eq!(
            sqlite_file("sqlite:data/cratestack.db"),
            PathBuf::from("data/cratestack.db")
        );
        assert_eq!(
            sqlite_file("sqlite://data/cratestack.db?mode=rwc"),
            PathBuf::from("data/cratestack.db")
        );
    }

    #[test]
    fn sqlite_urls_accept_windows_path_separators() {
        assert_eq!(
            normalize_sqlite_url(r"sqlite://C:\Users\root\data\cratestack.db"),
            "sqlite://C:/Users/root/data/cratestack.db"
        );
        assert_eq!(
            normalize_sqlite_url(r"sqlite://C:\Users\root\data\cratestack.db?mode=rwc"),
            "sqlite://C:/Users/root/data/cratestack.db?mode=rwc"
        );
        assert_eq!(
            normalize_sqlite_url("postgres://user:pw@127.0.0.1:5432/cratestack"),
            "postgres://user:pw@127.0.0.1:5432/cratestack"
        );
        assert_eq!(
            sqlite_file(r"sqlite://C:\Users\root\data\cratestack.db"),
            PathBuf::from("C:/Users/root/data/cratestack.db")
        );
    }
}
