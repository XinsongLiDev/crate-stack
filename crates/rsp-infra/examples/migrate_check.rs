//! 校验迁移：连接数据库后连续执行两次，第二次应为 0。

use rsp_config::load_default;
use rsp_infra::{connect, run_migrations};
use sea_orm::{ConnectionTrait, DbBackend, Statement};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = load_default()?;
    let db = connect(&config).await?;

    let first = run_migrations(&db).await?;
    let second = run_migrations(&db).await?;

    let tables = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT tablename FROM pg_tables WHERE schemaname = 'public' ORDER BY tablename"
                .to_owned(),
        ))
        .await?;

    let names: Vec<String> = tables
        .iter()
        .filter_map(|row| row.try_get::<String>("", "tablename").ok())
        .collect();

    println!("first={first} second={second} tables={}", names.len());
    println!("{}", names.join(","));
    Ok(())
}
