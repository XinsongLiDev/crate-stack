//! 管理端认证：账号口令、兼容共享令牌与无状态会话 Cookie。
//!
//! 认证关闭时一切请求按超级用户放行；启用后凭据分为三类，按「账号列表 → 预置超级用户 →
//! 兼容共享 token」的优先级匹配：
//!
//! - 账号列表 admin.auth.users：username + password + role，角色决定访问级别；
//! - 预置超级用户 admin.auth.username / admin.auth.password；
//! - 兼容共享 token admin.auth.token：只有 token、没有用户名，命中后按超级用户授权。
//!
//! 登录成功后签发无状态会话令牌（v1.<过期时间>.<角色>.<用户名十六进制>.<签名>），
//! 签名密钥由当前全部凭据派生：改口令即让旧会话全部失效，无需额外的会话表。
//! 口令与会话签名都用常量时间比较，避免长度与内容通过耗时泄漏。

use chrono::Utc;
use std::sync::Arc;

use super::role::AdminRoleService;
use super::user::{AdminSessionSubject, AdminUserService};
use rsp_common::{
    AccessLevel, AdminRole, AppError, ErrorCode, PermissionSet, fallback_level,
    fallback_permissions, role_code_of,
};
use rsp_config::AdminAuthConfig;
use sha2::{Digest, Sha256};

/// 会话令牌版本前缀。
const SESSION_VERSION: &str = "v1";

/// 会话令牌里解析出的声明：用户名与角色编码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminSessionClaims {
    /// 登录名。
    pub username: String,
    /// 角色编码；自定义角色即其编码，内置角色为 super_admin / operator / viewer。
    pub role_code: String,
}

/// 会话签名密钥的派生前缀，修改它等同于让全部会话失效。
const SECRET_PREFIX: &str = "rust-rsp-admin-session";

/// 认证成功后得到的身份。
///
/// 角色用稳定编码表示，既覆盖内置角色也覆盖数据库里的自定义角色；
/// 访问级别与权限集合在认证时从角色解析出来，随身份一起下发给请求扩展。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminPrincipal {
    /// 用户名；共享 token 登录时为 token，认证关闭时为 local。
    pub username: String,
    /// 角色编码，如 super_admin / operator / viewer 或自定义编码。
    pub role_code: String,
    /// 访问级别。
    pub level: AccessLevel,
    /// 权限集合。
    pub permissions: PermissionSet,
}

impl AdminPrincipal {
    /// 按内置角色构造（配置里的账号列表与共享 token 走这条路）。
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
}

impl AdminAuth {
    /// 由配置构造，不含角色服务：数据库账号不可用，只支持配置里的账号与共享 token。
    pub fn new(config: AdminAuthConfig) -> Self {
        Self {
            config,
            roles: None,
            users: None,
        }
    }

    /// 附带角色服务构造：支持数据库账号，角色级别与权限从 admin_role 读取。
    pub fn with_roles(config: AdminAuthConfig, roles: Arc<AdminRoleService>) -> Self {
        Self {
            config,
            roles: Some(roles),
            users: None,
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
        }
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

    /// 校验候选共享 token（兼容旧部署）。
    ///
    /// 认证关闭时恒为真；启用时要求预期值与候选值均非空白，再做常量时间比较。
    pub fn is_valid(&self, candidate: &str) -> bool {
        if !self.enabled() {
            return true;
        }
        // 空白判定后按原始字节比较，不做 trim，避免末尾带空格的候选值通过校验。
        let expected = self.config.token.as_str();
        if expected.trim().is_empty() || candidate.trim().is_empty() {
            return false;
        }
        constant_time_eq(expected.as_bytes(), candidate.as_bytes())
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

    /// 用数据库用户的角色解析身份：级别与权限来自角色行，行缺失时按内置角色兜底。
    pub async fn principal_for_user(&self, username: &str, role_code: &str) -> AdminPrincipal {
        let (level, permissions) = match &self.roles {
            Some(roles) => (
                roles
                    .level_of(role_code)
                    .await
                    .unwrap_or_else(|_| fallback_level(role_code)),
                roles
                    .permissions_of(role_code)
                    .await
                    .unwrap_or_else(|_| fallback_permissions(role_code)),
            ),
            None => (fallback_level(role_code), fallback_permissions(role_code)),
        };
        AdminPrincipal::with_role(username, role_code, level, permissions)
    }

    /// 会话令牌里只有角色编码，重放时重新解析级别与权限，角色被收权立即生效。
    pub async fn principal_from_session(&self, username: &str, role_code: &str) -> AdminPrincipal {
        self.principal_for_user(username, role_code).await
    }

    /// 从 Authorization 头解析 Bearer token。
    ///
    /// 去空白后长度必须大于 7，且前 7 个字符忽略大小写等于 Bearer 加固一个空格。
    pub fn bearer_token(header: Option<&str>) -> Option<String> {
        let raw = header?.trim();
        if raw.len() <= 7 {
            return None;
        }
        let (scheme, token) = raw.split_at(7);
        if !scheme.eq_ignore_ascii_case("Bearer ") {
            return None;
        }
        let token = token.trim();
        if token.is_empty() {
            None
        } else {
            Some(token.to_owned())
        }
    }

    /// 从 Cookie 头解析指定名称的 Cookie 值。
    pub fn cookie_value(header: Option<&str>, name: &str) -> Option<String> {
        let raw = header?;
        for part in raw.split(';') {
            let part = part.trim();
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            if key.trim() == name {
                return Some(value.trim().to_owned());
            }
        }
        None
    }

    /// 解析请求携带的凭据得到身份；没有任何可用凭据时返回 None。
    ///
    /// 认证关闭时直接返回超级用户；启用时先看 Authorization: Bearer，再看会话 Cookie，
    /// 两者都接受「无状态会话令牌」与「兼容共享 token」两种形态。
    pub async fn authenticate(
        &self,
        authorization: Option<&str>,
        cookie: Option<&str>,
    ) -> Option<AdminPrincipal> {
        if !self.enabled() {
            return Some(AdminPrincipal::new("local", AdminRole::SuperAdmin));
        }
        if let Some(token) = Self::bearer_token(authorization)
            && let Some(principal) = self.resolve_token(&token).await
        {
            return Some(principal);
        }
        if let Some(value) = Self::cookie_value(cookie, self.cookie_name())
            && let Some(principal) = self.resolve_token(&value).await
        {
            return Some(principal);
        }
        None
    }

    /// 校验请求是否携带有效凭据，失败返回 401。
    pub async fn authorize(
        &self,
        authorization: Option<&str>,
        cookie: Option<&str>,
    ) -> Result<AdminPrincipal, AppError> {
        self.authenticate(authorization, cookie)
            .await
            .ok_or_else(|| self.unauthorized())
    }

    /// 把一个字符串当作凭据解析：会话令牌优先，其次兼容共享 token。
    async fn resolve_token(&self, raw: &str) -> Option<AdminPrincipal> {
        if raw.starts_with(SESSION_VERSION)
            && let Some(claims) = self.verify_session(raw)
        {
            return self.principal_of_claims(claims).await;
        }
        if self.is_valid(raw) {
            return Some(AdminPrincipal::new("token", AdminRole::SuperAdmin));
        }
        None
    }

    /// 把令牌声明还原成身份：数据库账号以当前行为准，配置账号按令牌里的角色兜底。
    async fn principal_of_claims(&self, claims: AdminSessionClaims) -> Option<AdminPrincipal> {
        if let Some(users) = &self.users {
            match users.session_subject(&claims.username).await.ok()? {
                AdminSessionSubject::Active(credential) => {
                    return Some(
                        self.principal_for_user(&credential.username, &credential.role_code)
                            .await,
                    );
                }
                // 用户已停用：旧会话立即失效。
                AdminSessionSubject::Inactive => return None,
                AdminSessionSubject::Absent => {}
            }
        }
        Some(
            self.principal_from_session(&claims.username, &claims.role_code)
                .await,
        )
    }

    /// 签发会话令牌。
    ///
    /// 令牌自带过期时间与角色编码，服务端不保存会话；配置里的口令变更即让旧令牌失效，
    /// 数据库用户则由重放时的角色与启用状态决定是否继续有效。
    pub fn issue_session(&self, principal: &AdminPrincipal) -> String {
        let expires_at = Utc::now()
            .timestamp()
            .saturating_add(self.session_ttl_seconds() as i64);
        let payload = format!(
            "{SESSION_VERSION}.{expires_at}.{}.{}",
            hex::encode(principal.role_code.as_bytes()),
            hex::encode(principal.username.as_bytes())
        );
        let signature = hex::encode(hmac_sha256(&self.secret(), payload.as_bytes()));
        format!("{payload}.{signature}")
    }

    /// 校验会话令牌，成功返回令牌声称的用户名与角色编码。
    ///
    /// 令牌里只放角色编码，级别与权限在重放时重新解析，角色收权立刻生效。
    pub fn verify_session(&self, raw: &str) -> Option<AdminSessionClaims> {
        let mut parts = raw.split('.');
        let version = parts.next()?;
        let expires_at = parts.next()?;
        let role = parts.next()?;
        let username = parts.next()?;
        let signature = parts.next()?;
        if parts.next().is_some() || version != SESSION_VERSION {
            return None;
        }
        let expires_at: i64 = expires_at.parse().ok()?;
        if expires_at <= Utc::now().timestamp() {
            return None;
        }
        let payload = format!("{SESSION_VERSION}.{expires_at}.{role}.{username}");
        let expected = hex::encode(hmac_sha256(&self.secret(), payload.as_bytes()));
        if !constant_time_eq(expected.as_bytes(), signature.as_bytes()) {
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
        })
    }

    /// 由当前全部凭据派生会话签名密钥。
    fn secret(&self) -> Vec<u8> {
        let mut hasher = Sha256::new();
        hasher.update(SECRET_PREFIX.as_bytes());
        for value in [
            self.config.token.as_str(),
            self.config.username.as_str(),
            self.config.password.as_str(),
            self.config.cookie_name.as_str(),
        ] {
            hasher.update([0u8]);
            hasher.update(value.as_bytes());
        }
        for user in &self.config.users {
            hasher.update([0u8]);
            hasher.update(user.username.trim().as_bytes());
            hasher.update([1u8]);
            hasher.update(user.password.as_bytes());
            hasher.update([2u8]);
            hasher.update(user.role.trim().to_ascii_lowercase().as_bytes());
        }
        hasher.finalize().to_vec()
    }

    /// 构造权限不足错误（403），指出缺少的业务权限。
    pub fn forbidden_permission(&self, permission: rsp_common::Permission) -> AppError {
        if self.verbose_error() {
            AppError::with_message(
                ErrorCode::AdminForbidden,
                format!("当前账号权限不足，该操作需要 {}", permission.name()),
            )
        } else {
            AppError::new(ErrorCode::AdminForbidden)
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
                ErrorCode::AdminForbidden,
                format!("当前账号权限不足，该操作需要 {}", required.name()),
            )
        } else {
            AppError::new(ErrorCode::AdminForbidden)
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

/// 常量时间字节比较：长度差异只影响结果，不提前返回。
fn constant_time_eq(expected: &[u8], candidate: &[u8]) -> bool {
    let mut diff = (expected.len() ^ candidate.len()) as u8;
    let len = expected.len().max(candidate.len());
    for index in 0..len {
        let left = expected.get(index).copied().unwrap_or(0);
        let right = candidate.get(index).copied().unwrap_or(0);
        diff |= left ^ right;
    }
    diff == 0
}

/// 手写 HMAC-SHA256（RFC 2104），避免为一次签名引入额外依赖。
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner_pad = block.map(|byte| byte ^ 0x36);
    let outer_pad = block.map(|byte| byte ^ 0x5c);
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsp_common::Permission;
    use rsp_config::AdminUserConfig;

    fn config(enabled: bool, token: &str) -> AdminAuthConfig {
        AdminAuthConfig {
            enabled,
            token: token.to_owned(),
            ..AdminAuthConfig::default()
        }
    }

    fn with_users() -> AdminAuthConfig {
        AdminAuthConfig {
            enabled: true,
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
        let auth = AdminAuth::new(config(false, ""));
        assert!(auth.is_valid("anything"));
        let principal = auth
            .authenticate(None, None)
            .await
            .expect("认证关闭时应放行");
        assert_eq!(principal.role_code, "super_admin");
        assert_eq!(principal.level(), AccessLevel::SuperAdmin);
    }

    #[tokio::test]
    async fn enabled_auth_requires_matching_token() {
        let auth = AdminAuth::new(config(true, "s3cret"));
        assert!(auth.is_valid("s3cret"));
        assert!(!auth.is_valid("s3cre"));
        assert!(!auth.is_valid(""));
        assert!(!auth.is_valid("s3cret "));
        assert_eq!(
            auth.authenticate(Some("Bearer s3cret"), None)
                .await
                .map(|principal| principal.role_code),
            Some("super_admin".to_owned())
        );
        assert!(auth.authenticate(Some("Bearer bad"), None).await.is_none());
        assert!(auth.authenticate(None, None).await.is_none());
    }

    #[test]
    fn blank_configured_token_never_validates() {
        let auth = AdminAuth::new(config(true, "   "));
        assert!(!auth.is_valid("anything"));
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
        let token = auth.issue_session(&principal);
        assert!(token.starts_with("v1."));
        let claims = auth.verify_session(&token).expect("签发的会话应可校验");
        assert_eq!(claims.username, "ops");
        assert_eq!(claims.role_code, "operator");
        assert_eq!(
            auth.authenticate(Some(&format!("Bearer {token}")), None)
                .await,
            Some(principal.clone())
        );
        assert_eq!(
            auth.authenticate(None, Some(&format!("rust_rsp_admin={token}")))
                .await,
            Some(principal)
        );
    }

    #[tokio::test]
    async fn session_token_rejects_tampering_and_expiry() {
        let auth = AdminAuth::new(with_users());
        let principal = AdminPrincipal::new("guest", AdminRole::Viewer);
        let token = auth.issue_session(&principal);
        let mut parts = token.split('.').map(str::to_owned).collect::<Vec<_>>();
        parts[2] = hex::encode("super_admin");
        let tampered = parts.join(".");
        assert!(auth.verify_session(&tampered).is_none());
        assert!(auth.verify_session("v1.bad.1.6162.63").is_none());
        assert!(auth.verify_session("v2.1.1.6162.63").is_none());

        let mut expired = with_users();
        expired.session_ttl_ms = 0;
        let auth = AdminAuth::new(expired);
        assert!(
            auth.verify_session(&auth.issue_session(&principal))
                .is_none()
        );
    }

    #[test]
    fn session_secret_follows_credentials() {
        let auth = AdminAuth::new(with_users());
        let token = auth.issue_session(&AdminPrincipal::new("ops", AdminRole::Operator));
        let mut changed = with_users();
        changed.password = "rotated".to_owned();
        let rotated = AdminAuth::new(changed);
        assert!(rotated.verify_session(&token).is_none());
    }

    #[test]
    fn bearer_token_is_case_insensitive() {
        assert_eq!(
            AdminAuth::bearer_token(Some("bearer abc")),
            Some("abc".to_owned())
        );
        assert_eq!(
            AdminAuth::bearer_token(Some("Bearer abc")),
            Some("abc".to_owned())
        );
        assert_eq!(AdminAuth::bearer_token(Some("Bearer")), None);
        assert_eq!(AdminAuth::bearer_token(Some("Token abc")), None);
    }

    #[test]
    fn cookie_value_matches_by_name() {
        let header = Some("a=1; rust_rsp_admin=tok; b=2");
        assert_eq!(
            AdminAuth::cookie_value(header, "rust_rsp_admin"),
            Some("tok".to_owned())
        );
        assert_eq!(AdminAuth::cookie_value(header, "missing"), None);
    }

    #[tokio::test]
    async fn authorize_falls_back_to_cookie() {
        let auth = AdminAuth::new(config(true, "s3cret"));
        assert!(auth.authorize(Some("Bearer s3cret"), None).await.is_ok());
        assert!(
            auth.authorize(None, Some("rust_rsp_admin=s3cret"))
                .await
                .is_ok()
        );
        assert!(auth.authorize(Some("Bearer bad"), None).await.is_err());
    }

    #[test]
    fn forbidden_message_depends_on_verbosity() {
        let auth = AdminAuth::new(config(true, "s3cret"));
        assert_eq!(auth.forbidden(AccessLevel::Operator).status(), 403);
        assert_eq!(
            auth.forbidden(AccessLevel::Operator).message(),
            ErrorCode::AdminForbidden.default_message()
        );
        let mut verbose = config(true, "s3cret");
        verbose.verbose_error = true;
        let auth = AdminAuth::new(verbose);
        assert!(
            auth.forbidden(AccessLevel::Operator)
                .message()
                .contains("OPERATOR")
        );
    }
}
