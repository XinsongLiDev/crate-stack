//! sparse index 条件请求与响应构造。
//!
//! 对应 Java `CargoIndexHttpCache`：强 ETag（正文 SHA-256）、Last-Modified 截断到秒，
//! 命中 `If-None-Match` / `If-Modified-Since` 返回 304。

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

/// sparse index 响应媒体类型。
pub const CARGO_INDEX_MEDIA_TYPE: &str = "text/plain; charset=utf-8";

/// 索引快照：正文、ETag、最后修改时间与生成时间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoIndexSnapshot {
    /// 索引正文，每行一个 JSON 对象，以换行结尾。
    pub body: String,
    /// 强 ETag，形如 `"<sha256>"`。
    pub etag: String,
    /// 索引对应的最大版本更新时间，已截断到秒。
    pub last_modified: DateTime<Utc>,
    /// 本次构建时间。
    pub generated_at: DateTime<Utc>,
}

impl CargoIndexSnapshot {
    /// 由正文与时间构造快照，自动计算 ETag 并截断时间到秒。
    pub fn new(
        body: String,
        last_modified: Option<DateTime<Utc>>,
        generated_at: DateTime<Utc>,
    ) -> Self {
        let etag = build_etag(&body);
        let last_modified = truncate_to_seconds(last_modified.unwrap_or(generated_at));
        Self {
            body,
            etag,
            last_modified,
            generated_at,
        }
    }
}

/// 计算强 ETag：`"` + 正文 SHA-256 十六进制 + `"`。
pub fn build_etag(body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    format!("\"{}\"", hex::encode(hasher.finalize()))
}

/// 判断请求条件是否命中缓存。
///
/// 按 RFC 9110：请求带 `If-None-Match` 时忽略 `If-Modified-Since`。
pub fn is_not_modified(
    if_none_match: Option<&str>,
    if_modified_since: Option<&str>,
    etag: &str,
    last_modified: DateTime<Utc>,
) -> bool {
    if let Some(value) = if_none_match.filter(|value| !value.trim().is_empty()) {
        return matches_etag(value, etag);
    }
    let Some(value) = if_modified_since.filter(|value| !value.trim().is_empty()) else {
        return false;
    };
    match parse_http_date(value.trim()) {
        Some(since) => truncate_to_seconds(last_modified) <= truncate_to_seconds(since),
        None => false,
    }
}

/// ETag 列表匹配：支持逗号分隔、`*` 与 `W/` 弱校验前缀。
pub fn matches_etag(header_value: &str, etag: &str) -> bool {
    header_value.split(',').any(|candidate| {
        let normalized = candidate.trim();
        if normalized == "*" {
            return true;
        }
        let normalized = normalized
            .strip_prefix("W/")
            .map(str::trim)
            .unwrap_or(normalized);
        normalized == etag
    })
}

/// 解析 RFC 1123 日期；非法输入返回 None。
pub fn parse_http_date(value: &str) -> Option<DateTime<Utc>> {
    httpdate::parse_http_date(value)
        .ok()
        .map(DateTime::<Utc>::from)
}

/// 格式化 RFC 1123 日期。
pub fn format_http_date(value: DateTime<Utc>) -> String {
    httpdate::fmt_http_date(value.into())
}

/// 截断到秒，与 HTTP 日期精度对齐。
fn truncate_to_seconds(value: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(value.timestamp(), 0).unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(seconds, 0).single().expect("时间应有效")
    }

    #[test]
    fn etag_wraps_sha256_in_quotes() {
        let etag = build_etag("hello");
        assert_eq!(
            etag,
            "\"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\""
        );
    }

    #[test]
    fn if_none_match_wins_over_if_modified_since() {
        let etag = build_etag("body");
        assert!(is_not_modified(
            Some(&etag),
            Some("Thu, 01 Jan 1970 00:00:00 GMT"),
            &etag,
            at(1_000)
        ));
        assert!(!is_not_modified(
            Some("\"other\""),
            Some("Thu, 01 Jan 2030 00:00:00 GMT"),
            &etag,
            at(1_000)
        ));
    }

    #[test]
    fn etag_matching_accepts_weak_and_star() {
        let etag = "\"abc\"";
        assert!(matches_etag("W/\"abc\"", etag));
        assert!(matches_etag("*", etag));
        assert!(matches_etag("\"x\", \"abc\"", etag));
        assert!(!matches_etag("\"x\"", etag));
    }

    #[test]
    fn if_modified_since_hit_when_not_newer() {
        let since = format_http_date(at(2_000));
        assert!(is_not_modified(None, Some(&since), "\"abc\"", at(2_000)));
        assert!(is_not_modified(None, Some(&since), "\"abc\"", at(1_000)));
        assert!(!is_not_modified(None, Some(&since), "\"abc\"", at(3_000)));
    }

    #[test]
    fn invalid_date_is_not_modified_miss() {
        assert!(!is_not_modified(
            None,
            Some("not-a-date"),
            "\"abc\"",
            at(1_000)
        ));
    }

    #[test]
    fn snapshot_truncates_last_modified_to_seconds() {
        let generated = Utc
            .timestamp_opt(1_700_000_000, 500_000_000)
            .single()
            .expect("时间应有效");
        let snapshot = CargoIndexSnapshot::new("body\n".to_owned(), None, generated);
        assert_eq!(snapshot.last_modified.timestamp_subsec_nanos(), 0);
        assert_eq!(snapshot.last_modified.timestamp(), generated.timestamp());
    }
}
