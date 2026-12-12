//! 文件摘要工具：SHA-256 十六进制与小写规整。

use std::io::Read;
use std::path::Path;

use rsp_common::{AppError, ErrorCode};
use sha2::{Digest, Sha256};

/// 读取缓冲大小。
const BUFFER_SIZE: usize = 64 * 1024;

/// 计算文件 SHA-256（小写十六进制）。
pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    let mut file = std::fs::File::open(path).map_err(|error| {
        tracing::error!(path = %path.display(), error = %error, "读取文件失败");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER_SIZE];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            tracing::error!(path = %path.display(), error = %error, "读取文件失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 计算字节摘要（小写十六进制）。
pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// 从 `.sha256` 侧车文本解析摘要：取首个 64 位十六进制字段，忽略文件名部分。
pub fn parse_checksum_text(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|token| token.len() == 64 && token.chars().all(|value| value.is_ascii_hexdigit()))
        .map(|token| token.to_ascii_lowercase())
}

/// 规整摘要：去空白、转小写，非 64 位十六进制返回 None。
pub fn normalize_sha256(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim().to_ascii_lowercase();
    if value.len() == 64 && value.chars().all(|item| item.is_ascii_hexdigit()) {
        Some(value)
    } else {
        None
    }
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
