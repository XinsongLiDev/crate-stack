//! 集成测试共享支撑。
//!
//! 集中提供测试数据库地址、迁移目录与「软跳过」策略，避免每个测试文件各自
//! 复制一份 `database_url()` 与 `eprintln!("跳过…")` 逻辑——后者曾在没有任何
//! 报错的情况下让 189 个集成测试变成 no-op 却仍计为 passed。
//!
//! 跳过策略：
//! - 默认（本地开发）：数据库不可用时打印提示并跳过，测试计为 passed；
//! - `RSP_TEST_REQUIRE_DB=1`（CI 必须设置）：跳过即 panic，保证红灯可见。

/// 默认测试数据库地址。
pub const DEFAULT_TEST_DATABASE_URL: &str = "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres";

/// 读取测试数据库地址，支持 `RSP_TEST_DATABASE_URL` 覆盖。
pub fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_TEST_DATABASE_URL.to_owned())
}

/// 当前是否要求集成测试必须真实执行。
///
/// `RSP_TEST_REQUIRE_DB` 取 `1` / `true` 时为真；未设置时走本地开发的软跳过。
pub fn database_required() -> bool {
    std::env::var("RSP_TEST_REQUIRE_DB").is_ok_and(|value| is_truthy(&value))
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// 报告一次集成测试跳过。
///
/// 返回 `None` 以便调用方直接 `return`；当 `RSP_TEST_REQUIRE_DB=1` 时改为 panic，
/// 避免「数据库不可用 → 测试静默通过」的假绿灯。
pub fn skip<T>(reason: impl AsRef<str>) -> Option<T> {
    let reason = reason.as_ref();
    if database_required() {
        panic!("集成测试被要求必须执行，但当前无法执行：{reason}");
    }
    eprintln!("{reason}");
    None
}

/// 生成进程内唯一的测试 schema 名。
pub fn unique_schema(prefix: &str, seq: u64) -> String {
    format!("{prefix}_{}_{}", std::process::id(), seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values_are_recognised() {
        for value in ["1", "true", "TRUE", "yes", "On"] {
            assert!(is_truthy(value), "{value} 应识别为真");
        }
        for value in ["0", "false", "", "no"] {
            assert!(!is_truthy(value), "{value} 应识别为假");
        }
    }

    #[test]
    fn default_database_url_matches_docs() {
        assert!(
            DEFAULT_TEST_DATABASE_URL.starts_with("postgres://"),
            "默认测试库必须是 PostgreSQL"
        );
    }
}
