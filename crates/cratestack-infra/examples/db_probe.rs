//! 临时探针：验证数据库连通性与建库权限。
//!
//! 仅支持 PostgreSQL：查询使用 current_user、pg_roles 等 PG 系统视图与 `::text` 强转，
//! 因此这里显式固定 `DbBackend::Postgres`，不要据此判断其他后端能力。

use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = "postgres://cratestack:cratestack@127.0.0.1:5432/postgres";
    let db: DatabaseConnection = Database::connect(url).await?;
    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT current_user::text AS u, current_database()::text AS d".to_owned(),
        ))
        .await?
        .ok_or("无返回行")?;
    let user: String = row.try_get("", "u")?;
    let database: String = row.try_get("", "d")?;
    println!("connected user={user} db={database}");

    let createdb = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT rolcreatedb AS c FROM pg_roles WHERE rolname = current_user".to_owned(),
        ))
        .await?
        .ok_or("无返回行")?;
    let can_create: bool = createdb.try_get("", "c")?;
    println!("can_create_db={can_create}");
    Ok(())
}
