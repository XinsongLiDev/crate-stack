//! 请求链路 ID 的类型与常量。
//!
//! 中间件实现位于 `cratestack-api`，本模块只提供跨层共享的类型，避免基础层依赖 axum。

/// 请求头与响应头中承载链路 ID 的字段名。
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// 客户端传入链路 ID 的最大长度（字节）。
pub const REQUEST_ID_MAX_LEN: usize = 128;

/// 请求上下文中的链路 ID。
#[derive(Debug, Clone)]
pub struct RequestId(String);

impl RequestId {
    /// 使用已有值构造；空白、超长或含非法字符的值视为缺失并重新生成。
    ///
    /// 合法值为去除首尾空白后的 1–128 字节 ASCII 字母、数字或 `-`、`_`、`.`，
    /// 避免把客户端任意内容写入日志与响应头。
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let trimmed = value.trim();
        if !is_valid_request_id(trimmed) {
            return Self::generate();
        }
        Self(trimmed.to_owned())
    }

    /// 生成一个新的链路 ID（UUID v4）。
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    /// 取只读字符串。
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 取所有权。
    pub fn into_string(self) -> String {
        self.0
    }
}

/// 判断客户端传入的链路 ID 是否可安全回显与记录。
fn is_valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= REQUEST_ID_MAX_LEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_value_falls_back_to_generated_id() {
        let id = RequestId::new("   ");
        assert!(!id.as_str().trim().is_empty());
        uuid::Uuid::parse_str(id.as_str()).expect("链路 ID 应为 UUID");
        assert_eq!(id.as_str().len(), 36);
    }

    #[test]
    fn existing_value_is_preserved() {
        let id = RequestId::new(" req-1 ");
        assert_eq!(id.as_str(), "req-1");
    }

    #[test]
    fn invalid_values_fall_back_to_generated_id() {
        for value in [
            "bad value",
            "bad\nvalue",
            "bad/value",
            "中文",
            &"a".repeat(REQUEST_ID_MAX_LEN + 1),
        ] {
            let id = RequestId::new(value);
            assert_ne!(id.as_str(), value);
            uuid::Uuid::parse_str(id.as_str()).expect("非法链路 ID 应回退为 UUID");
        }
    }

    #[test]
    fn allowed_characters_and_max_length_are_preserved() {
        let allowed = "Abc-123_456.789";
        assert_eq!(RequestId::new(allowed).as_str(), allowed);
        let max = "a".repeat(REQUEST_ID_MAX_LEN);
        assert_eq!(RequestId::new(max.clone()).as_str(), max);
    }
}
