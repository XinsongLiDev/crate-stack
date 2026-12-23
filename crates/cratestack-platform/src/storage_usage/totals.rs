//! 登记字节聚合：一条 SQL 按一级目录归并数据库登记字节，全程零磁盘 IO。

use std::collections::HashMap;

use cratestack_common::{AppError, ErrorCode};
use sea_orm::{DatabaseConnection, FromQueryResult, Statement};

use super::DIRECTORY_STORAGE_SQL;

/// 聚合 SQL 的一行。
#[derive(Debug, FromQueryResult)]
struct DirectoryTotal {
    directory_key: Option<String>,
    bytes: Option<i64>,
    files: Option<i64>,
}

/// 零磁盘 IO 地拿到「全部登记字节」与「各一级目录的登记字节 + 记录数」。
pub(super) async fn directory_totals(
    db: &DatabaseConnection,
) -> Result<(i64, HashMap<String, (u64, u64)>), AppError> {
    let statement =
        Statement::from_string(db.get_database_backend(), DIRECTORY_STORAGE_SQL.to_owned());
    let rows = DirectoryTotal::find_by_statement(statement)
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut total = 0i64;
    let mut per_directory = HashMap::new();
    for row in rows {
        let bytes = row.bytes.unwrap_or(0).max(0);
        total = total.saturating_add(bytes);
        if let Some(key) = row.directory_key {
            let files = row.files.unwrap_or(0).max(0);
            per_directory.insert(
                key,
                (
                    u64::try_from(bytes).unwrap_or(0),
                    u64::try_from(files).unwrap_or(0),
                ),
            );
        }
    }
    Ok((total, per_directory))
}

/// 数据库查询失败统一转换为内部错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "存储占用登记字节查询失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 阻塞任务被取消或 panic 时转换为内部错误。
pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::with_source(
        AppError::new(ErrorCode::InternalError),
        std::io::Error::other(error.to_string()),
    )
}

/// 毫秒耗时，超出 u64 时饱和。
pub(super) fn elapsed_millis(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
