//! Webhook 请求签名：标准 HMAC-SHA256（RFC 2104，hmac crate）。
//!
//! 签名串为 HMAC(K, "{timestamp}.{body}")，结果以 sha256=<hex> 放进 X-CrateStack-Signature
//! 请求头，接收方用同一密钥重算后做常量时间比较即可校验。

use cratestack_common::error::{AppError, ErrorCode};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// 签名算法前缀，与 X-CrateStack-Signature 请求头一起使用。
pub const SIGNATURE_PREFIX: &str = "sha256=";
/// 签名请求头名称。
pub const SIGNATURE_HEADER: &str = "X-CrateStack-Signature";
/// 事件类型请求头名称。
pub const EVENT_HEADER: &str = "X-CrateStack-Event";
/// 投递 ID 请求头名称。
pub const DELIVERY_HEADER: &str = "X-CrateStack-Delivery";
/// 事件时间戳请求头名称。
pub const TIMESTAMP_HEADER: &str = "X-CrateStack-Timestamp";

/// 计算 HMAC-SHA256，返回小写十六进制串（不带前缀）。
pub fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> Result<String, AppError> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    mac.update(message);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

/// 生成 X-CrateStack-Signature 取值：sha256=<hex>。
pub fn signature_header(secret: &str, timestamp: &str, body: &str) -> Result<String, AppError> {
    let payload = format!("{timestamp}.{body}");
    Ok(format!(
        "{SIGNATURE_PREFIX}{}",
        hmac_sha256_hex(secret.as_bytes(), payload.as_bytes())?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    /// RFC 4231 测试向量 1、2、3，用来确认签名结果与标准 HMAC-SHA256 一致。
    #[test]
    fn matches_rfc4231_vectors() {
        let key = [0x0bu8; 20];
        assert_eq!(
            hmac_sha256_hex(&key, b"Hi There").expect("计算签名应成功"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );

        let key = b"Jefe";
        assert_eq!(
            hmac_sha256_hex(key, b"what do ya want for nothing?").expect("计算签名应成功"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let key = [0xaau8; 20];
        let data = [0xddu8; 50];
        assert_eq!(
            hmac_sha256_hex(&key, &data).expect("计算签名应成功"),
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
        )
        .expect("计算签名应成功");
        assert_eq!(
            hmac_sha256_hex(
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )
            .expect("计算签名应成功"),
            expected
        );
    }

    /// 签名头带 sha256= 前缀，且对时间戳敏感。
    #[test]
    fn signature_header_binds_timestamp() {
        let first = signature_header("secret-secret-1234", "1700000000", "{\"a\":1}")
            .expect("生成签名头应成功");
        assert!(first.starts_with(SIGNATURE_PREFIX));
        assert_eq!(first.len(), SIGNATURE_PREFIX.len() + 64);
        let second = signature_header("secret-secret-1234", "1700000001", "{\"a\":1}")
            .expect("生成签名头应成功");
        assert_ne!(first, second);
    }
}
