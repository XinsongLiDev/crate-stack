//! SQLite 后端迁移集成测试。
//!
//! 在临时 SQLite 文件上执行 `migrations/sqlite/*.sql`，断言 24 张业务表存在、记录表时间列可用、
//! 二次执行幂等。契约见 `docs/architecture/database.md`。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cratestack_config::Config;
use sea_orm::{ConnectionTrait, Statement};

/// 期望的表名，与 `docs/architecture/data-model.md` 的 24 张表一一对应。
const EXPECTED_TABLES: &[&str] = &[
    "admin_role",
    "admin_user",
    "artifact",
    "cargo_crate_owner",
    "cargo_user",
    "crate_version",
    "job",
    "local_scan_lease",
    "proxy_cache_entry",
    "proxy_repository",
    "repository",
    "repository_proxy_binding",
    "rustup_channel_pointer",
    "rustup_package_file",
    "rustup_release_version",
    "rustup_snapshot",
    "rustup_snapshot_scope",
    "rustup_sync_task",
    "rustup_sync_task_file",
    "rustup_sync_task_proxy",
    "rustup_target_matrix",
    "sha256_mtime_cache",
    "webhook_delivery",
    "webhook_endpoint",
];

static FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// 生成互不冲突的临时 SQLite 文件路径。
///
/// 每个用例独占一个目录：用例结束时清理的是自己的目录，
/// 不能共享父目录，否则并行执行时会删掉其它用例正在使用的数据库文件。
fn temp_database_path() -> PathBuf {
    let seq = FILE_SEQ.fetch_add(1, Ordering::SeqCst);
    let directory =
        std::env::temp_dir().join(format!("cratestack-sqlite-it-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("临时目录必须可创建");
    directory.join(format!("cratestack-{seq}.db"))
}

/// 用 `sqlite://` URL 建立连接。
async fn connect(path: &Path) -> (Config, sea_orm::DatabaseConnection) {
    let mut config = Config::default();
    config.database.url = format!("sqlite://{}", path.display());
    config.database.max_connections = 4;
    let database = cratestack_infra::connect(&config)
        .await
        .expect("SQLite 连接必须成功");
    (config, database)
}

#[tokio::test]
async fn migrations_create_all_tables_on_sqlite() {
    let path = temp_database_path();
    let (_config, database) = connect(&path).await;

    let applied = cratestack_infra::run_migrations(&database)
        .await
        .expect("SQLite 迁移必须成功");
    assert_eq!(
        applied, 12,
        "仓库当前有十二份迁移：初始结构、crate 元数据扩展、Webhook 订阅、管理端用户角色、crate 发布时间、任务租约、Webhook 投递租约、rustup 提升范围迁移、任务租约持有者迁移、管理端用户凭据版本迁移、rustup 快照范围表与 rustup 任务规划元数据"
    );

    let tables = table_names(&database).await;
    for expected in EXPECTED_TABLES {
        assert!(
            tables.contains(&(*expected).to_owned()),
            "缺少表 {expected}"
        );
    }
    assert!(
        tables.len() == EXPECTED_TABLES.len() + 1,
        "表数量应为 24 张业务表 + 迁移记录表，实际 {}: {tables:?}",
        tables.len()
    );

    let indexes = index_names(&database).await;
    assert_eq!(indexes.len(), 71, "索引数量应为 71，实际 {indexes:?}");

    let _ = std::fs::remove_dir_all(path.parent().expect("临时目录"));
}

#[tokio::test]
async fn migrations_are_idempotent_on_sqlite() {
    let path = temp_database_path();
    let (_config, database) = connect(&path).await;

    let first = cratestack_infra::run_migrations(&database)
        .await
        .expect("首次迁移必须成功");
    let second = cratestack_infra::run_migrations(&database)
        .await
        .expect("二次迁移必须成功");
    assert_eq!(first, 12);
    assert_eq!(second, 0, "二次执行不应重复应用迁移");

    let rows = database
        .query_all_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT version, file_name, applied_at FROM cratestack_schema_migrations".to_owned(),
        ))
        .await
        .expect("记录表必须可查询");
    assert_eq!(rows.len(), 12, "应有十二条迁移记录");
    let version: String = rows[0].try_get("", "version").expect("version 列");
    let applied_at: String = rows[0].try_get("", "applied_at").expect("applied_at 列");
    assert_eq!(version, "20260101000000");
    let second: String = rows[1].try_get("", "version").expect("version 列");
    assert_eq!(second, "20261203000000");
    let third: String = rows[2].try_get("", "version").expect("version 列");
    assert_eq!(third, "20261204000000");
    let fourth: String = rows[3].try_get("", "version").expect("version 列");
    assert_eq!(fourth, "20261205000000");
    let fifth: String = rows[4].try_get("", "version").expect("version 列");
    assert_eq!(fifth, "20261206000000");
    let sixth: String = rows[5].try_get("", "version").expect("version 列");
    assert_eq!(sixth, "20261207000000");
    let seventh: String = rows[6].try_get("", "version").expect("version 列");
    assert_eq!(seventh, "20261209000000");
    let eighth: String = rows[7].try_get("", "version").expect("version 列");
    assert_eq!(eighth, "20261217000000");
    let ninth: String = rows[8].try_get("", "version").expect("version 列");
    assert_eq!(ninth, "20261217010000");
    let tenth: String = rows[9].try_get("", "version").expect("version 列");
    assert_eq!(tenth, "20261217020000");
    let eleventh: String = rows[10].try_get("", "version").expect("version 列");
    assert_eq!(eleventh, "20261220000000");
    let twelfth: String = rows[11].try_get("", "version").expect("version 列");
    assert_eq!(twelfth, "20261220000100");
    assert!(
        applied_at.contains('T'),
        "applied_at 必须是 RFC3339 文本，实际 {applied_at}"
    );

    let _ = std::fs::remove_dir_all(path.parent().expect("临时目录"));
}

#[tokio::test]
async fn sqlite_rows_round_trip_time_and_boolean_columns() {
    let path = temp_database_path();
    let (_config, database) = connect(&path).await;
    cratestack_infra::run_migrations(&database)
        .await
        .expect("SQLite 迁移必须成功");

    // cargo_user 同时包含布尔（enabled）与时间（created_at/updated_at）列，是最紧凑的往返探针。
    database
        .execute_unprepared(
            "INSERT INTO cargo_user (username, token, enabled, created_at, updated_at) \
             VALUES ('tester', 'token-1', 1, '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
        )
        .await
        .expect("插入 cargo_user 必须成功");

    let rows = database
        .query_all_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT enabled, created_at FROM cargo_user".to_owned(),
        ))
        .await
        .expect("查询 cargo_user 必须成功");
    assert_eq!(rows.len(), 1);
    let enabled: i64 = rows[0].try_get("", "enabled").expect("enabled 列");
    assert_eq!(enabled, 1, "布尔列以 0/1 存储");
    let created_at: String = rows[0].try_get("", "created_at").expect("created_at 列");
    assert_eq!(created_at, "2026-01-01T00:00:00+00:00");

    let _ = std::fs::remove_dir_all(path.parent().expect("临时目录"));
}

#[tokio::test]
async fn write_transactions_are_immediate_and_serialized_on_sqlite() {
    let path = temp_database_path();
    let (_config, database) = connect(&path).await;
    cratestack_infra::run_migrations(&database)
        .await
        .expect("SQLite 迁移必须成功");

    database
        .execute_unprepared(
            "CREATE TABLE it_txn_probe (id INTEGER PRIMARY KEY, value INTEGER NOT NULL)",
        )
        .await
        .expect("探针表必须可创建");
    database
        .execute_unprepared("INSERT INTO it_txn_probe (id, value) VALUES (1, 0)")
        .await
        .expect("探针行必须可插入");

    let mut handles = Vec::new();
    for _ in 0..8 {
        let database = database.clone();
        handles.push(tokio::spawn(async move {
            let result = cratestack_infra::transaction_write(&database, move |txn| {
                Box::pin(async move {
                    let backend = txn.get_database_backend();
                    let row = txn
                        .query_one_raw(Statement::from_string(
                            backend,
                            "SELECT value FROM it_txn_probe WHERE id = 1".to_owned(),
                        ))
                        .await?
                        .expect("探针行必须存在");
                    let value: i64 = row.try_get("", "value")?;
                    txn.execute_unprepared(&format!(
                        "UPDATE it_txn_probe SET value = {} WHERE id = 1",
                        value + 1
                    ))
                    .await?;
                    Ok::<(), sea_orm::DbErr>(())
                })
            })
            .await;
            result.map_err(|error| error.to_string())
        }));
    }
    for handle in handles {
        handle
            .await
            .expect("任务不得 panic")
            .expect("并发写事务必须成功");
    }

    let rows = database
        .query_all_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT value FROM it_txn_probe WHERE id = 1".to_owned(),
        ))
        .await
        .expect("查询探针行");
    let value: i64 = rows[0].try_get("", "value").expect("value 列");
    assert_eq!(value, 8, "8 次并发读后写必须全部串行成功");

    let _ = std::fs::remove_dir_all(path.parent().expect("临时目录"));
}

/// 读取 `sqlite_master` 中的表名（排除 SQLite 内部表）。
async fn table_names(database: &sea_orm::DatabaseConnection) -> Vec<String> {
    let rows = database
        .query_all_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
                .to_owned(),
        ))
        .await
        .expect("sqlite_master 必须可查询");
    rows.into_iter()
        .map(|row| row.try_get::<String>("", "name").expect("name 列"))
        .collect()
}

/// 读取 `sqlite_master` 中的索引名（排除 SQLite 自动索引）。
async fn index_names(database: &sea_orm::DatabaseConnection) -> Vec<String> {
    let rows = database
        .query_all_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%' ORDER BY name"
                .to_owned(),
        ))
        .await
        .expect("sqlite_master 必须可查询");
    rows.into_iter()
        .map(|row| row.try_get::<String>("", "name").expect("name 列"))
        .collect()
}
