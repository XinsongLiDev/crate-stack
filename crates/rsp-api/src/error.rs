//! `AppError` 到 HTTP 响应的映射。
//!
//! 协议见 `docs/protocols/http.md`：统一响应体、`requestId` 与响应头 `X-Request-Id` 一致，
//! 失败时省略 `data`，并记录内部诊断信息到日志。
//!
//! `AppError` 定义在 `rsp-common`，不依赖 axum；本 crate 用 newtype `ApiError` 实现
//! `IntoResponse`，从而让「只有 `rsp-api` 依赖 axum」这条边界成立。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rsp_common::{ApiResult, AppError, ErrorCode};

use crate::middleware::current_request_id;

/// handler 返回值中使用的错误类型。
#[derive(Debug)]
pub struct ApiError(pub AppError);

impl ApiError {
    /// 使用错误码构造，消息取默认值。
    pub fn new(code: ErrorCode) -> Self {
        Self(AppError::new(code))
    }

    /// 使用错误码与自定义提示语构造。
    pub fn with_message(code: ErrorCode, message: impl Into<String>) -> Self {
        Self(AppError::with_message(code, message))
    }

    /// 取内部错误。
    pub fn inner(&self) -> &AppError {
        &self.0
    }
}

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        Self(error)
    }
}

impl From<ErrorCode> for ApiError {
    fn from(code: ErrorCode) -> Self {
        Self(AppError::new(code))
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ApiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&self.0)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        render(&self.0)
    }
}

/// 渲染统一错误响应。
pub fn render(error: &AppError) -> Response {
    let request_id = current_request_id();
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

    if let Some(source) = std::error::Error::source(error) {
        tracing::error!(
            code = error.code().as_code(),
            status = status.as_u16(),
            request_id = request_id.as_str(),
            error = %source,
            "请求处理失败"
        );
    } else {
        tracing::warn!(
            code = error.code().as_code(),
            status = status.as_u16(),
            request_id = request_id.as_str(),
            message = error.message(),
            "请求被拒绝"
        );
    }

    let body = error.to_body(&request_id);
    (status, Json(body)).into_response()
}

/// 未匹配路由的统一 404 响应。
pub async fn not_found() -> Response {
    render(&AppError::new(ErrorCode::ArtifactFileNotFound))
}

/// 方法不允许的统一 405 响应。
pub async fn method_not_allowed() -> Response {
    render(&AppError::new(ErrorCode::HttpMethodNotAllowed))
}

/// 请求处理超时的统一 408 响应。
pub fn timeout_response() -> Response {
    let request_id = current_request_id();
    tracing::warn!(request_id = request_id.as_str(), "请求处理超时");
    let body: ApiResult<()> = ApiResult::fail(
        ErrorCode::RequestTimeout.as_code().to_string(),
        ErrorCode::RequestTimeout.default_message(),
        request_id.as_str(),
    );
    (StatusCode::REQUEST_TIMEOUT, Json(body)).into_response()
}

/// panic 捕获后的统一 500 响应。
pub fn internal_error_response() -> Response {
    let request_id = current_request_id();
    tracing::error!(request_id = request_id.as_str(), "请求处理发生 panic");
    let body: ApiResult<()> = ApiResult::fail(
        ErrorCode::InternalError.as_code().to_string(),
        ErrorCode::InternalError.default_message(),
        request_id.as_str(),
    );
    (StatusCode::INTERNAL_SERVER_ERROR, Json(body)).into_response()
}
