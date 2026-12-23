//! 数据库错误分类。
//!
//! 统一判断「唯一约束冲突」，供各 crate 复用。判定只读取驱动给出的结构化错误信息
//! （`sqlx::error::DatabaseError::is_unique_violation()` 与 SQLSTATE / SQLite 扩展码），
//! 不依赖错误文本，避免 PostgreSQL 与 SQLite 的文本差异导致漏判。

use std::ops::Deref;

use sea_orm::{DbErr, RuntimeErr, SqlErr};

/// PostgreSQL 唯一约束冲突的 SQLSTATE。
const POSTGRES_UNIQUE_VIOLATION: &str = "23505";
/// SQLite 唯一约束冲突的扩展码（`SQLITE_CONSTRAINT_UNIQUE`）。
const SQLITE_UNIQUE_VIOLATION: &str = "2067";
/// SQLite 主键约束冲突的扩展码（`SQLITE_CONSTRAINT_PRIMARYKEY`）。
const SQLITE_PRIMARY_KEY_VIOLATION: &str = "1555";

/// 判断数据库错误是否为锁等待 / 写冲突导致的繁忙错误。
///
/// SQLite：主错误码 `5`（`SQLITE_BUSY`）与 `6`（`SQLITE_LOCKED`），扩展码低 8 位为主码
/// （例如 `517` = `SQLITE_BUSY_SNAPSHOT`）；PostgreSQL：`55P03`（`lock_not_available`）。
/// 只读结构化错误码，不依赖错误文本。
pub fn is_database_busy(error: &DbErr) -> bool {
    let source = match error {
        DbErr::Conn(RuntimeErr::SqlxError(source))
        | DbErr::Exec(RuntimeErr::SqlxError(source))
        | DbErr::Query(RuntimeErr::SqlxError(source)) => source,
        _ => return false,
    };
    let sea_orm::sqlx::Error::Database(database_error) = source.deref() else {
        return false;
    };
    let Some(code) = database_error.code() else {
        return false;
    };
    if code.as_ref() == "55P03" {
        return true;
    }
    code.parse::<i64>()
        .map(|value| matches!(value & 0xFF, 5 | 6))
        .unwrap_or(false)
}

/// 判断数据库错误是否为唯一键 / 主键冲突。
///
/// 优先使用 SQLx 驱动的结构化分类 `is_unique_violation()`，驱动未识别时回退到
/// SQLSTATE `23505` 与 SQLite 扩展码 `2067` / `1555`。
/// `DbErr::RecordNotInserted` 是 SeaORM 插入冲突时返回的摘要错误，同样视为唯一冲突。
/// 不匹配任何错误文本，`RuntimeErr::Internal` 中形如 `duplicate key` 的描述不会被误判。
pub fn is_unique_violation(error: &DbErr) -> bool {
    if matches!(error, DbErr::RecordNotInserted) {
        return true;
    }
    if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) {
        return true;
    }
    let source = match error {
        DbErr::Conn(RuntimeErr::SqlxError(source))
        | DbErr::Exec(RuntimeErr::SqlxError(source))
        | DbErr::Query(RuntimeErr::SqlxError(source)) => source,
        _ => return false,
    };
    let sea_orm::sqlx::Error::Database(database_error) = source.deref() else {
        return false;
    };
    if database_error.is_unique_violation() {
        return true;
    }
    matches!(
        database_error.code().as_deref(),
        Some(POSTGRES_UNIQUE_VIOLATION | SQLITE_UNIQUE_VIOLATION | SQLITE_PRIMARY_KEY_VIOLATION)
    )
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::error::Error as StdError;
    use std::fmt;
    use std::sync::Arc;

    use sea_orm::sqlx::error::{DatabaseError, ErrorKind};

    use super::*;

    /// 测试用的 SQLx 数据库错误：只暴露结构化分类与错误码。
    #[derive(Debug)]
    struct MockDatabaseError {
        code: Option<&'static str>,
        unique_kind: bool,
    }

    impl fmt::Display for MockDatabaseError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("mock database error")
        }
    }

    impl StdError for MockDatabaseError {}

    impl DatabaseError for MockDatabaseError {
        fn message(&self) -> &str {
            "mock database error"
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            self.code.map(Cow::Borrowed)
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            if self.unique_kind {
                ErrorKind::UniqueViolation
            } else {
                ErrorKind::Other
            }
        }
    }

    fn sqlx_error(code: Option<&'static str>, unique_kind: bool) -> DbErr {
        let error =
            sea_orm::sqlx::Error::Database(Box::new(MockDatabaseError { code, unique_kind }));
        DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
    }

    #[test]
    fn recognizes_record_not_inserted() {
        assert!(is_unique_violation(&DbErr::RecordNotInserted));
    }

    #[test]
    fn recognizes_sqlx_unique_violation_kind() {
        assert!(is_unique_violation(&sqlx_error(None, true)));
    }

    #[test]
    fn falls_back_to_sqlstate_and_sqlite_codes() {
        assert!(is_unique_violation(&sqlx_error(Some("23505"), false)));
        assert!(is_unique_violation(&sqlx_error(Some("2067"), false)));
        assert!(is_unique_violation(&sqlx_error(Some("1555"), false)));
    }

    #[test]
    fn ignores_other_database_errors() {
        assert!(!is_unique_violation(&sqlx_error(Some("23503"), false)));
        assert!(!is_unique_violation(&sqlx_error(None, false)));
    }

    #[test]
    fn ignores_english_error_text() {
        let error = DbErr::Query(RuntimeErr::Internal(
            "duplicate key value violates unique constraint uk_test".to_owned(),
        ));
        assert!(!is_unique_violation(&error));
        let sqlite = DbErr::Exec(RuntimeErr::Internal(
            "UNIQUE constraint failed: cargo_user.username".to_owned(),
        ));
        assert!(!is_unique_violation(&sqlite));
    }

    #[test]
    fn ignores_non_database_errors() {
        assert!(!is_unique_violation(&DbErr::RecordNotFound(
            "missing".to_owned()
        )));
        assert!(!is_unique_violation(&DbErr::Custom("conflict".to_owned())));
    }

    #[test]
    fn recognizes_database_busy_codes() {
        assert!(is_database_busy(&sqlx_error(Some("5"), false)));
        assert!(is_database_busy(&sqlx_error(Some("6"), false)));
        assert!(is_database_busy(&sqlx_error(Some("517"), false)));
        assert!(is_database_busy(&sqlx_error(Some("55P03"), false)));
        assert!(!is_database_busy(&sqlx_error(Some("23505"), false)));
        assert!(!is_database_busy(&sqlx_error(None, false)));
        assert!(!is_database_busy(&DbErr::RecordNotFound(
            "missing".to_owned()
        )));
    }
}
