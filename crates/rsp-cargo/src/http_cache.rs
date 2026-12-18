//! sparse index 条件请求与响应构造。
//!
//! `CargoIndexHttpCache`：强 ETag（正文 SHA-256）、Last-Modified 截断到秒，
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

/// 截断到秒，与 HTTP 日期精度对齐。
fn truncate_to_seconds(value: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(value.timestamp(), 0).unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn etag_wraps_sha256_in_quotes() {
        let etag = build_etag("hello");
        assert_eq!(
            etag,
            "\"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\""
        );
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
