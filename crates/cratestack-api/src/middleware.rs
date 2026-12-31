//! 通用中间件：请求链路 ID 注入与单请求超时。

use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::Request;
use axum::http::{HeaderName, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use cratestack_common::{AppError, ErrorCode, REQUEST_ID_HEADER, RequestId};
use tower::{Layer, Service};

tokio::task_local! {
    /// 当前请求的链路 ID，供 `IntoResponse` 实现读取。
    static CURRENT_REQUEST_ID: RequestId;
}

/// 取当前请求的链路 ID；不在请求上下文中时临时生成一个。
pub fn current_request_id() -> RequestId {
    CURRENT_REQUEST_ID
        .try_with(Clone::clone)
        .unwrap_or_else(|_| RequestId::generate())
}

/// 提取器拒绝响应的最大可读长度；Axum 的拒绝文本很短，超过说明不是提取器拒绝。
const REJECTION_BODY_LIMIT: usize = 64 * 1024;

/// 提取器拒绝细节写入响应消息时的最大字符数。
const REJECTION_DETAIL_MAX_CHARS: usize = 256;

/// 把 Axum 提取器（`Json` / `Query` / `Path` 等）的纯文本拒绝统一成项目错误模型。
///
/// 业务处理器大量直接使用 `Json<T>`、`Query<T>`、`Path<T>`，其拒绝响应默认是
/// `text/plain` 且不带 `requestId`。这里在请求链路 ID 作用域内按状态码与媒体类型识别
/// 这类响应：管理端接口改成统一 `ApiResult` JSON 错误体，Cargo 协议接口改成
/// `{"errors":[{"detail":"..."}]}` 原生错误体。
pub async fn normalize_extractor_rejections(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let response = next.run(req).await;
    if !path.starts_with("/api/") || !is_extractor_rejection_status(response.status()) {
        return response;
    }
    let is_plain_text = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/plain"));
    if !is_plain_text {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = match axum::body::to_bytes(body, REJECTION_BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(%error, path = %path, "读取提取器拒绝响应失败");
            return crate::error::internal_error_response();
        }
    };
    let detail = String::from_utf8_lossy(&bytes).trim().to_owned();
    let message = rejection_message(parts.status, &detail);
    tracing::warn!(
        status = parts.status.as_u16(),
        path = %path,
        detail = %detail,
        "请求参数提取失败"
    );
    if is_cargo_native_path(&path) {
        let body = cratestack_cargo::CargoErrorResponse::new(message);
        return (parts.status, axum::Json(body)).into_response();
    }
    crate::error::render_with_status(
        &AppError::with_message(ErrorCode::ValidationFailed, message),
        parts.status,
    )
}

/// 判断状态码是否可能来自请求提取器拒绝。
fn is_extractor_rejection_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_REQUEST
            | StatusCode::PAYLOAD_TOO_LARGE
            | StatusCode::UNSUPPORTED_MEDIA_TYPE
            | StatusCode::UNPROCESSABLE_ENTITY
    )
}

/// 判断路径是否属于需要 Cargo 原生错误体的协议端点。
///
/// `/api/cargo/{registry}/versions` 与 `/api/cargo/{registry}/indexes/rebuild` 是
/// 挂在同一前缀下的管理端接口，仍使用统一 `ApiResult` 错误体。
fn is_cargo_native_path(path: &str) -> bool {
    if !path.starts_with("/api/cargo/") {
        return false;
    }
    let normalized = path.trim_end_matches('/');
    !normalized.ends_with("/versions") && !normalized.ends_with("/indexes/rebuild")
}

/// 将提取器拒绝状态码转成稳定的中文提示，并附带受长度限制的 serde 细节。
fn rejection_message(status: StatusCode, detail: &str) -> String {
    let base = match status {
        StatusCode::PAYLOAD_TOO_LARGE => "请求体超过大小限制",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "请求体媒体类型不受支持",
        StatusCode::UNPROCESSABLE_ENTITY => "请求体字段无法解析",
        _ => "请求参数无法解析",
    };
    let detail = detail.trim();
    if detail.is_empty() {
        return base.to_owned();
    }
    let snippet: String = detail.chars().take(REJECTION_DETAIL_MAX_CHARS).collect();
    format!("{base}: {snippet}")
}

/// 请求链路 ID 中间件层。
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestIdLayer;

impl<S> Layer<S> for RequestIdLayer {
    type Service = RequestIdService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequestIdService { inner }
    }
}

/// 中间件服务实现。
#[derive(Debug, Clone)]
pub struct RequestIdService<S> {
    inner: S,
}

impl<S> Service<Request> for RequestIdService<S>
where
    S: Service<Request, Response = Response> + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request) -> Self::Future {
        let header: HeaderName = HeaderName::from_static(REQUEST_ID_HEADER);
        let request_id = req
            .headers()
            .get(&header)
            .and_then(|value| value.to_str().ok())
            .map(RequestId::new)
            .unwrap_or_else(RequestId::generate);

        req.extensions_mut().insert(request_id.clone());
        let echo = request_id.as_str().to_owned();
        let scope_id = request_id.clone();
        let future = self.inner.call(req);

        Box::pin(async move {
            let mut response = CURRENT_REQUEST_ID.scope(scope_id, future).await?;
            if let Ok(value) = echo.parse() {
                response.headers_mut().insert(header, value);
            }
            Ok(response)
        })
    }
}

/// 单请求超时中间件层。
///
/// 超时后返回统一 408 响应（`REQUEST_TIMEOUT`），而不是直接断开连接。
/// 必须套在 `RequestIdLayer` 之内，超时响应才能带上本次请求的 requestId。
#[derive(Debug, Clone)]
pub struct RequestTimeoutLayer {
    timeout: Duration,
    excluded_prefixes: Vec<&'static str>,
}

impl RequestTimeoutLayer {
    /// 构造超时层。
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            excluded_prefixes: Vec::new(),
        }
    }

    /// 跳过指定路径前缀：这些前缀下的请求由专用的内层超时层负责，
    /// 全局超时不再抢先掐断，避免大文件分片上传被短超时中断。
    pub fn without_paths(mut self, prefixes: impl IntoIterator<Item = &'static str>) -> Self {
        self.excluded_prefixes.extend(prefixes);
        self
    }
}

impl<S> Layer<S> for RequestTimeoutLayer {
    type Service = RequestTimeoutService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequestTimeoutService {
            inner,
            timeout: self.timeout,
            excluded_prefixes: self.excluded_prefixes.clone(),
        }
    }
}

/// 超时中间件服务实现。
#[derive(Debug, Clone)]
pub struct RequestTimeoutService<S> {
    inner: S,
    timeout: Duration,
    excluded_prefixes: Vec<&'static str>,
}

impl<S> RequestTimeoutService<S> {
    /// 判断某个路径是否由本层负责计时；命中跳过前缀时直接放行。
    pub fn applies_to(&self, path: &str) -> bool {
        !self
            .excluded_prefixes
            .iter()
            .any(|prefix| path.starts_with(*prefix))
    }
}

impl<S> Service<Request> for RequestTimeoutService<S>
where
    S: Service<Request, Response = Response> + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let timeout = self.timeout;
        // 跳过前缀（如分片上传）直接放行，由该前缀自己的超时层计时。
        let skip = !self.applies_to(req.uri().path());
        let future = self.inner.call(req);
        if skip {
            return Box::pin(future);
        }
        Box::pin(async move {
            match tokio::time::timeout(timeout, future).await {
                Ok(result) => result,
                Err(_) => Ok(crate::error::timeout_response()),
            }
        })
    }
}
