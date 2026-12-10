//! 统一错误模型。
//!
//! `AppError` 是全部业务错误的唯一出口，负责映射到稳定错误码与 HTTP 状态码，
//! 并渲染为统一响应体。协议见 `docs/protocols/http.md` 与 `docs/protocols/errors.md`。

pub mod code;

pub use code::ErrorCode;

use crate::api::ApiResult;
use crate::request_id::RequestId;

/// 应用错误。
#[derive(Debug)]
pub struct AppError {
    code: ErrorCode,
    /// 对外可见的提示语，为空时回退到错误码默认消息。
    message: Option<String>,
    /// 内部诊断信息，仅写日志，不返回客户端。
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl AppError {
    /// 使用错误码构造，消息取默认值。
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
            source: None,
        }
    }

    /// 使用错误码与自定义提示语构造。
    pub fn with_message(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: Some(message.into()),
            source: None,
        }
    }

    /// 附加内部诊断信息。
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// 错误码。
    pub fn code(&self) -> ErrorCode {
        self.code
    }

    /// HTTP 状态码。
    pub fn status(&self) -> u16 {
        self.code.status()
    }

    /// 对外提示语。
    pub fn message(&self) -> &str {
        self.message
            .as_deref()
            .unwrap_or_else(|| self.code.default_message())
    }

    /// 渲染为统一响应体，`data` 省略。
    pub fn to_body(&self, request_id: &RequestId) -> ApiResult<()> {
        ApiResult::fail(
            self.code.as_code().to_string(),
            self.message(),
            request_id.as_str(),
        )
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_code(), self.message())
    }
}

impl std::error::Error for AppError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|err| err as &(dyn std::error::Error + 'static))
    }
}

impl From<ErrorCode> for AppError {
    fn from(code: ErrorCode) -> Self {
        Self::new(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 旧英文码到新数值码的映射（仅测试使用，来源见 docs/protocols/errors.md）。
    fn map_code(old: &str) -> u16 {
        let rows = include_str!("../../../../docs/protocols/errors.md");
        for line in rows.lines() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() >= 5
                && cells[4].split('、').any(|part| {
                    part.split_whitespace()
                        .any(|name| name.trim_matches('`') == old)
                })
            {
                return cells[1].parse().unwrap_or(0);
            }
        }
        0
    }

    #[test]
    fn status_follows_error_code() {
        let err = AppError::new(ErrorCode::ArtifactNotFound);
        assert_eq!(err.status(), 404);
        assert_eq!(err.code().as_code(), map_code("ARTIFACT_NOT_FOUND"));
    }

    #[test]
    fn custom_message_overrides_default() {
        let err = AppError::with_message(ErrorCode::ValidationFailed, "crate 名称不合法");
        assert_eq!(err.message(), "crate 名称不合法");
    }

    #[test]
    fn body_omits_data_and_keeps_request_id() {
        let err = AppError::new(ErrorCode::AdminUnauthorized);
        let body = err.to_body(&RequestId::new("req-9"));
        let json = serde_json::to_value(&body).unwrap_or(serde_json::Value::Null);
        assert_eq!(json["code"], map_code("ADMIN_UNAUTHORIZED").to_string());
        assert_eq!(json["requestId"], "req-9");
        assert!(json.get("data").is_none());
    }
}
