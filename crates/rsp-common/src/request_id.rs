//! 请求链路 ID 的类型与常量。
//!
//! 中间件实现位于 `rsp-api`，本模块只提供跨层共享的类型，避免基础层依赖 axum。

/// 请求头与响应头中承载链路 ID 的字段名。
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// 请求上下文中的链路 ID。
#[derive(Debug, Clone)]
pub struct RequestId(String);

impl RequestId {
    /// 使用已有值构造，空值视为缺失并重新生成。
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Self::generate();
        }
        Self(trimmed.to_owned())
    }

    /// 生成一个新的链路 ID。
    ///
    /// 该值只用于链路追踪，不参与安全判定，因此不要求密码学随机源。
    pub fn generate() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let pid = std::process::id();
        Self(format!("{nanos:032x}{pid:08x}"))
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
    }

    #[test]
    fn existing_value_is_preserved() {
        let id = RequestId::new(" req-1 ");
        assert_eq!(id.as_str(), "req-1");
    }
}
