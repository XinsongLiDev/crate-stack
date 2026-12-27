//! 文件摘要工具：SHA-256 十六进制与小写规整。

use std::path::Path;

use cratestack_common::AppError;
use sha2::{Digest, Sha256};

/// 计算文件 SHA-256（小写十六进制）。
///
/// 顺序读实现统一在 [cratestack_infra::storage::sha256_file]，rustup 侧只保留这层
/// 领域内可调用的入口，避免各域各写一份缓冲循环。
pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

/// 计算字节摘要（小写十六进制）。
pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// 从 `.sha256` 侧车文本解析摘要：取首个 64 位十六进制字段，忽略文件名部分。
pub fn parse_checksum_text(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|token| hex::decode(token).is_ok_and(|bytes| bytes.len() == 32))
        .map(|token| token.to_ascii_lowercase())
}

/// 规整摘要：去空白、转小写，非 64 位十六进制返回 None。
pub fn normalize_sha256(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim().to_ascii_lowercase();
    if hex::decode(&value).is_ok_and(|bytes| bytes.len() == 32) {
        Some(value)
    } else {
        None
    }
}

/// 规整摘要文本（宽松版）：空白转 None，其余 trim + 小写；用于库内比较，不校验长度。
pub fn normalize_hash(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_checksum_text_reads_first_hash() {
        let hash = "3".repeat(64);
        assert_eq!(
            parse_checksum_text(&format!(
                "{hash}  rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\n"
            )),
            Some(hash.clone())
        );
        assert_eq!(parse_checksum_text(&hash), Some(hash));
        assert_eq!(parse_checksum_text("not-a-hash"), None);
        assert_eq!(parse_checksum_text(""), None);
    }

    #[test]
    fn normalize_sha256_rejects_short_values() {
        assert_eq!(normalize_sha256(Some("abc")), None);
        assert_eq!(
            normalize_sha256(Some(&"A".repeat(64))),
            Some("a".repeat(64))
        );
    }
}
