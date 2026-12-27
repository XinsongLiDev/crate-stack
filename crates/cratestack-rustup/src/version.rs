//! rustup 版本与 channel 标识的唯一规则实现。
//!
//! 本模块是「Rust 版本」口径的单一来源。合法输入只有三类形态：
//!
//! - 滚动 channel：`stable`、`beta`、`nightly`；
//! - 日期化 channel：`stable-2024-01-01`；
//! - 精确版本：`1.99.0`、`1.99.0-nightly`（必须数字开头）。
//!
//! 允许字符集统一为 ASCII 字母数字与 `.` `_` `+` `-`，匹配大小写不敏感并统一小写化。
//! `crate::path`（manifest 身份解析）与 `crate::manifest`（manifest 正文解析）都调用这里，
//! 不得再各自维护一套正则或字符集。

use std::sync::LazyLock;

use cratestack_common::{AppError, ErrorCode};
use regex::Regex;

/// 支持的滚动 channel。
pub const ROLLING_CHANNELS: [&str; 3] = ["stable", "beta", "nightly"];

/// 判断是否滚动 channel（大小写不敏感）。
pub fn is_rolling_channel(value: &str) -> bool {
    ROLLING_CHANNELS.contains(&normalize_text(value).as_str())
}

/// 判断是否日期化 channel，形如 `stable-2024-01-01`（大小写不敏感）。
pub fn is_dated_channel(value: &str) -> bool {
    dated_channel_regex().is_some_and(|regex| regex.is_match(&normalize_text(value)))
}

/// 判断是否精确版本，形如 `1.99.0` 或 `1.99.0-nightly`（数字开头）。
///
/// 精确版本必须落在 `MAJOR.MINOR.PATCH` 形态上，而不是「数字开头的任意合法字符集」：
/// 后者会把 `2024-01-01`（日期化 channel 的日期段）误判成版本号，进而让
/// `channel-rust-2024-01-01.toml` 被当成精确版本 manifest。
pub fn is_exact_version(value: &str) -> bool {
    let normalized = normalize_text(value);
    normalized.bytes().all(is_version_char)
        && exact_version_pattern().is_some_and(|regex| regex.is_match(&normalized))
}

/// 校验版本、滚动 channel 或日期化 channel（大小写不敏感）。
pub fn is_valid_version(value: &str) -> bool {
    let normalized = normalize_text(value);
    if normalized.is_empty() {
        return false;
    }
    if !normalized.bytes().all(is_version_char) {
        return false;
    }
    is_rolling_channel(&normalized)
        || is_dated_channel(&normalized)
        || is_exact_version(&normalized)
}

/// 规整版本：去空白、统一小写并校验，不合法返回 `RustupVersionInvalid`。
pub fn normalize_version(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Rust 版本不能为空",
        ));
    }
    let normalized = normalize_text(trimmed);
    if !is_valid_version(&normalized) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Rust 版本格式不合法",
        ));
    }
    Ok(normalized)
}

/// 发布目录版本号规整：只有一个小数点时补 `.0`（如 `1.75` → `1.75.0`）。
pub fn normalize_short_version(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed
        .chars()
        .filter(|character| *character == '.')
        .count()
        == 1
    {
        format!("{trimmed}.0")
    } else {
        trimmed.to_owned()
    }
}

/// 从自由文本里提取精确版本，例如 `"1.75.0 (abcdef 2024-01-01)"` → `"1.75.0"`。
///
/// manifest 的 `pkg.rust.version` 带括号内的提交号与日期，不能直接当版本用；
/// 提取结果必须通过同一套 `is_exact_version` 校验。
pub fn extract_version(text: &str) -> Option<String> {
    let matched = version_in_text_pattern()?.find(text)?;
    let candidate = matched.as_str();
    is_exact_version(candidate).then_some(normalize_text(candidate))
}

/// 在自由文本里搜索精确版本：同上形态，但允许前后有其它内容。
fn version_in_text_pattern() -> Option<&'static Regex> {
    static REGEX: LazyLock<Result<Regex, String>> = LazyLock::new(|| {
        Regex::new(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9a-zA-Z._-]+)?")
            .map_err(|error| format!("version in text pattern: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 版本提取正则无法编译");
            None
        }
    }
}

/// 统一小写化的文本形式。
fn normalize_text(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// 版本允许的字符：ASCII 字母数字与 `.` `_` `+` `-`。
fn is_version_char(character: u8) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, b'.' | b'_' | b'+' | b'-')
}

fn dated_channel_regex() -> Option<&'static Regex> {
    static REGEX: LazyLock<Result<Regex, String>> = LazyLock::new(|| {
        Regex::new(r"^(stable|beta|nightly)-\d{4}-\d{2}-\d{2}$")
            .map_err(|error| format!("dated channel regex: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 日期化通道正则无法编译");
            None
        }
    }
}

/// 整串匹配的精确版本形态：`MAJOR.MINOR.PATCH` 加上可选的 `-`/`+` 后缀。
fn exact_version_pattern() -> Option<&'static Regex> {
    static REGEX: LazyLock<Result<Regex, String>> = LazyLock::new(|| {
        Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9a-zA-Z._-]+)?$")
            .map_err(|error| format!("exact version pattern: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 精确版本正则无法编译");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_samples_cover_three_shapes() {
        for raw in [
            "1.99.0",
            " 1.99.0-nigHTly ",
            "1.75.0",
            "1.75.0-X86_64",
            "1.75.0-beta.1",
            "beta",
            "stable",
            "NIGHTLY",
            "stable-2024-01-01",
            "nightly-2016-04-14",
        ] {
            let normalized = normalize_version(raw).expect("应合法");
            assert_eq!(normalized, normalized.to_ascii_lowercase(), "{raw:?}");
            assert_eq!(normalize_version(&normalized).expect("应幂等"), normalized);
            assert!(is_valid_version(raw), "{raw:?} 应判为合法");
        }
    }

    #[test]
    fn invalid_samples_are_rejected() {
        for raw in [
            "",
            "   ",
            "版本",
            "1.0/2",
            "1.0 2",
            "v1.0",
            "-1.0",
            "1.0@2",
            "stable-2024-1-1",
            "channel-rust-stable",
        ] {
            let error = normalize_version(raw).expect_err("应被拒绝");
            assert_eq!(
                error.code(),
                ErrorCode::CargoExportFileNameInvalid,
                "{raw:?}"
            );
            assert!(!is_valid_version(raw), "{raw:?} 应判为非法");
        }
        // 空串的提示语与格式错误区分开，便于前端提示。
        assert_eq!(
            normalize_version("  ").expect_err("应被拒绝").message(),
            "Rust 版本不能为空"
        );
    }

    #[test]
    fn kind_predicates_are_mutually_exclusive_enough() {
        assert!(is_rolling_channel(" beta "));
        assert!(!is_rolling_channel("beta-2024-01-01"));
        assert!(is_dated_channel("stable-2024-01-01"));
        assert!(!is_dated_channel("stable"));
        assert!(is_exact_version("1.99.0-nightly"));
        assert!(!is_exact_version("stable"));
        assert!(!is_exact_version(""));
    }

    #[test]
    fn extract_version_reads_manifest_text() {
        assert_eq!(
            extract_version("1.75.0 (abcdef 2024-01-01)").as_deref(),
            Some("1.75.0")
        );
        assert_eq!(
            extract_version("1.99.0-NIGHTLY").as_deref(),
            Some("1.99.0-nightly")
        );
        assert_eq!(extract_version("1.75").as_deref(), None);
        assert_eq!(extract_version("stable").as_deref(), None);
    }
}
