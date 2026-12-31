//! 管理端会话服务：状态查询、登录与登出。
//!
//! 认证关闭时状态固定为 (enabled=false, authenticated=true)；启用后登录按
//! 「数据库账号 → 配置账号列表 → 预置超级用户」的顺序匹配。
//! 登录成功签发无状态会话令牌，由 HTTP 层写入 Cookie。

use cratestack_common::{AccessLevel, AdminRole, AppError, ErrorCode};
use serde::{Deserialize, Serialize};

use super::auth::{AdminAuth, AdminPrincipal};

/// 会话状态视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
/// 只有一种写法：`{"username":"root","password":"..."}`。
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminSessionRequest {
    /// 用户名，与 password 成对出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// 口令，与 username 成对出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl std::fmt::Debug for AdminSessionRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminSessionRequest")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl AdminSessionRequest {
    /// 用用户名与口令构造。
    pub fn with_password(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: Some(username.into()),
            password: Some(password.into()),
        }
    }
}

/// 登录用户名允许的最大字符数（按 Unicode 字符计）。
pub const ADMIN_LOGIN_USERNAME_MAX_CHARS: usize = 128;
/// 登录口令允许的最大字节数。
pub const ADMIN_LOGIN_PASSWORD_MAX_BYTES: usize = 1024;

/// 校验并提取登录字段。
///
/// `username` 会去除首尾空白；空用户名、空口令与超长输入返回 `40008 ValidationFailed`。
pub fn validate_login_fields(request: &AdminSessionRequest) -> Result<(&str, &str), AppError> {
    let username = request
        .username
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::with_message(ErrorCode::ValidationFailed, "管理端用户名不能为空")
        })?;
    if username.chars().count() > ADMIN_LOGIN_USERNAME_MAX_CHARS {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("管理端用户名不能超过 {ADMIN_LOGIN_USERNAME_MAX_CHARS} 个字符"),
        ));
    }
    let password = request.password.as_deref().unwrap_or_default();
    if password.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "管理端口令不能为空",
        ));
    }
    if password.len() > ADMIN_LOGIN_PASSWORD_MAX_BYTES {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("管理端口令不能超过 {ADMIN_LOGIN_PASSWORD_MAX_BYTES} 字节"),
        ));
    }
    Ok((username, password))
}

/// 登录结果：会话视图 + 需要写入 Cookie 的令牌。
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminLogin {
    /// 会话视图。
    pub view: AdminSessionView,
    /// 会话令牌；认证关闭时为 None。
    pub session: Option<String>,
}

impl std::fmt::Debug for AdminLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminLogin")
            .field("view", &self.view)
            .field("session", &self.session.as_ref().map(|_| "<redacted>"))
            .finish()
    }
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

    /// 查询当前会话状态；数据库故障返回服务端错误，不按匿名处理。
    pub async fn status(&self, cookie: Option<&str>) -> Result<AdminSessionView, AppError> {
        if !self.auth.enabled() {
            let principal = AdminPrincipal::new("local", AdminRole::SuperAdmin);
            return Ok(AdminSessionView::from_principal(false, &principal));
        }
        match self.auth.authenticate(cookie).await? {
            Some(principal) => Ok(AdminSessionView::from_principal(true, &principal)),
            None => Ok(AdminSessionView::anonymous(true)),
        }
    }

    /// 登录：接受用户名 + 口令，失败返回 ADMIN_UNAUTHORIZED。
    ///
    /// 认证关闭时直接返回已认证视图且不签发会话令牌。
    pub async fn login(&self, request: &AdminSessionRequest) -> Result<AdminLogin, AppError> {
        let (username, password) = validate_login_fields(request)?;

        if !self.auth.enabled() {
            let principal = AdminPrincipal::new("local", AdminRole::SuperAdmin);
            return Ok(AdminLogin {
                view: AdminSessionView::from_principal(false, &principal),
                session: None,
            });
        }

        let (principal, database_credential_version) = self
            .authenticate_accounts(username, password)
            .await?
            .ok_or_else(|| self.auth.unauthorized())?;
        let session = match database_credential_version {
            Some(version) => self.auth.issue_database_session(&principal, version)?,
            None => self.auth.issue_session(&principal)?,
        };
        Ok(AdminLogin {
            view: AdminSessionView::from_principal(true, &principal),
            session: Some(session),
        })
    }

    /// 按用户名匹配身份：数据库账号优先，其次配置账号列表与预置超级用户。
    ///
    /// 返回值第二项为数据库账号的凭据版本；配置账号为 None，令牌签名时按当前配置计算版本。
    async fn authenticate_accounts(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<(AdminPrincipal, Option<i64>)>, AppError> {
        if let Some(users) = self.auth.users()
            && let Some(credential) = users.verify_credentials(username, password).await?
        {
            let principal = self
                .auth
                .principal_for_user(&credential.username, &credential.role_code)
                .await?;
            if let Err(error) = users.record_login(credential.id).await {
                tracing::warn!(error = %error, username = credential.username, "记录登录时间失败");
            }
            return Ok(Some((principal, Some(credential.credential_version))));
        }
        Ok(self
            .auth
            .authenticate_password(username, password)
            .map(|principal| (principal, None)))
    }

    /// 登出：返回匿名视图，HTTP 层负责清除 Cookie。
    pub fn logout(&self) -> AdminSessionView {
        AdminSessionView::anonymous(self.auth.enabled())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cratestack_config::{AdminAuthConfig, AdminUserConfig};

    const TEST_SESSION_SECRET: &str = "test-session-secret-0123456789abcdef";

    fn service(enabled: bool) -> AdminSessionService {
        AdminSessionService::new(AdminAuth::new(AdminAuthConfig {
            enabled,
            session_secret: TEST_SESSION_SECRET.to_owned(),
            ..AdminAuthConfig::default()
        }))
    }

    fn service_with_users() -> AdminSessionService {
        AdminSessionService::new(AdminAuth::new(AdminAuthConfig {
            enabled: true,
            session_secret: TEST_SESSION_SECRET.to_owned(),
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
        let service = service(false);
        let view = service.status(None).await.expect("关闭认证时查询不应失败");
        assert!(!view.enabled);
        assert!(view.authenticated);
        assert_eq!(view.level, AccessLevel::SuperAdmin.code());
        assert_eq!(view.username.as_deref(), Some("local"));
        assert_eq!(view.role_code, "super_admin");
    }

    #[tokio::test]
    async fn enabled_auth_reports_unauthenticated_without_credentials() {
        let service = service(true);
        let view = service.status(None).await.expect("匿名查询不应失败");
        assert!(view.enabled);
        assert!(!view.authenticated);
        assert_eq!(view.role, "ANONYMOUS");
        assert_eq!(view.level, 0);
        assert!(view.permissions.is_empty());
    }

    #[tokio::test]
    async fn login_rejects_blank_username() {
        let service = service(true);
        let error = service
            .login(&AdminSessionRequest::with_password("  ", "s3cret"))
            .await
            .expect_err("空白用户名应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
        assert_eq!(error.message(), "管理端用户名不能为空");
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

    #[test]
    fn validate_login_fields_rejects_oversized_credentials() {
        let username = "u".repeat(ADMIN_LOGIN_USERNAME_MAX_CHARS + 1);
        let error = validate_login_fields(&AdminSessionRequest::with_password(username, "s3cret"))
            .expect_err("超长用户名应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
        assert_eq!(
            error.message(),
            format!(
                "管理端用户名不能超过 {} 个字符",
                ADMIN_LOGIN_USERNAME_MAX_CHARS
            )
        );
        let password = "p".repeat(ADMIN_LOGIN_PASSWORD_MAX_BYTES + 1);
        let error = validate_login_fields(&AdminSessionRequest::with_password("root", password))
            .expect_err("超长口令应被拒绝");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
        assert_eq!(
            error.message(),
            format!("管理端口令不能超过 {} 字节", ADMIN_LOGIN_PASSWORD_MAX_BYTES)
        );
        let request = AdminSessionRequest::with_password(" root ", "s3cret");
        let (username, password) = validate_login_fields(&request).expect("合法凭据应通过");
        assert_eq!(username, "root");
        assert_eq!(password, "s3cret");
    }

    #[tokio::test]
    async fn login_accepts_superuser_password() {
        let service = service_with_users();
        let login = service
            .login(&AdminSessionRequest::with_password("root", "root-pass"))
            .await
            .expect("超管口令应通过");
        assert!(login.view.enabled);
        assert!(login.view.authenticated);
        assert_eq!(login.view.role, "SUPER_ADMIN");
        let session = login.session.expect("应签发会话令牌");
        assert!(session.starts_with("v2."));
        // 会话令牌可反向认证回同一身份。
        let view = service
            .status(Some(&format!("cratestack_admin={session}")))
            .await
            .expect("查询会话不应失败");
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
            .status(Some(&format!("cratestack_admin={session}")))
            .await
            .expect("查询会话不应失败");
        assert!(view.authenticated);
        assert_eq!(view.username.as_deref(), Some("ops"));
        assert_eq!(view.role_code, "operator");
    }

    #[tokio::test]
    async fn login_rejects_unknown_user() {
        let service = service_with_users();
        let error = service
            .login(&AdminSessionRequest::with_password("ghost", "bad"))
            .await
            .expect_err("未知用户应被拒绝");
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
        let service = service(true);
        let view = service.logout();
        assert!(view.enabled);
        assert!(!view.authenticated);
    }
}
