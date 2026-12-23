//! 在独立 schema 中执行全部迁移，核对表与列数量是否与 docs/architecture/data-model.md 一致。
//!
//! 仅支持 PostgreSQL：校验依赖 information_schema 与 pg_indexes，SQLite 的表结构由
//! `cargo test -p cratestack-infra --test sqlite_migrations` 覆盖。
//!
//! schema 名形如 `cratestack_verify_<pid>_0`：带 pid 避免并行执行的两个进程互相删表，并由
//! [`cratestack_infra::testing::create_schema`] 登记退出清理——无论校验成功、中途报错还是
//! 进程 panic，都不会把 schema 留在库里。

use cratestack_config::load_default;
use cratestack_infra::connect;
use cratestack_infra::db::migrate::MIGRATION_TABLE;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};

const SCHEMA_PREFIX: &str = "cratestack_verify";

/// docs/architecture/data-model.md 声明的二级索引总数（不含主键索引）。
const EXPECTED_INDEXES: usize = 71;

const EXPECTED: &[(&str, i64)] = &[
    ("admin_role", 9),
    ("admin_user", 11),
    ("artifact", 12),
    ("cargo_crate_owner", 6),
    ("cargo_user", 8),
    ("crate_version", 32),
    ("job", 13),
    ("local_scan_lease", 6),
    ("proxy_cache_entry", 24),
    ("proxy_repository", 24),
    ("repository", 8),
    ("repository_proxy_binding", 8),
    ("rustup_channel_pointer", 11),
    ("rustup_package_file", 18),
    ("rustup_release_version", 10),
    ("rustup_snapshot", 19),
    ("rustup_snapshot_scope", 8),
    ("rustup_sync_task", 28),
    ("rustup_sync_task_file", 22),
    ("rustup_sync_task_proxy", 19),
    ("rustup_target_matrix", 9),
    ("sha256_mtime_cache", 6),
    ("webhook_delivery", 13),
    ("webhook_endpoint", 9),
];

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = load_default()?;
    let admin = connect(&config).await?;
    if admin.get_database_backend() != DbBackend::Postgres {
        return Err("schema_verify 仅支持 PostgreSQL；SQLite 表结构请运行 cargo test -p cratestack-infra --test sqlite_migrations".into());
    }
    let schema = cratestack_infra::testing::create_schema(&admin, SCHEMA_PREFIX, 0).await?;
    // 独立连接池复用同一份连接串，外置账号同样要合并进去。
    let url = config.database.resolved_url()?;
    let outcome = verify(&url, &schema).await;
    // 先删 schema 再汇报结果：校验失败时同样不能留下库对象。
    cratestack_infra::testing::drop_schema(&admin, &schema).await?;
    let report = outcome?;
    println!(
        "migrations={} tables={} indexes={}",
        report.applied, report.tables, report.indexes
    );
    if report.failures.is_empty() {
        println!("SCHEMA_OK");
        Ok(())
    } else {
        for failure in &report.failures {
            println!("FAIL {failure}");
        }
        Err("schema 校验失败".into())
    }
}

/// 一次校验的统计结果。
struct Report {
    applied: usize,
    tables: usize,
    indexes: usize,
    failures: Vec<String>,
}

/// 连到 `schema`、执行全部迁移并比对表列数。
///
/// 迁移必须跑在 `search_path` 已指向目标 schema 的独立连接池上：`SET search_path`
/// 只影响当前连接，普通连接池里的其他连接仍会落到 `public`。
async fn verify(url: &str, schema: &str) -> Result<Report, Box<dyn std::error::Error>> {
    let mut options = ConnectOptions::new(url.to_owned());
    options
        .max_connections(2)
        .min_connections(1)
        .sqlx_logging(false)
        .set_schema_search_path(schema);
    let scoped = Database::connect(options).await?;
    let result = verify_on(&scoped, schema).await;
    scoped.close().await?;
    result
}

async fn verify_on(
    db: &DatabaseConnection,
    schema: &str,
) -> Result<Report, Box<dyn std::error::Error>> {
    let applied = cratestack_infra::run_migrations(db).await?;
    let backend = db.get_database_backend();

    let rows = db
        .query_all_raw(Statement::from_string(
            backend,
            format!(
                "SELECT table_name, COUNT(*) AS columns FROM information_schema.columns \
                 WHERE table_schema = '{schema}' AND table_name <> '{MIGRATION_TABLE}' \
                 GROUP BY table_name ORDER BY table_name"
            ),
        ))
        .await?;

    let mut actual = Vec::new();
    for row in &rows {
        let name: String = row.try_get("", "table_name")?;
        let columns: i64 = row.try_get("", "columns")?;
        actual.push((name, columns));
    }

    let mut failures = Vec::new();
    for (table, expected) in EXPECTED {
        match actual.iter().find(|(name, _)| name == table) {
            Some((_, columns)) if columns == expected => {}
            Some((_, columns)) => {
                failures.push(format!("{table}: 期望 {expected} 列，实际 {columns} 列"));
            }
            None => failures.push(format!("{table}: 迁移未创建该表")),
        }
    }

    let indexes = db
        .query_all_raw(Statement::from_string(
            backend,
            // 主键索引以 _pkey 结尾，文档的索引统计只算业务二级索引。
            format!(
                "SELECT indexname FROM pg_indexes WHERE schemaname = '{schema}' \
                 AND indexname NOT LIKE '%_pkey' ORDER BY indexname"
            ),
        ))
        .await?;

    if actual.len() != EXPECTED.len() {
        failures.push(format!(
            "表数量: 期望 {} 张，实际 {} 张",
            EXPECTED.len(),
            actual.len()
        ));
    }
    if indexes.len() != EXPECTED_INDEXES {
        failures.push(format!(
            "索引数量: 期望 {EXPECTED_INDEXES} 条，实际 {} 条",
            indexes.len()
        ));
    }

    Ok(Report {
        applied,
        tables: actual.len(),
        indexes: indexes.len(),
        failures,
    })
}
