//! Webhook 请求签名：基于 `sha2` 手写 HMAC-SHA256（RFC 2104）。
//!
//! 仓库离线环境无法新增 `hmac` 依赖，签名只用已有的 `sha2` 与 `hex` 实现，
//! 算法与标准 HMAC-SHA256 完全一致：`HMAC(K, m) = H((K' ^ opad) || H((K' ^ ipad) || m))`。

use sha2::{Digest, Sha256};

/// 签名算法前缀，与 `X-RSP-Signature` 请求头一起使用。
pub const SIGNATURE_PREFIX: &str = "sha256=";
/// 签名请求头名称。
pub const SIGNATURE_HEADER: &str = "X-RSP-Signature";
/// 事件类型请求头名称。
pub const EVENT_HEADER: &str = "X-RSP-Event";
/// 投递 ID 请求头名称。
pub const DELIVERY_HEADER: &str = "X-RSP-Delivery";
/// 事件时间戳请求头名称。
pub const TIMESTAMP_HEADER: &str = "X-RSP-Timestamp";

/// SHA-256 分组长度。
const BLOCK_SIZE: usize = 64;

/// 计算 HMAC-SHA256，返回小写十六进制串（不带前缀）。
pub fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> String {
    let mut key = [0u8; BLOCK_SIZE];
    if secret.len() > BLOCK_SIZE {
        let digest = Sha256::digest(secret);
        key[..digest.len()].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }

    let mut inner_pad = [0x36u8; BLOCK_SIZE];
    let mut outer_pad = [0x5cu8; BLOCK_SIZE];
    for index in 0..BLOCK_SIZE {
        inner_pad[index] ^= key[index];
        outer_pad[index] ^= key[index];
    }

    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    hex::encode(outer.finalize())
}

/// 生成 `X-RSP-Signature` 取值：`sha256=<hex>`。
pub fn signature_header(secret: &str, timestamp: &str, body: &str) -> String {
    let payload = format!("{timestamp}.{body}");
    format!(
        "{SIGNATURE_PREFIX}{}",
        hmac_sha256_hex(secret.as_bytes(), payload.as_bytes())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231 测试向量 1 与 2，用来确认手写实现与标准 HMAC-SHA256 一致。
    #[test]
    fn matches_rfc4231_vectors() {
        let key = [0x0bu8; 20];
        assert_eq!(
            hmac_sha256_hex(&key, b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );

        let key = b"Jefe";
        assert_eq!(
            hmac_sha256_hex(key, b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let key = [0xaau8; 20];
        let data = [0xddu8; 50];
        assert_eq!(
            hmac_sha256_hex(&key, &data),
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"
        );
    }

    /// 超过分组长度的密钥必须先哈希。
    #[test]
    fn long_key_is_hashed_first() {
        let long_key = [0xaau8; 131];
        let expected = hmac_sha256_hex(
            &Sha256::digest(long_key),
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            hmac_sha256_hex(
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            expected
        );
    }

    /// 签名头带 `sha256=` 前缀，且对时间戳敏感。
    #[test]
    fn signature_header_binds_timestamp() {
        let first = signature_header("secret-secret-1234", "1700000000", "{\"a\":1}");
        assert!(first.starts_with(SIGNATURE_PREFIX));
        assert_eq!(first.len(), SIGNATURE_PREFIX.len() + 64);
        let second = signature_header("secret-secret-1234", "1700000001", "{\"a\":1}");
        assert_ne!(first, second);
    }
}
