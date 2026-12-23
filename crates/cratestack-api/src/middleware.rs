//! 通用中间件：请求链路 ID 注入与单请求超时。

use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::Request;
use axum::http::HeaderName;
use axum::response::Response;
use cratestack_common::{REQUEST_ID_HEADER, RequestId};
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
