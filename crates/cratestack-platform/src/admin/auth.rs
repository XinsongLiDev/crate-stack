//! 管理端认证：账号口令与无状态会话 Cookie。
//!
//! 认证关闭时一切请求按超级用户放行；启用后凭据分为两类，按「账号列表 → 预置超级用户」
//! 的优先级匹配：
//!
//! - 账号列表 admin.auth.users：username + password + role，角色决定访问级别；
//! - 预置超级用户 admin.auth.username / admin.auth.password。
//!
//! 登录成功后签发无状态会话令牌（v2.<过期时间>.<主体类型>.<凭据版本>.<角色>.<用户名十六进制>.<签名>），
//! 签名密钥来自独立的 `admin.auth.session_secret`，不随登录口令派生；口令变更通过
//! `credential_version` 让对应账号的旧会话失效，无需额外的会话表。
//! 口令与会话签名都用常量时间比较，避免长度与内容通过耗时泄漏。

use std::sync::Arc;

use super::role::AdminRoleService;
use super::user::{AdminSessionSubject, AdminUserService};
use cratestack_common::time::Clock;
use cratestack_common::{
    AccessLevel, AdminRole, AppError, ErrorCode, PermissionSet, fallback_level,
    fallback_permissions, role_code_of,
};
use cratestack_config::AdminAuthConfig;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

/// 会话令牌版本前缀。
const SESSION_VERSION: &str = "v2";

/// 会话主体的凭据来源；数据库账号删除后绝不允许回落到配置账号或令牌角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminSessionKind {
    /// 数据库 `admin_user` 账号。
    Database,
    /// 配置文件账号（`admin.auth.users` 或预设超级用户）。
    Config,
}

impl AdminSessionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Database => "db",
            Self::Config => "config",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "db" => Some(Self::Database),
            "config" => Some(Self::Config),
            _ => None,
        }
    }
}

/// 会话令牌里解析出的声明：主体来源、凭据版本、用户名与角色编码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminSessionClaims {
    /// 登录名。
    pub username: String,
    /// 角色编码；自定义角色即其编码，内置角色为 super_admin / operator / viewer。
    pub role_code: String,
    /// 登录时命中的凭据来源。
    pub subject: AdminSessionKind,
    /// 凭据版本：数据库账号为 `credential_version`，配置账号为口令的密钥化指纹。
    pub credential_version: String,
}

/// 配置账号口令版本指纹的 HMAC 域分隔前缀。
const CONFIG_CREDENTIAL_PREFIX: &str = "cratestack-admin-config-credential";

/// 认证成功后得到的身份。
///
/// 角色用稳定编码表示，既覆盖内置角色也覆盖数据库里的自定义角色；
/// 访问级别与权限集合在认证时从角色解析出来，随身份一起下发给请求扩展。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminPrincipal {
    /// 用户名；认证关闭时为 local。
    pub username: String,
    /// 角色编码，如 super_admin / operator / viewer 或自定义编码。
    pub role_code: String,
    /// 访问级别。
    pub level: AccessLevel,
    /// 权限集合。
    pub permissions: PermissionSet,
}

impl AdminPrincipal {
    /// 按内置角色构造（配置里的账号列表走这条路）。
    pub fn new(username: impl Into<String>, role: AdminRole) -> Self {
        let role_code = role_code_of(role).to_owned();
        Self {
            username: username.into(),
            level: role.level(),
            permissions: fallback_permissions(&role_code),
            role_code,
        }
    }

    /// 按角色编码、级别与权限构造（数据库用户走这条路）。
    pub fn with_role(
        username: impl Into<String>,
        role_code: impl Into<String>,
        level: AccessLevel,
        permissions: PermissionSet,
    ) -> Self {
        Self {
            username: username.into(),
            role_code: role_code.into(),
            level,
            permissions,
        }
    }

    /// 该身份对应的访问级别。
    pub fn level(&self) -> AccessLevel {
        self.level
    }
}

/// 管理端认证器。
#[derive(Debug, Clone)]
pub struct AdminAuth {
    config: AdminAuthConfig,
    roles: Option<Arc<AdminRoleService>>,
    users: Option<Arc<AdminUserService>>,
    clock: Clock,
}

impl AdminAuth {
    /// 由配置构造，不含角色服务：数据库账号不可用，只支持配置里的账号。
    pub fn new(config: AdminAuthConfig) -> Self {
        Self {
            config,
            roles: None,
            users: None,
            clock: Clock::system(),
        }
    }

    /// 附带角色服务构造：支持数据库账号，角色级别与权限从 admin_role 读取。
    pub fn with_roles(config: AdminAuthConfig, roles: Arc<AdminRoleService>) -> Self {
        Self {
            config,
            roles: Some(roles),
            users: None,
            clock: Clock::system(),
        }
    }

    /// 附带角色与用户服务构造：数据库账号可登录，会话重放时按用户当前状态校验。
    pub fn with_services(
        config: AdminAuthConfig,
        roles: Arc<AdminRoleService>,
        users: Arc<AdminUserService>,
    ) -> Self {
        Self {
            config,
            roles: Some(roles),
            users: Some(users),
            clock: Clock::system(),
        }
    }

    /// 注入会话签发与过期校验使用的时钟。
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 角色服务（未启用数据库账号时为 None）。
    pub fn roles(&self) -> Option<&Arc<AdminRoleService>> {
        self.roles.as_ref()
    }

    /// 用户服务（未启用数据库账号时为 None）。
    pub fn users(&self) -> Option<&Arc<AdminUserService>> {
        self.users.as_ref()
    }

    /// 配置只读引用。
    pub fn config(&self) -> &AdminAuthConfig {
        &self.config
    }

    /// 认证是否启用。
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// 会话 Cookie 名称。
    pub fn cookie_name(&self) -> &str {
        &self.config.cookie_name
    }

    /// 会话有效期（秒），用于 Max-Age。
    pub fn session_ttl_seconds(&self) -> u64 {
        self.config.session_ttl_ms / 1000
    }

    /// Cookie 是否带 Secure。
    pub fn cookie_secure(&self) -> bool {
        self.config.cookie_secure
    }

    /// 是否在错误信息中暴露细节。
    pub fn verbose_error(&self) -> bool {
        self.config.verbose_error
    }

    /// 用用户名与口令认证，命中账号列表或预置超级用户时返回身份。
    pub fn authenticate_password(&self, username: &str, password: &str) -> Option<AdminPrincipal> {
        let username = username.trim();
        if username.is_empty() || password.is_empty() {
            return None;
        }
        for user in &self.config.users {
            if !user.username.trim().eq_ignore_ascii_case(username) {
                continue;
            }
            if !constant_time_eq(user.password.as_bytes(), password.as_bytes()) {
                return None;
            }
            let role = AdminRole::parse(&user.role).unwrap_or(AdminRole::Viewer);
            return Some(AdminPrincipal::new(user.username.trim(), role));
        }
        if self.config.has_superuser()
            && self.config.username.trim().eq_ignore_ascii_case(username)
            && constant_time_eq(self.config.password.as_bytes(), password.as_bytes())
        {
            return Some(AdminPrincipal::new(
                self.config.username.trim(),
                AdminRole::SuperAdmin,
            ));
        }
        None
    }

    /// 用数据库用户的角色解析身份：级别与权限来自角色行。
    ///
    /// 角色查询失败直接返回错误，绝不降级成内置角色权限；未接入角色服务时
    /// （纯配置账号场景）按内置角色解析。角色行缺失由 `profile_of` 按内置角色兜底。
    pub async fn principal_for_user(
        &self,
        username: &str,
        role_code: &str,
    ) -> Result<AdminPrincipal, AppError> {
        let (level, permissions) = match &self.roles {
            Some(roles) => roles.profile_of(role_code).await?,
            None => (fallback_level(role_code), fallback_permissions(role_code)),
        };
        Ok(AdminPrincipal::with_role(
            username,
            role_code,
            level,
            permissions,
        ))
    }

    /// 会话令牌里只有角色编码，重放时重新解析级别与权限，角色被收权立即生效。
    pub async fn principal_from_session(
        &self,
        username: &str,
        role_code: &str,
    ) -> Result<AdminPrincipal, AppError> {
        self.principal_for_user(username, role_code).await
    }

    /// 从 Cookie 头解析指定名称的 Cookie 值。
    ///
    /// 用 cookie crate 的 split_parse 解析（不做百分号解码），空段与首尾空白由它处理。
    pub fn cookie_value(header: Option<&str>, name: &str) -> Option<String> {
        let raw = header?;
        cookie::Cookie::split_parse(raw)
            .filter_map(Result::ok)
            .find(|cookie| cookie.name() == name)
            .map(|cookie| cookie.value().to_owned())
    }

    /// 解析请求携带的会话 Cookie 得到身份；没有可用凭据时返回 None。
    ///
    /// 认证关闭时直接返回超级用户；启用时只认同源会话 Cookie，
    /// 不接受 `Authorization` 头（该头在 Cargo 协议链路承载发布令牌）。
    /// 数据库故障返回服务端错误，不得当作未登录或回退角色权限。
    pub async fn authenticate(
        &self,
        cookie: Option<&str>,
    ) -> Result<Option<AdminPrincipal>, AppError> {
        if !self.enabled() {
            return Ok(Some(AdminPrincipal::new("local", AdminRole::SuperAdmin)));
        }
        let Some(value) = Self::cookie_value(cookie, self.cookie_name()) else {
            return Ok(None);
        };
        self.resolve_token(&value).await
    }

    /// 校验请求是否携带有效凭据，失败返回 401。
    pub async fn authorize(&self, cookie: Option<&str>) -> Result<AdminPrincipal, AppError> {
        self.authenticate(cookie)
            .await?
            .ok_or_else(|| self.unauthorized())
    }

    /// 把一个字符串当作会话令牌解析。
    async fn resolve_token(&self, raw: &str) -> Result<Option<AdminPrincipal>, AppError> {
        if !raw.starts_with(SESSION_VERSION) {
            return Ok(None);
        }
        let Some(claims) = self.verify_session(raw) else {
            return Ok(None);
        };
        self.principal_of_claims(claims).await
    }

    /// 查找配置里的当前账号并返回规范化用户名、当前角色与口令。
    fn config_credential(&self, username: &str) -> Option<(String, AdminRole, &str)> {
        let username = username.trim();
        if username.is_empty() {
            return None;
        }
        for user in &self.config.users {
            if user.username.trim().eq_ignore_ascii_case(username) {
                let role = AdminRole::parse(&user.role).unwrap_or(AdminRole::Viewer);
                return Some((
                    user.username.trim().to_owned(),
                    role,
                    user.password.as_str(),
                ));
            }
        }
        if self.config.has_superuser() && self.config.username.trim().eq_ignore_ascii_case(username)
        {
            return Some((
                self.config.username.trim().to_owned(),
                AdminRole::SuperAdmin,
                self.config.password.as_str(),
            ));
        }
        None
    }

    /// 配置账号的凭据版本：以独立会话密钥为密钥对账号与口令做 HMAC，令牌中不泄漏口令指纹。
    fn config_credential_version(
        &self,
        username: &str,
        password: &str,
    ) -> Result<String, AppError> {
        let mut message = Vec::new();
        message.extend_from_slice(CONFIG_CREDENTIAL_PREFIX.as_bytes());
        message.push(0);
        message.extend_from_slice(username.trim().to_ascii_lowercase().as_bytes());
        message.push(0);
        message.extend_from_slice(password.as_bytes());
        Ok(hex::encode(hmac_sha256(
            self.config.session_secret.as_bytes(),
            &message,
        )?))
    }

    /// 把令牌声明还原成身份：数据库账号以当前行为准，配置账号以当前配置为准。
    ///
    /// 数据库账号不存在或停用时直接拒绝，绝不回落到令牌里的角色或配置账号。
    async fn principal_of_claims(
        &self,
        claims: AdminSessionClaims,
    ) -> Result<Option<AdminPrincipal>, AppError> {
        match claims.subject {
            AdminSessionKind::Database => {
                let Some(users) = self.users.as_ref() else {
                    return Ok(None);
                };
                match users.session_subject(&claims.username).await? {
                    AdminSessionSubject::Active(credential) => {
                        if credential.credential_version.to_string() != claims.credential_version {
                            return Ok(None);
                        }
                        Ok(Some(
                            self.principal_for_user(&credential.username, &credential.role_code)
                                .await?,
                        ))
                    }
                    // 用户已停用或已删除：旧会话立即失效，且不允许回落到令牌角色。
                    AdminSessionSubject::Inactive | AdminSessionSubject::Absent => Ok(None),
                }
            }
            AdminSessionKind::Config => {
                let Some((username, role, password)) = self.config_credential(&claims.username)
                else {
                    return Ok(None);
                };
                if self.config_credential_version(&username, password)? != claims.credential_version
                {
                    return Ok(None);
                }
                let role_code = role_code_of(role);
                Ok(Some(
                    self.principal_from_session(&username, role_code).await?,
                ))
            }
        }
    }

    /// 签发配置账号会话令牌。
    ///
    /// 令牌自带过期时间、主体类型、凭据版本与角色编码，服务端不保存会话；
    /// 配置账号口令变更或账号移除后，重放校验立即失效。
    pub fn issue_session(&self, principal: &AdminPrincipal) -> Result<String, AppError> {
        let credential_version = match self.config_credential(&principal.username) {
            Some((username, _role, password)) => {
                self.config_credential_version(&username, password)?
            }
            None => String::new(),
        };
        self.issue_token(principal, AdminSessionKind::Config, &credential_version)
    }

    /// 签发数据库账号会话令牌；凭据版本来自登录时校验通过的 `admin_user.credential_version`。
    pub fn issue_database_session(
        &self,
        principal: &AdminPrincipal,
        credential_version: i64,
    ) -> Result<String, AppError> {
        self.issue_token(
            principal,
            AdminSessionKind::Database,
            &credential_version.to_string(),
        )
    }

    fn issue_token(
        &self,
        principal: &AdminPrincipal,
        subject: AdminSessionKind,
        credential_version: &str,
    ) -> Result<String, AppError> {
        let expires_at = self
            .clock
            .now()
            .timestamp()
            .saturating_add(i64::try_from(self.session_ttl_seconds()).unwrap_or(i64::MAX));
        let payload = format!(
            "{SESSION_VERSION}.{expires_at}.{}.{}.{}.{}",
            subject.as_str(),
            credential_version,
            hex::encode(principal.role_code.as_bytes()),
            hex::encode(principal.username.as_bytes())
        );
        let signature = hex::encode(hmac_sha256(
            self.config.session_secret.as_bytes(),
            payload.as_bytes(),
        )?);
        Ok(format!("{payload}.{signature}"))
    }

    /// 校验会话令牌，成功返回令牌声明。
    ///
    /// 角色、启用状态、删除状态与凭据版本都在重放时重新校验，收权或改口令立刻生效。
    pub fn verify_session(&self, raw: &str) -> Option<AdminSessionClaims> {
        let mut parts = raw.split('.');
        let version = parts.next()?;
        let expires_at = parts.next()?;
        let subject = parts.next()?;
        let credential_version = parts.next()?;
        let role = parts.next()?;
        let username = parts.next()?;
        let signature = parts.next()?;
        if parts.next().is_some() || version != SESSION_VERSION {
            return None;
        }
        let expires_at: i64 = expires_at.parse().ok()?;
        if expires_at <= self.clock.now().timestamp() {
            return None;
        }
        let payload = format!(
            "{SESSION_VERSION}.{expires_at}.{subject}.{credential_version}.{role}.{username}"
        );
        if !verify_hmac_sha256(
            self.config.session_secret.as_bytes(),
            payload.as_bytes(),
            signature,
        )
        .ok()?
        {
            return None;
        }
        let subject = AdminSessionKind::parse(subject)?;
        if credential_version.is_empty() {
            return None;
        }
        let role_code = decode_role_code(role)?;
        let username = String::from_utf8(hex::decode(username).ok()?).ok()?;
        if username.trim().is_empty() {
            return None;
        }
        Some(AdminSessionClaims {
            username,
            role_code,
            subject,
            credential_version: credential_version.to_owned(),
        })
    }

    /// 构造权限不足错误（403），指出缺少的业务权限。
    pub fn forbidden_permission(&self, permission: cratestack_common::Permission) -> AppError {
        if self.verbose_error() {
            AppError::with_message(
                ErrorCode::CargoOwnerForbidden,
                format!("当前账号权限不足，该操作需要 {}", permission.name()),
            )
        } else {
            AppError::new(ErrorCode::CargoOwnerForbidden)
        }
    }

    /// 构造未授权错误（401），按 verbose_error 决定是否给出细节。
    pub fn unauthorized(&self) -> AppError {
        if self.verbose_error() {
            AppError::with_message(ErrorCode::AdminUnauthorized, "管理端凭据缺失或无效")
        } else {
            AppError::with_message(ErrorCode::AdminUnauthorized, "Unauthorized")
        }
    }

    /// 构造权限不足错误（403）。
    pub fn forbidden(&self, required: AccessLevel) -> AppError {
        if self.verbose_error() {
            AppError::with_message(
                ErrorCode::CargoOwnerForbidden,
                format!("当前账号权限不足，该操作需要 {}", required.name()),
            )
        } else {
            AppError::new(ErrorCode::CargoOwnerForbidden)
        }
    }
}

/// 解出令牌里的角色编码（十六进制编码的 UTF-8）。
fn decode_role_code(encoded: &str) -> Option<String> {
    let bytes = hex::decode(encoded).ok()?;
    let code = String::from_utf8(bytes).ok()?;
    if code.trim().is_empty() {
        None
    } else {
        Some(code)
    }
}

/// 常量时间字节比较，交给 `subtle::ConstantTimeEq` 处理长度差异与内容。
fn constant_time_eq(expected: &[u8], candidate: &[u8]) -> bool {
    bool::from(expected.ct_eq(candidate))
}

/// 计算 HMAC-SHA256 原始字节（RFC 2104），签名与校验统一走 `hmac` crate。
fn hmac_sha256(key: &[u8], message: &[u8]) -> Result<[u8; 32], AppError> {
    let mut mac = new_hmac(key)?;
    mac.update(message);
    Ok(mac.finalize().into_bytes().into())
}

/// 用 `hmac` crate 的常量时间校验判断十六进制签名是否匹配。
fn verify_hmac_sha256(key: &[u8], message: &[u8], signature_hex: &str) -> Result<bool, AppError> {
    let Ok(signature) = hex::decode(signature_hex) else {
        return Ok(false);
    };
    let mut mac = new_hmac(key)?;
    mac.update(message);
    Ok(mac.verify_slice(&signature).is_ok())
}

/// 构造 HMAC-SHA256 实例；`Hmac` 仍以 `Result` 暴露密钥长度错误，这里统一映射为内部错误。
fn new_hmac(key: &[u8]) -> Result<Hmac<Sha256>, AppError> {
    Hmac::<Sha256>::new_from_slice(key)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use cratestack_common::Permission;
    use cratestack_config::AdminUserConfig;
    use std::sync::Mutex;

    const TEST_SESSION_SECRET: &str = "test-session-secret-0123456789abcdef";

    fn config(enabled: bool) -> AdminAuthConfig {
        AdminAuthConfig {
            enabled,
            session_secret: TEST_SESSION_SECRET.to_owned(),
            ..AdminAuthConfig::default()
        }
    }

    fn with_users() -> AdminAuthConfig {
        AdminAuthConfig {
            enabled: true,
            session_secret: TEST_SESSION_SECRET.to_owned(),
            username: "root".to_owned(),
            password: "root-pass".to_owned(),
            users: vec![
                AdminUserConfig {
                    username: "ops".to_owned(),
                    password: "ops-pass".to_owned(),
                    role: "operator".to_owned(),
                },
                AdminUserConfig {
                    username: "guest".to_owned(),
                    password: "guest-pass".to_owned(),
                    role: "viewer".to_owned(),
                },
            ],
            ..AdminAuthConfig::default()
        }
    }

    #[tokio::test]
    async fn disabled_auth_accepts_everything() {
        let auth = AdminAuth::new(config(false));
        let principal = auth
            .authenticate(None)
            .await
            .expect("认证关闭时查询不应失败")
            .expect("认证关闭时应放行");
        assert_eq!(principal.role_code, "super_admin");
        assert_eq!(principal.level(), AccessLevel::SuperAdmin);
    }

    #[tokio::test]
    async fn enabled_auth_requires_session_token() {
        let auth = AdminAuth::new(with_users());
        let principal = auth
            .authenticate_password("root", "root-pass")
            .expect("预置超级用户应可登录");
        let session = auth.issue_session(&principal).expect("签发会话应成功");
        assert_eq!(
            auth.authenticate(Some(&format!("cratestack_admin={session}")))
                .await
                .expect("查询角色不应失败")
                .map(|principal| principal.role_code),
            Some("super_admin".to_owned())
        );
        assert!(
            auth.authenticate(Some("cratestack_admin=bad"))
                .await
                .expect("无效令牌不应触发数据库查询")
                .is_none()
        );
        assert!(
            auth.authenticate(None)
                .await
                .expect("缺少 Cookie 不应失败")
                .is_none()
        );
    }

    #[test]
    fn password_login_maps_roles() {
        let auth = AdminAuth::new(with_users());
        let root = auth
            .authenticate_password("root", "root-pass")
            .expect("预置超级用户应可登录");
        assert_eq!(root.role_code, "super_admin");
        let ops = auth
            .authenticate_password("ops", "ops-pass")
            .expect("operator 应可登录");
        assert_eq!(ops.role_code, "operator");
        assert_eq!(ops.level(), AccessLevel::Operator);
        assert!(ops.permissions.contains(Permission::RustupWrite));
        assert!(!ops.permissions.contains(Permission::UserWrite));
        let guest = auth
            .authenticate_password("GUEST", "guest-pass")
            .expect("用户名不区分大小写");
        assert_eq!(guest.role_code, "viewer");
        assert!(!guest.permissions.contains(Permission::RustupWrite));
        assert!(auth.authenticate_password("ops", "wrong").is_none());
        assert!(auth.authenticate_password("nobody", "ops-pass").is_none());
        assert!(auth.authenticate_password("ops", "").is_none());
    }

    #[test]
    fn custom_role_principal_carries_its_own_scope() {
        let permissions = PermissionSet::from_permissions(&[Permission::RustupRead]);
        let principal = AdminPrincipal::with_role(
            "builder",
            "rustup_builder",
            AccessLevel::Operator,
            permissions,
        );
        assert_eq!(principal.role_code, "rustup_builder");
        assert_eq!(principal.level(), AccessLevel::Operator);
        assert_eq!(principal.permissions, permissions);
    }

    #[tokio::test]
    async fn session_token_round_trips() {
        let auth = AdminAuth::new(with_users());
        let principal = AdminPrincipal::new("ops", AdminRole::Operator);
        let token = auth.issue_session(&principal).expect("签发会话应成功");
        assert!(token.starts_with("v2."));
        let claims = auth.verify_session(&token).expect("签发的会话应可校验");
        assert_eq!(claims.username, "ops");
        assert_eq!(claims.role_code, "operator");
        assert_eq!(claims.subject, AdminSessionKind::Config);
        assert!(!claims.credential_version.is_empty());
        assert_eq!(
            auth.authenticate(Some(&format!("cratestack_admin={token}")))
                .await
                .expect("查询角色不应失败"),
            Some(principal)
        );
    }

    #[tokio::test]
    async fn session_token_rejects_tampering_and_expiry() {
        let auth = AdminAuth::new(with_users());
        let principal = AdminPrincipal::new("guest", AdminRole::Viewer);
        let token = auth.issue_session(&principal).expect("签发会话应成功");
        let mut parts = token.split('.').map(str::to_owned).collect::<Vec<_>>();
        parts[4] = hex::encode("super_admin");
        let tampered = parts.join(".");
        assert!(auth.verify_session(&tampered).is_none());
        assert!(auth.verify_session("v1.bad.1.6162.63").is_none());
        assert!(auth.verify_session("v2.1.config.1.6162.63").is_none());

        let mut expired = with_users();
        expired.session_ttl_ms = 0;
        let auth = AdminAuth::new(expired);
        assert!(
            auth.verify_session(&auth.issue_session(&principal).expect("签发会话应成功"),)
                .is_none()
        );
    }

    #[test]
    fn session_expiry_uses_injected_clock() {
        let start = DateTime::from_timestamp(1_700_000_000, 0).expect("测试时间戳应有效");
        let now = Arc::new(Mutex::new(start));
        let current = Arc::clone(&now);
        let clock = Clock::new(move || *current.lock().expect("测试时钟锁不应中毒"));
        let mut auth_config = with_users();
        auth_config.session_ttl_ms = 60_000;
        let auth = AdminAuth::new(auth_config).with_clock(clock);
        let principal = AdminPrincipal::new("ops", AdminRole::Operator);
        let token = auth.issue_session(&principal).expect("签发会话应成功");

        assert!(auth.verify_session(&token).is_some());
        *now.lock().expect("测试时钟锁不应中毒") = start + chrono::Duration::seconds(60);
        assert!(auth.verify_session(&token).is_none());
    }

    #[tokio::test]
    async fn config_password_change_invalidates_only_that_account() {
        let auth = AdminAuth::new(with_users());
        let token = auth
            .issue_session(&AdminPrincipal::new("ops", AdminRole::Operator))
            .expect("签发会话应成功");
        let mut changed = with_users();
        changed.users[0].password = "rotated".to_owned();
        let rotated = AdminAuth::new(changed);
        let principal = rotated
            .authenticate(Some(&format!("cratestack_admin={token}")))
            .await;
        assert!(principal.expect("查询角色不应失败").is_none());
        // 令牌签名本身仍有效，但重放认证会因口令指纹不匹配而拒绝。
        assert!(rotated.verify_session(&token).is_some());
        // 其他配置账号的会话不受影响。
        let other = AdminAuth::new(with_users());
        let guest = other
            .issue_session(&AdminPrincipal::new("guest", AdminRole::Viewer))
            .expect("签发会话应成功");
        assert!(rotated.verify_session(&guest).is_some());
    }

    #[tokio::test]
    async fn session_secret_rotation_invalidates_tokens() {
        let auth = AdminAuth::new(with_users());
        let token = auth
            .issue_session(&AdminPrincipal::new("ops", AdminRole::Operator))
            .expect("签发会话应成功");
        let mut rotated_config = with_users();
        rotated_config.session_secret = "rotated-session-secret-0123456789abcdef".to_owned();
        let rotated = AdminAuth::new(rotated_config);
        assert!(rotated.verify_session(&token).is_none());
        assert!(
            rotated
                .authenticate(Some(&format!("cratestack_admin={token}")))
                .await
                .expect("查询角色不应失败")
                .is_none()
        );
    }

    #[tokio::test]
    async fn config_account_removal_and_role_change_take_effect() {
        let auth = AdminAuth::new(with_users());
        let token = auth
            .issue_session(&AdminPrincipal::new("ops", AdminRole::Operator))
            .expect("签发会话应成功");
        let mut demoted = with_users();
        demoted.users[0].role = "viewer".to_owned();
        let demoted = AdminAuth::new(demoted);
        let principal = demoted
            .authenticate(Some(&format!("cratestack_admin={token}")))
            .await
            .expect("查询角色不应失败")
            .expect("账号仍在且口令未变，会话应继续有效");
        assert_eq!(principal.role_code, "viewer");
        assert_eq!(principal.level(), AccessLevel::Viewer);

        let mut removed = with_users();
        removed.users.retain(|user| user.username != "ops");
        let removed = AdminAuth::new(removed);
        assert!(
            removed
                .authenticate(Some(&format!("cratestack_admin={token}")))
                .await
                .expect("查询账号不应失败")
                .is_none()
        );
    }

    #[test]
    fn cookie_value_matches_by_name() {
        let header = Some("a=1; cratestack_admin=tok; b=2");
        assert_eq!(
            AdminAuth::cookie_value(header, "cratestack_admin"),
            Some("tok".to_owned())
        );
        assert_eq!(AdminAuth::cookie_value(header, "missing"), None);
    }

    #[tokio::test]
    async fn authorize_accepts_session_cookie() {
        let auth = AdminAuth::new(with_users());
        let principal = auth
            .authenticate_password("root", "root-pass")
            .expect("预置超级用户应可登录");
        let session = auth.issue_session(&principal).expect("签发会话应成功");
        assert!(
            auth.authorize(Some(&format!("cratestack_admin={session}")))
                .await
                .is_ok()
        );
        assert!(auth.authorize(Some("cratestack_admin=bad")).await.is_err());
        assert!(auth.authorize(None).await.is_err());
    }

    #[test]
    fn forbidden_message_depends_on_verbosity() {
        let auth = AdminAuth::new(config(true));
        assert_eq!(auth.forbidden(AccessLevel::Operator).status(), 403);
        assert_eq!(
            auth.forbidden(AccessLevel::Operator).message(),
            ErrorCode::CargoOwnerForbidden.default_message()
        );
        let mut verbose = config(true);
        verbose.verbose_error = true;
        let auth = AdminAuth::new(verbose);
        assert!(
            auth.forbidden(AccessLevel::Operator)
                .message()
                .contains("OPERATOR")
        );
    }
}
