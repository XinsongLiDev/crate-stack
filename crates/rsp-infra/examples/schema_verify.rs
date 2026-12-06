//! 在独立 schema 中执行初始迁移，核对表与列数量是否与 docs/architecture/data-model.md 一致。
//!
//! 仅支持 PostgreSQL：校验依赖 information_schema 与 pg_indexes，SQLite 的表结构由
//! `cargo test -p rsp-infra --test sqlite_migrations` 覆盖。

use rsp_config::load_default;
use rsp_infra::connect;
use sea_orm::{ConnectionTrait, DbBackend, Statement};

const SCHEMA: &str = "rsp_verify";

const EXPECTED: &[(&str, i64)] = &[
    ("admin_role", 9),
    ("admin_user", 10),
    ("artifact", 12),
    ("cargo_crate_owner", 6),
    ("cargo_user", 8),
    ("crate_version", 20),
    ("job", 10),
    ("local_scan_lease", 6),
    ("proxy_cache_entry", 24),
    ("proxy_repository", 24),
    ("repository", 8),
    ("repository_proxy_binding", 8),
    ("rustup_channel_pointer", 9),
    ("rustup_package_file", 17),
    ("rustup_release_version", 10),
    ("rustup_snapshot", 19),
    ("rustup_sync_task", 25),
    ("rustup_sync_task_file", 22),
    ("rustup_sync_task_proxy", 19),
    ("rustup_target_matrix", 9),
    ("sha256_mtime_cache", 6),
    ("webhook_delivery", 12),
    ("webhook_endpoint", 9),
];

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = load_default()?;
    let db = connect(&config).await?;
    let backend = db.get_database_backend();
    if backend != DbBackend::Postgres {
        return Err("schema_verify 仅支持 PostgreSQL；SQLite 表结构请运行 cargo test -p rsp-infra --test sqlite_migrations".into());
    }
    let sql = std::fs::read_to_string("migrations/20260101000000_init_schema.sql")?;

    db.execute_unprepared(&format!(
        "DROP SCHEMA IF EXISTS {SCHEMA} CASCADE; CREATE SCHEMA {SCHEMA}; SET search_path TO {SCHEMA}; {sql}"
    ))
    .await?;

    let rows = db
        .query_all_raw(Statement::from_string(
            backend,
            format!(
                "SELECT table_name, COUNT(*) AS columns FROM information_schema.columns \
                 WHERE table_schema = '{SCHEMA}' GROUP BY table_name ORDER BY table_name"
            ),
        ))
        .await?;

    let mut failures = Vec::new();
    let mut actual = Vec::new();
    for row in &rows {
        let name: String = row.try_get("", "table_name")?;
        let columns: i64 = row.try_get("", "columns")?;
        actual.push((name.clone(), columns));
    }

    for (table, expected) in EXPECTED {
        match actual.iter().find(|(name, _)| name == table) {
            Some((_, columns)) if columns == expected => {}
            Some((_, columns)) => {
                failures.push(format!("{table}: 期望 {expected} 列，实际 {columns} 列"))
            }
            None => failures.push(format!("{table}: 迁移未创建该表")),
        }
    }

    let indexes = db
        .query_all_raw(Statement::from_string(
            backend,
            format!(
                "SELECT indexname FROM pg_indexes WHERE schemaname = '{SCHEMA}' ORDER BY indexname"
            ),
        ))
        .await?;

    db.execute_unprepared(&format!("DROP SCHEMA {SCHEMA} CASCADE"))
        .await?;

    println!("tables={} indexes={}", actual.len(), indexes.len());
    if failures.is_empty() {
        println!("SCHEMA_OK");
        Ok(())
    } else {
        for failure in &failures {
            println!("FAIL {failure}");
        }
        Err("schema 校验失败".into())
    }
}
