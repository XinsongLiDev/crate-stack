//! Cargo 域数据库错误分类。
//!
//! 集中判断「唯一约束冲突」，供发布去重、owner 登记、用户创建等路径复用，
//! 避免各模块重复实现导致 PostgreSQL 与 SQLite 的错误文本识别不一致。

use sea_orm::{DbErr, RuntimeErr, SqlErr};

/// 判断数据库错误是否为唯一键 / 主键冲突。
///
/// SeaORM 在插入冲突时可能返回 `RecordNotInserted`、底层 SQLx 数据库错误，
/// 或包装成 `Internal(String)` 的文本错误。文本同时兼容 PostgreSQL 的
/// `duplicate key` 与 SQLite 的 `UNIQUE constraint failed`，并使用 SeaORM
/// 的可移植分类 `SqlErr::UniqueConstraintViolation` 覆盖其余驱动。
pub fn is_unique_violation(error: &DbErr) -> bool {
    if matches!(error, DbErr::RecordNotInserted) {
        return true;
    }
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        return true;
    }
    let message = match error {
        DbErr::Query(RuntimeErr::Internal(message))
        | DbErr::Exec(RuntimeErr::Internal(message))
        | DbErr::Conn(RuntimeErr::Internal(message)) => message.as_str(),
        DbErr::Query(RuntimeErr::SqlxError(source))
        | DbErr::Exec(RuntimeErr::SqlxError(source)) => &source.to_string(),
        _ => return false,
    };
    let lower = message.to_ascii_lowercase();
    lower.contains("duplicate key") || lower.contains("unique constraint")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_record_not_inserted() {
        assert!(is_unique_violation(&DbErr::RecordNotInserted));
    }

    #[test]
    fn recognizes_internal_text_variants() {
        let pg = DbErr::Query(RuntimeErr::Internal(
            "duplicate key value violates unique constraint uk_test".to_owned(),
        ));
        assert!(is_unique_violation(&pg));

        let sqlite = DbErr::Exec(RuntimeErr::Internal(
            "UNIQUE constraint failed: cargo_user.username".to_owned(),
        ));
        assert!(is_unique_violation(&sqlite));
    }

    #[test]
    fn ignores_unrelated_errors() {
        let error = DbErr::Query(RuntimeErr::Internal("connection reset".to_owned()));
        assert!(!is_unique_violation(&error));
        assert!(!is_unique_violation(&DbErr::RecordNotFound(
            "missing".to_owned()
        )));
    }
}
