//! 统一响应模型。
//!
//! 约定见 `docs/protocols/http.md`：成功时 `code = "OK"`、`message = "操作成功"`，
//! 失败时 `code` 取稳定错误码，`data` 省略。

use serde::Serialize;
use utoipa::ToSchema;

/// 成功响应的固定错误码。
pub const CODE_OK: &str = "OK";

/// 成功响应的固定提示语。
pub const MESSAGE_OK: &str = "操作成功";

/// 普通接口的统一响应体。
///
/// JSON 字段使用 camelCase，与既有 实现逐字对齐。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiResult<T> {
    /// 稳定错误码，成功为 `OK`。
    pub code: String,
    /// 提示语，成功为 `操作成功`。
    pub message: String,
    /// 请求链路 ID，与响应头 `X-Request-Id` 一致。
    pub request_id: String,
    /// 服务端生成响应的时间，RFC 3339 UTC。
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// 业务数据，失败时省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
}

impl<T> ApiResult<T> {
    /// 构造成功响应。
    pub fn ok(data: T, request_id: impl Into<String>) -> Self {
        Self {
            code: CODE_OK.to_owned(),
            message: MESSAGE_OK.to_owned(),
            request_id: request_id.into(),
            timestamp: crate::time::now(),
            data: Some(data),
        }
    }

    /// 构造失败响应，不带业务数据。
    pub fn fail(
        code: impl Into<String>,
        message: impl Into<String>,
        request_id: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            request_id: request_id.into(),
            timestamp: crate::time::now(),
            data: None,
        }
    }
}

/// 分页响应体，`page` 从 1 开始。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageResult<T> {
    pub items: Vec<T>,
    pub page: u64,
    pub size: u64,
    pub total: u64,
    pub has_next: bool,
}

impl<T> PageResult<T> {
    /// 由总数与当前页数据构造，自动推导 `has_next`。
    pub fn new(items: Vec<T>, page: u64, size: u64, total: u64) -> Self {
        let has_next = size > 0 && page.saturating_mul(size) < total;
        Self {
            items,
            page,
            size,
            total,
            has_next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_next_is_false_on_last_page() {
        let page = PageResult::new(vec![1, 2], 2, 2, 4);
        assert!(!page.has_next);
    }

    #[test]
    fn has_next_is_true_when_more_rows_exist() {
        let page = PageResult::new(vec![1, 2], 1, 2, 5);
        assert!(page.has_next);
    }

    #[test]
    fn failed_response_omits_data() {
        let body = ApiResult::<()>::fail("NOT_FOUND", "资源不存在", "req-1");
        let json = serde_json::to_string(&body).unwrap_or_default();
        assert!(!json.contains("\"data\""));
        assert!(json.contains("\"requestId\""));
        assert!(json.contains("NOT_FOUND"));
    }
}
