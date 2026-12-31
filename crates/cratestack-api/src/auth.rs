//! 管理端认证与授权中间件。
//!
//! 认证关闭时一切请求按超级用户放行。启用后按「路径 + 方法」求出所需访问级别，
//! 再校验请求凭据：
//!
//! - 匿名：cargo 检索、rustup 检索（含健康检查与会话状态）以及 Web 管理端的
//!   静态资源（登录页本身必须先能加载）；
//! - 业务权限：已登记「路径 → 权限」的请求只认权限集合（见 permission.rs），
//!   级别除「至少已登录」外不再单独设闸门，否则自定义角色与内置 operator 即使
//!   持有 `REPOSITORY_WRITE` 等写权限也会被路径级级别拦死；
//! - SUPER_ADMIN：账号、角色与权限目录管理（`USER_*` / `ROLE_*` 不在运维范围内），
//!   以及匿名前缀内的 cargo 版本检索元数据与索引重建。
//!
//! 未携带凭据返回 401（ADMIN_UNAUTHORIZED），凭据有效但级别不足返回 403（ADMIN_FORBIDDEN），
//! 两者都复用统一错误体渲染。

use std::sync::Arc;
use std::task::{Context, Poll};

use axum::extract::Request;
use axum::http::Method;
use axum::response::Response;
use cratestack_common::AccessLevel;
use cratestack_platform::AdminAuth;
use tower::{Layer, Service};

use crate::error::render;
use crate::path_match::matches_path;
use crate::permission::required_permission;

/// 所有方法均匿名可访问的路径：cargo 协议（由 Cargo token 自行保护）、健康检查与会话状态。
const ANONYMOUS_PATTERNS: &[&str] = &[
    "/api/health",
    "/api/health/ready",
    "/api/admin/session",
    "/api/cargo/**",
];

/// 仅只读方法（GET/HEAD/OPTIONS）匿名可访问的路径：rustup 分发与快照查询。
///
/// 同前缀下的写接口（例如快照删除、补拉、补全与预览）必须走管理端认证与
/// `RustupWrite` 权限校验，不能因为路径前缀命中而匿名放行。
const ANONYMOUS_READ_PATTERNS: &[&str] = &[
    "/api/rustup/dist/**",
    "/api/rustup/update/**",
    "/api/rustup/snapshots/**",
];

/// 仅超级用户可访问的路径：账号、角色与权限目录管理。
///
/// 这里只保留 `USER_*` / `ROLE_*` 覆盖的路径（两者都不在 `OPERATOR_SCOPE` 内）。
/// 仓库、代理源、导入导出、分片上传与 Webhook 的写权限属于运维范围，由
/// `permission.rs` 的「路径 → 权限」映射按权限集合判定，不再做路径级级别闸门。
const SUPER_ADMIN_PATTERNS: &[&str] = &["/api/admin/users/**", "/api/admin/roles/**"];

/// 位于匿名前缀内、但仍属管理动作的 cargo 路径：版本检索元数据与索引重建。
const SUPER_ADMIN_CARGO_PATTERNS: &[&str] =
    &["/api/cargo/*/versions", "/api/cargo/*/indexes/rebuild"];

/// 始终公开的路径：会话端点本身用于登录，不能反过来要求登录。
const ALWAYS_PUBLIC_PATTERNS: &[&str] = &["/api/admin/session"];

/// 判断路径是否命中超级用户前缀（含匿名前缀内的管理动作）。
fn requires_super_admin(path: &str) -> bool {
    SUPER_ADMIN_PATTERNS
        .iter()
        .chain(SUPER_ADMIN_CARGO_PATTERNS.iter())
        .any(|pattern| matches_path(pattern, path))
}

/// 判断是否为 Web 管理端静态资源路径。
///
/// 内嵌前端（含 Swagger UI）挂在站点根下，除 `/api` 之外的全部路径都由静态资源与
/// 单页应用回退承接。这些内容不含业务数据，且登录页本身必须先能加载，因此一律匿名
/// 可访问；接口仍按四级规则校验。
fn is_web_ui(path: &str) -> bool {
    !(path == "/api" || path.starts_with("/api/"))
}

/// 判断指定方法的路径是否匿名可访问。
pub fn is_public(method: &Method, path: &str) -> bool {
    if is_web_ui(path) {
        return true;
    }
    if ALWAYS_PUBLIC_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
    {
        return true;
    }
    if requires_super_admin(path) {
        return false;
    }
    if ANONYMOUS_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
    {
        return true;
    }
    is_read_method(method)
        && ANONYMOUS_READ_PATTERNS
            .iter()
            .any(|pattern| matches_path(pattern, path))
}

/// 判断路径是否需要管理端认证（至少 VIEWER）。
pub fn is_protected(method: &Method, path: &str) -> bool {
    !is_public(method, path)
}

/// 判断是否为只读方法。
fn is_read_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// 求指定请求所需的访问级别。
pub fn required_level(method: &Method, path: &str) -> AccessLevel {
    if is_public(method, path) {
        return AccessLevel::Anonymous;
    }
    if requires_super_admin(path) {
        return AccessLevel::SuperAdmin;
    }
    if is_read_method(method) {
        AccessLevel::Viewer
    } else {
        AccessLevel::Operator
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
            auth: self.auth.clone(),
        }
    }
}

/// 认证中间件服务。
#[derive(Debug, Clone)]
pub struct AdminAuthService<S> {
    inner: S,
    auth: Arc<AdminAuth>,
}

impl<S, B> Service<Request<B>> for AdminAuthService<S>
where
    S: Service<Request<B>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Response, S::Error>> + Send + 'static>,
    >;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<B>) -> Self::Future {
        if !self.auth.enabled() {
            let clone = self.inner.clone();
            let mut inner = std::mem::replace(&mut self.inner, clone);
            return Box::pin(inner.call(req));
        }

        let required = required_level(req.method(), req.uri().path());
        if required == AccessLevel::Anonymous {
            let clone = self.inner.clone();
            let mut inner = std::mem::replace(&mut self.inner, clone);
            return Box::pin(inner.call(req));
        }

        let cookie = crate::http_util::header_str(req.headers(), "cookie").map(str::to_owned);
        let permission = required_permission(req.method(), req.uri().path());
        let auth = self.auth.clone();
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(async move {
            let principal = match auth.authenticate(cookie.as_deref()).await {
                Ok(Some(principal)) => principal,
                Ok(None) => return Ok(render(&auth.unauthorized())),
                Err(error) => return Ok(render(&error)),
            };
            // 需要登录的路径先确认已认证；权限模型下匿名主体权限集为空，
            // 不先判登录会把「未登录」误报成「权限不足」。
            if required != AccessLevel::Anonymous && principal.level() == AccessLevel::Anonymous {
                return Ok(render(&auth.unauthorized()));
            }
            match permission {
                // 已登记业务权限的路径仍受「级别 + 权限」双闸门约束：
                // 访问级别是路径级硬闸门（例如仅 SUPER_ADMIN 可用的配置与账号管理），
                // 权限集合是角色内的细粒度动作；只查权限会让持有业务权限的普通账号
                // 绕过超级用户限制。
                Some(permission) => {
                    if !principal.level().allows(required) {
                        return Ok(render(&auth.forbidden(required)));
                    }
                    if !principal.permissions.contains(permission) {
                        return Ok(render(&auth.forbidden_permission(permission)));
                    }
                }
                // 未登记权限的路径回退到四级判定，避免新增路由默认放行。
                None if !principal.level().allows(required) => {
                    return Ok(render(&auth.forbidden(required)));
                }
                None => {}
            }
            req.extensions_mut().insert(principal);
            inner.call(req).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_and_rustup_search_stay_public() {
        assert!(is_public(&Method::GET, "/api/cargo/hosted/api/v1/crates"));
        assert!(is_public(
            &Method::POST,
            "/api/cargo/hosted/api/v1/crates/new"
        ));
        assert!(is_public(&Method::GET, "/api/cargo/hosted/se/rd/serde"));
        assert!(is_public(
            &Method::GET,
            "/api/rustup/dist/channel-rust-stable.toml"
        ));
        assert!(is_public(
            &Method::GET,
            "/api/rustup/update/1.84.0/x86_64-unknown-linux-gnu"
        ));
        assert!(is_public(&Method::GET, "/api/rustup/snapshots"));
        assert!(is_public(&Method::GET, "/api/rustup/snapshots/12/files"));
        assert!(is_public(&Method::GET, "/api/health"));
        assert!(is_public(&Method::GET, "/api/health/ready"));
        assert!(is_public(&Method::POST, "/api/admin/session"));
        assert_eq!(
            required_level(&Method::POST, "/api/cargo/hosted/api/v1/crates/new"),
            AccessLevel::Anonymous
        );
        // 快照前缀下的写操作不能因前缀匿名；必须走管理员认证与 RustupWrite 权限。
        assert!(!is_public(&Method::POST, "/api/rustup/snapshots"));
        assert_eq!(
            required_level(&Method::DELETE, "/api/rustup/snapshots/12"),
            AccessLevel::Operator
        );
        assert_eq!(
            required_level(&Method::POST, "/api/rustup/snapshots/12/supplement/preview"),
            AccessLevel::Operator
        );
    }

    #[test]
    fn web_ui_assets_stay_public() {
        // 登录页本身必须先能加载，否则认证开启后前端永远打不开。
        for path in [
            "/",
            "/index.html",
            "/assets/index-BK3SJeHC.js",
            "/favicon.ico",
            "/system/api-docs",
            "/swagger-ui/",
            "/swagger-ui/swagger-ui.css",
        ] {
            assert_eq!(
                required_level(&Method::GET, path),
                AccessLevel::Anonymous,
                "{path} 应匿名可访问"
            );
            assert!(!is_protected(&Method::GET, path), "{path} 不应要求认证");
        }
        // 接口不受影响：/api 与 /api/ 都不算静态资源。
        assert_eq!(required_level(&Method::GET, "/api"), AccessLevel::Viewer);
        assert_eq!(
            required_level(&Method::GET, "/api/dashboard"),
            AccessLevel::Viewer
        );
    }

    #[test]
    fn runtime_state_requires_login() {
        assert_eq!(
            required_level(&Method::GET, "/api/dashboard"),
            AccessLevel::Viewer
        );
        assert_eq!(
            required_level(&Method::GET, "/api/system/metrics"),
            AccessLevel::Viewer
        );
        assert_eq!(
            required_level(&Method::GET, "/api/system/logs"),
            AccessLevel::Viewer
        );
        assert_eq!(
            required_level(&Method::GET, "/api/jobs"),
            AccessLevel::Viewer
        );
    }

    #[test]
    fn account_management_requires_super_admin() {
        for path in [
            "/api/admin/users",
            "/api/admin/users/ops",
            "/api/admin/roles",
            "/api/admin/roles/builder",
        ] {
            for method in [Method::GET, Method::POST, Method::DELETE] {
                assert_eq!(
                    required_level(&method, path),
                    AccessLevel::SuperAdmin,
                    "{method} {path} 应要求超级用户"
                );
            }
        }
        // 匿名前缀内的管理动作不受匿名放行影响。
        for path in [
            "/api/cargo/hosted/versions",
            "/api/cargo/hosted/indexes/rebuild",
        ] {
            assert_eq!(
                required_level(&Method::POST, path),
                AccessLevel::SuperAdmin,
                "{path} 应要求超级用户"
            );
        }
    }

    #[test]
    fn operation_paths_rely_on_permissions_instead_of_level() {
        // 仓库、代理源、导入导出、分片上传与 Webhook 属于运维范围：只按权限集合判定，
        // 级别只要求「至少已登录」，否则持有写权限的 operator 与自定义角色会被拦死。
        for path in [
            "/api/repositories",
            "/api/repositories/1/config",
            "/api/proxy-repositories",
            "/api/cargo-repositories/export-tasks",
            "/api/rustup-repositories/hosted/export",
            "/api/chunk-uploads",
            "/api/webhooks",
            "/api/admin/cargo-users",
        ] {
            assert_eq!(
                required_level(&Method::GET, path),
                AccessLevel::Viewer,
                "GET {path} 只需只读级别"
            );
            assert_eq!(
                required_level(&Method::POST, path),
                AccessLevel::Operator,
                "POST {path} 只需运维级别"
            );
        }
    }

    #[test]
    fn operation_writes_require_operator() {
        assert_eq!(
            required_level(&Method::POST, "/api/rustup/sync-tasks"),
            AccessLevel::Operator
        );
        assert_eq!(
            required_level(&Method::POST, "/api/rustup/channels/3/promote"),
            AccessLevel::Operator
        );
        assert_eq!(
            required_level(&Method::DELETE, "/api/local-scans/7"),
            AccessLevel::Operator
        );
        assert_eq!(
            required_level(&Method::GET, "/api/local-scans"),
            AccessLevel::Viewer
        );
    }

    #[test]
    fn protected_prefixes_cover_admin_routes() {
        assert!(is_protected(&Method::GET, "/api/repositories"));
        assert!(is_protected(&Method::GET, "/api/repositories/1/config"));
        assert!(is_protected(&Method::GET, "/api/dashboard"));
        assert!(is_protected(&Method::GET, "/api/jobs/12"));
        assert!(is_protected(&Method::POST, "/api/cargo/hosted/versions"));
        assert!(is_protected(
            &Method::POST,
            "/api/cargo/hosted/indexes/rebuild"
        ));
        assert!(is_protected(&Method::GET, "/api/webhooks"));
        assert!(is_protected(&Method::GET, "/api/webhooks/1/deliveries"));
        assert!(!is_protected(&Method::GET, "/api/health"));
        assert!(!is_protected(&Method::POST, "/api/admin/session"));
        assert!(!is_protected(
            &Method::POST,
            "/api/cargo/hosted/api/v1/crates/new"
        ));
        assert!(!is_protected(&Method::GET, "/api/rustup/snapshots"));
        assert!(is_protected(&Method::DELETE, "/api/rustup/snapshots/12"));
        assert!(is_protected(
            &Method::POST,
            "/api/rustup/snapshots/12/supplement"
        ));
    }
}
