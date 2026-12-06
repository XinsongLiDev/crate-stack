//! 管理端会话服务：状态查询、登录与登出。
//!
//! 认证关闭时状态固定为 (enabled=false, authenticated=true)；启用后登录按
//! 「数据库账号 → 配置账号列表 → 预置超级用户 → 兼容共享 token」的顺序匹配。
//! 登录成功签发无状态会话令牌，由 HTTP 层写入 Cookie。

use rsp_common::{AccessLevel, AdminRole, AppError, ErrorCode};
use serde::{Deserialize, Serialize};

use super::auth::{AdminAuth, AdminPrincipal};

/// 会话状态视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminSessionView {
    /// 认证是否启用。
    pub enabled: bool,
    /// 当前请求是否已认证。
    pub authenticated: bool,
    /// 当前登录用户名；匿名或认证关闭且无会话时为空。
    pub username: Option<String>,
    /// 当前访问级别的名称，取值 ANONYMOUS / VIEWER / OPERATOR / SUPER_ADMIN。
    pub role: String,
    /// 当前角色编码：内置角色为 super_admin / operator / viewer，自定义角色即其编码。
    pub role_code: String,
    /// 当前访问级别 int code，取值 0..=3。
    pub level: i32,
    /// 当前角色的权限 int code 列表，升序；匿名为空。
    pub permissions: Vec<i32>,
}

impl AdminSessionView {
    /// 匿名视图。
    fn anonymous(enabled: bool) -> Self {
        Self {
            enabled,
            authenticated: false,
            username: None,
            role: AccessLevel::Anonymous.name().to_owned(),
            role_code: "anonymous".to_owned(),
            level: AccessLevel::Anonymous.code(),
            permissions: Vec::new(),
        }
    }

    /// 由身份构造。
    fn from_principal(enabled: bool, principal: &AdminPrincipal) -> Self {
        Self {
            enabled,
            authenticated: true,
            username: Some(principal.username.clone()),
            role: principal.level().name().to_owned(),
            role_code: principal.role_code.clone(),
            level: principal.level().code(),
            permissions: principal.permissions.codes(),
        }
    }
}

/// 登录请求体。
///
/// 三种写法等价可用：`{"username":"root","password":"..."}`、`{"token":"..."}`，
/// 或 `{"username":"root","token":"..."}`（用户名 + 共享 token，按账号或令牌判定）。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminSessionRequest {
    /// 用户名，与 password 成对出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// 口令，与 username 成对出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// 兼容共享 token。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl AdminSessionRequest {
    /// 仅用共享 token 构造（兼容旧调用方与测试）。
    pub fn with_token(token: impl Into<String>) -> Self {
        Self {
            token: Some(token.into()),
            ..Self::default()
        }
    }

    /// 用用户名与口令构造。
    pub fn with_password(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: Some(username.into()),
            password: Some(password.into()),
            token: None,
        }
    }
}

/// 登录结果：会话视图 + 需要写入 Cookie 的令牌。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminLogin {
    /// 会话视图。
    pub view: AdminSessionView,
    /// 会话令牌；认证关闭时为 None。
    pub session: Option<String>,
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
    pub async fn status(
        &self,
        authorization: Option<&str>,
        cookie: Option<&str>,
    ) -> AdminSessionView {
        if !self.auth.enabled() {
            let principal = AdminPrincipal::new("local", AdminRole::SuperAdmin);
            return AdminSessionView::from_principal(false, &principal);
        }
        match self.auth.authenticate(authorization, cookie).await {
            Some(principal) => AdminSessionView::from_principal(true, &principal),
            None => AdminSessionView::anonymous(true),
        }
    }

    /// 登录：接受用户名 + 口令，或共享 token，失败返回 ADMIN_UNAUTHORIZED。
    ///
    /// 认证关闭时直接返回已认证视图且不签发会话令牌。
    pub async fn login(&self, request: &AdminSessionRequest) -> Result<AdminLogin, AppError> {
        let username = request
            .username
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let password = request.password.as_deref().unwrap_or_default();
        let token = request
            .token
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());

        if username.is_none() && token.is_none() {
            // 兼容旧客户端的空令牌提示语。
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                if request
                    .password
                    .as_deref()
                    .is_some_and(|value| !value.is_empty())
                {
                    "管理端用户名不能为空"
                } else {
                    "管理端 token 不能为空"
                },
            ));
        }
        if username.is_some() && password.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "管理端口令不能为空",
            ));
        }

        if !self.auth.enabled() {
            let principal = AdminPrincipal::new("local", AdminRole::SuperAdmin);
            return Ok(AdminLogin {
                view: AdminSessionView::from_principal(false, &principal),
                session: None,
            });
        }

        let principal = match (username, token) {
            (Some(username), token) => self.authenticate_accounts(username, password, token).await,
            (None, Some(token)) => {
                self.auth
                    .authenticate(Some(&format!("Bearer {token}")), None)
                    .await
            }
            (None, None) => None,
        };
        let principal = principal.ok_or_else(|| self.auth.unauthorized())?;
        let session = self.auth.issue_session(&principal);
        Ok(AdminLogin {
            view: AdminSessionView::from_principal(true, &principal),
            session: Some(session),
        })
    }

    /// 按用户名匹配身份：数据库账号优先，其次配置账号列表与预置超级用户，
    /// 最后才是「用户名 + 共享 token」的兼容写法。
    async fn authenticate_accounts(
        &self,
        username: &str,
        password: &str,
        token: Option<&str>,
    ) -> Option<AdminPrincipal> {
        if let Some(users) = self.auth.users()
            && let Ok(Some(credential)) = users.verify_credentials(username, password).await
        {
            let principal = self
                .auth
                .principal_for_user(&credential.username, &credential.role_code)
                .await;
            if let Err(error) = users.record_login(credential.id).await {
                tracing::warn!(error = %error, username = credential.username, "记录登录时间失败");
            }
            return Some(principal);
        }
        if let Some(principal) = self.auth.authenticate_password(username, password) {
            return Some(principal);
        }
        match token {
            Some(token) if self.auth.is_valid(token) => {
                Some(AdminPrincipal::new(username, AdminRole::SuperAdmin))
            }
            _ => None,
        }
    }

    /// 登出：返回匿名视图，HTTP 层负责清除 Cookie。
    pub fn logout(&self) -> AdminSessionView {
        AdminSessionView::anonymous(self.auth.enabled())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsp_config::{AdminAuthConfig, AdminUserConfig};

    fn service(enabled: bool, token: &str) -> AdminSessionService {
        AdminSessionService::new(AdminAuth::new(AdminAuthConfig {
            enabled,
            token: token.to_owned(),
            ..AdminAuthConfig::default()
        }))
    }

    fn service_with_users() -> AdminSessionService {
        AdminSessionService::new(AdminAuth::new(AdminAuthConfig {
            enabled: true,
            username: "root".to_owned(),
            password: "root-pass".to_owned(),
            users: vec![AdminUserConfig {
                username: "ops".to_owned(),
                password: "ops-pass".to_owned(),
                role: "operator".to_owned(),
            }],
            ..AdminAuthConfig::default()
        }))
    }

    #[tokio::test]
    async fn disabled_auth_reports_authenticated() {
        let service = service(false, "");
        let view = service.status(None, None).await;
        assert!(!view.enabled);
        assert!(view.authenticated);
        assert_eq!(view.level, AccessLevel::SuperAdmin.code());
        assert_eq!(view.username.as_deref(), Some("local"));
        assert_eq!(view.role_code, "super_admin");
    }

    #[tokio::test]
    async fn enabled_auth_reports_unauthenticated_without_credentials() {
        let service = service(true, "s3cret");
        let view = service.status(None, None).await;
        assert!(view.enabled);
        assert!(!view.authenticated);
        assert_eq!(view.role, "ANONYMOUS");
        assert_eq!(view.level, 0);
        assert!(view.permissions.is_empty());
    }

    #[tokio::test]
    async fn login_rejects_blank_token() {
        let service = service(true, "s3cret");
        let error = service
            .login(&AdminSessionRequest::with_token("  "))
            .await
            .expect_err("空白 token 应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
        assert_eq!(error.message(), "管理端 token 不能为空");
    }

    #[tokio::test]
    async fn login_rejects_missing_password() {
        let service = service_with_users();
        let error = service
            .login(&AdminSessionRequest {
                username: Some("root".to_owned()),
                ..AdminSessionRequest::default()
            })
            .await
            .expect_err("缺少口令应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
        assert_eq!(error.message(), "管理端口令不能为空");
    }

    #[tokio::test]
    async fn login_accepts_valid_token() {
        let service = service(true, "s3cret");
        let login = service
            .login(&AdminSessionRequest::with_token("s3cret"))
            .await
            .expect("有效 token 应通过");
        assert!(login.view.enabled);
        assert!(login.view.authenticated);
        let session = login.session.expect("应签发会话令牌");
        assert!(session.starts_with("v1."));
        // 会话令牌可反向认证回同一身份。
        let view = service
            .status(Some(&format!("Bearer {session}")), None)
            .await;
        assert_eq!(view.level, AccessLevel::SuperAdmin.code());
    }

    #[tokio::test]
    async fn login_accepts_username_and_password() {
        let service = service_with_users();
        let login = service
            .login(&AdminSessionRequest::with_password("ops", "ops-pass"))
            .await
            .expect("账号口令应通过");
        assert_eq!(login.view.username.as_deref(), Some("ops"));
        assert_eq!(login.view.role, "OPERATOR");
        assert_eq!(login.view.role_code, "operator");
        assert_eq!(login.view.level, AccessLevel::Operator.code());
        assert!(!login.view.permissions.is_empty());
        let session = login.session.expect("应签发会话令牌");
        let view = service
            .status(None, Some(&format!("rust_rsp_admin={session}")))
            .await;
        assert!(view.authenticated);
        assert_eq!(view.username.as_deref(), Some("ops"));
        assert_eq!(view.role_code, "operator");
    }

    #[tokio::test]
    async fn login_rejects_invalid_token() {
        let service = service(true, "s3cret");
        let error = service
            .login(&AdminSessionRequest::with_token("bad"))
            .await
            .expect_err("无效 token 应被拒绝");
        assert_eq!(error.code(), ErrorCode::AdminUnauthorized);
    }

    #[tokio::test]
    async fn login_rejects_wrong_password() {
        let service = service_with_users();
        let error = service
            .login(&AdminSessionRequest::with_password("ops", "bad"))
            .await
            .expect_err("错误口令应被拒绝");
        assert_eq!(error.code(), ErrorCode::AdminUnauthorized);
    }

    #[tokio::test]
    async fn logout_clears_session() {
        let service = service(true, "s3cret");
        let view = service.logout();
        assert!(view.enabled);
        assert!(!view.authenticated);
    }
}
