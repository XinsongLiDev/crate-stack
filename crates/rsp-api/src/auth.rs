//! 管理端认证中间件。
//!
//! 对齐 Java 版 `AdminSecurityFilter`：受保护路径必须先通过共享 token 校验，
//! 失败返回统一错误体（`{code,message,requestId,timestamp}`）与 401 状态码。
//! 与 Java 版的差异：Java 用 RFC 7807 `ProblemDetail`，本仓库统一响应模型见
//! `docs/protocols/http.md`，因此这里复用 `render` 渲染统一错误体。

use std::sync::Arc;
use std::task::{Context, Poll};

use axum::extract::Request;
use axum::http::HeaderName;
use axum::response::Response;
use rsp_platform::AdminAuth;
use tower::{Layer, Service};

use crate::error::render;

/// 受保护路径的匹配模式。
const PROTECTED_PATTERNS: &[&str] = &[
    "/api/admin/**",
    "/api/repositories/**",
    "/api/cargo-repositories/**",
    "/api/rustup-repositories/**",
    "/api/chunk-uploads/**",
    "/api/artifacts/**",
    "/api/jobs/**",
    "/api/proxy-repositories/**",
    "/api/local-scans/**",
    "/api/dashboard/**",
    "/api/system/**",
    "/api/cargo/*/versions",
    "/api/cargo/*/indexes/rebuild",
    "/api/rustup/snapshots/**",
    "/api/rustup/channels/**",
    "/api/rustup/sync-tasks/**",
    "/api/rustup/releases/**",
    "/api/rustup/export-tasks/**",
];

/// 免认证路径，即使落在受保护前缀内也直接放行。
const EXCLUDED_PATTERNS: &[&str] = &["/api/admin/session"];

/// 判断路径是否需要管理端认证。
pub fn is_protected(path: &str) -> bool {
    if EXCLUDED_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
    {
        return false;
    }
    PROTECTED_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
}

/// Ant 风格路径匹配：`*` 匹配单段，`**` 匹配剩余全部（含空）。
fn matches_path(pattern: &str, path: &str) -> bool {
    let pattern_parts: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    let path_parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match_parts(&pattern_parts, &path_parts)
}

fn match_parts(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.first() {
        None => path.is_empty(),
        Some(&"**") => {
            // `**` 吸收剩余全部片段；`/a/**` 同样匹配 `/a`。
            true
        }
        Some(&"*") => match path.first() {
            Some(_) => match_parts(&pattern[1..], &path[1..]),
            None => false,
        },
        Some(segment) => match path.first() {
            Some(candidate) if candidate == segment => match_parts(&pattern[1..], &path[1..]),
            _ => false,
        },
    }
}

/// 管理端认证中间件层。
#[derive(Debug, Clone)]
pub struct AdminAuthLayer {
    auth: Arc<AdminAuth>,
}

impl AdminAuthLayer {
    /// 由认证器构造。
    pub fn new(auth: AdminAuth) -> Self {
        Self {
            auth: Arc::new(auth),
        }
    }
}

impl<S> Layer<S> for AdminAuthLayer {
    type Service = AdminAuthService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AdminAuthService {
            inner,
            auth: Arc::clone(&self.auth),
        }
    }
}

/// 管理端认证服务实现。
#[derive(Debug, Clone)]
pub struct AdminAuthService<S> {
    inner: S,
    auth: Arc<AdminAuth>,
}

impl<S> Service<Request> for AdminAuthService<S>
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
        if self.auth.enabled() && is_protected(req.uri().path()) {
            let authorization = header_str(req.headers(), "authorization");
            let cookie = header_str(req.headers(), "cookie");
            if let Err(error) = self
                .auth
                .authorize(authorization.as_deref(), cookie.as_deref())
            {
                let response = render(&error);
                return Box::pin(async move { Ok(response) });
            }
        }
        let future = self.inner.call(req);
        Box::pin(future)
    }
}

/// 读取请求头的字符串值。
fn header_str(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let header = HeaderName::from_bytes(name.as_bytes()).ok()?;
    headers
        .get(&header)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_prefixes_are_matched() {
        assert!(is_protected("/api/repositories"));
        assert!(is_protected("/api/repositories/1/config"));
        assert!(is_protected("/api/dashboard"));
        assert!(is_protected("/api/jobs/12"));
        assert!(is_protected("/api/cargo/hosted/versions"));
        assert!(is_protected("/api/cargo/hosted/indexes/rebuild"));
    }

    #[test]
    fn public_paths_are_not_protected() {
        assert!(!is_protected("/api/health"));
        assert!(!is_protected("/api/admin/session"));
        assert!(!is_protected("/api/cargo/hosted/api/v1/crates/new"));
        assert!(!is_protected("/api/cargo/hosted/versions/extra"));
    }
}
