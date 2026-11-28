//! 管理端会话服务：状态查询、登录与登出。
//!
//! 语义对齐 Java 版 `AdminSessionServiceImpl`：认证关闭时状态为 `(enabled=false,
//! authenticated=true)`；登录校验失败抛 `ADMIN_UNAUTHORIZED`。

use rsp_common::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

use super::auth::AdminAuth;

/// 会话状态视图，对齐 Java 版 `AdminSessionResponse`。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminSessionView {
    /// 认证是否启用。
    pub enabled: bool,
    /// 当前请求是否已认证。
    pub authenticated: bool,
}

/// 登录请求体，对齐 Java 版 `AdminSessionRequest`。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminSessionRequest {
    pub token: String,
}

/// 管理端会话服务。
#[derive(Debug, Clone)]
pub struct AdminSessionService {
    auth: AdminAuth,
}

impl AdminSessionService {
    /// 由认证器构造。
    pub fn new(auth: AdminAuth) -> Self {
        Self { auth }
    }

    /// 认证器只读引用。
    pub fn auth(&self) -> &AdminAuth {
        &self.auth
    }

    /// 查询当前会话状态。
    pub fn status(&self, authorization: Option<&str>, cookie: Option<&str>) -> AdminSessionView {
        if !self.auth.enabled() {
            return AdminSessionView {
                enabled: false,
                authenticated: true,
            };
        }
        AdminSessionView {
            enabled: true,
            authenticated: self.auth.authorize(authorization, cookie).is_ok(),
        }
    }

    /// 登录：校验 token，失败返回 `ADMIN_UNAUTHORIZED`。
    ///
    /// 返回会话状态；认证关闭时不写 Cookie。
    pub fn login(&self, request: &AdminSessionRequest) -> Result<AdminSessionView, AppError> {
        let token = request.token.trim();
        if token.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "管理端 token 不能为空",
            ));
        }
        if !self.auth.enabled() {
            return Ok(AdminSessionView {
                enabled: false,
                authenticated: true,
            });
        }
        if !self.auth.is_valid(token) {
            return Err(self.auth.unauthorized());
        }
        Ok(AdminSessionView {
            enabled: true,
            authenticated: true,
        })
    }

    /// 登出：清空会话，返回登出后的状态。
    pub fn logout(&self) -> AdminSessionView {
        AdminSessionView {
            enabled: self.auth.enabled(),
            authenticated: !self.auth.enabled(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsp_config::AdminAuthConfig;

    fn service(enabled: bool, token: &str) -> AdminSessionService {
        AdminSessionService::new(AdminAuth::new(AdminAuthConfig {
            enabled,
            token: token.to_owned(),
            ..AdminAuthConfig::default()
        }))
    }

    #[test]
    fn disabled_auth_reports_authenticated() {
        let service = service(false, "");
        let view = service.status(None, None);
        assert!(!view.enabled);
        assert!(view.authenticated);
    }

    #[test]
    fn enabled_auth_reports_unauthenticated_without_credentials() {
        let service = service(true, "s3cret");
        let view = service.status(None, None);
        assert!(view.enabled);
        assert!(!view.authenticated);
    }

    #[test]
    fn login_rejects_blank_token() {
        let service = service(true, "s3cret");
        let error = service
            .login(&AdminSessionRequest {
                token: "  ".to_owned(),
            })
            .expect_err("空白 token 应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
    }

    #[test]
    fn login_accepts_valid_token() {
        let service = service(true, "s3cret");
        let view = service
            .login(&AdminSessionRequest {
                token: "s3cret".to_owned(),
            })
            .expect("有效 token 应通过");
        assert!(view.enabled);
        assert!(view.authenticated);
    }

    #[test]
    fn login_rejects_invalid_token() {
        let service = service(true, "s3cret");
        let error = service
            .login(&AdminSessionRequest {
                token: "bad".to_owned(),
            })
            .expect_err("无效 token 应被拒绝");
        assert_eq!(error.code(), ErrorCode::AdminUnauthorized);
    }

    #[test]
    fn logout_clears_session() {
        let service = service(true, "s3cret");
        let view = service.logout();
        assert!(view.enabled);
        assert!(!view.authenticated);
    }
}
