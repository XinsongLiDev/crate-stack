//! 请求链路 ID 的类型与常量。
//!
//! 中间件实现位于 `cratestack-api`，本模块只提供跨层共享的类型，避免基础层依赖 axum。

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
}
