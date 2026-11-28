//! 管理端共享 token 认证。
//!
//! 语义对齐 Java 版 `AdminAuthService`：认证关闭时恒通过；启用时要求双方均非空白，
//! 并做常量时间比较，避免长度与内容泄漏。

use rsp_common::{AppError, ErrorCode};
use rsp_config::AdminAuthConfig;

/// 管理端认证器。
#[derive(Debug, Clone)]
pub struct AdminAuth {
    config: AdminAuthConfig,
}

impl AdminAuth {
    /// 由配置构造。
    pub fn new(config: AdminAuthConfig) -> Self {
        Self { config }
    }

    /// 认证是否启用。
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// 会话 Cookie 名称。
    pub fn cookie_name(&self) -> &str {
        &self.config.cookie_name
    }

    /// 会话有效期（秒），用于 `Max-Age`。
    pub fn session_ttl_seconds(&self) -> u64 {
        self.config.session_ttl_ms / 1000
    }

    /// Cookie 是否带 `Secure`。
    pub fn cookie_secure(&self) -> bool {
        self.config.cookie_secure
    }

    /// 是否在错误信息中暴露细节。
    pub fn verbose_error(&self) -> bool {
        self.config.verbose_error
    }

    /// 校验候选 token。
    ///
    /// 认证关闭时恒为真；启用时要求预期值与候选值均非空白，再做常量时间比较。
    pub fn is_valid(&self, candidate: &str) -> bool {
        if !self.enabled() {
            return true;
        }
        // 对齐 Java 版：空白判定后按原始字节比较，不做 trim，避免 `token ` 通过校验。
        let expected = self.config.token.as_str();
        if expected.trim().is_empty() || candidate.trim().is_empty() {
            return false;
        }
        constant_time_eq(expected.as_bytes(), candidate.as_bytes())
    }

    /// 从 `Authorization` 头解析 Bearer token。
    ///
    /// 对齐 Java 版：去空白后长度必须大于 7，且前 7 个字符忽略大小写等于 `Bearer `。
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

    /// 从 `Cookie` 头解析指定名称的 Cookie 值。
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

    /// 校验请求是否携带有效凭据：优先 `Authorization: Bearer`，其次会话 Cookie。
    pub fn authorize(
        &self,
        authorization: Option<&str>,
        cookie: Option<&str>,
    ) -> Result<(), AppError> {
        if !self.enabled() {
            return Ok(());
        }
        if let Some(token) = Self::bearer_token(authorization)
            && self.is_valid(&token)
        {
            return Ok(());
        }
        if let Some(value) = Self::cookie_value(cookie, self.cookie_name())
            && self.is_valid(&value)
        {
            return Ok(());
        }
        Err(self.unauthorized())
    }

    /// 构造未授权错误，按 `verbose_error` 决定是否给出细节。
    pub fn unauthorized(&self) -> AppError {
        if self.verbose_error() {
            AppError::with_message(ErrorCode::AdminUnauthorized, "管理端 token 缺失或无效")
        } else {
            AppError::with_message(ErrorCode::AdminUnauthorized, "Unauthorized")
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config(enabled: bool, token: &str) -> AdminAuthConfig {
        AdminAuthConfig {
            enabled,
            token: token.to_owned(),
            ..AdminAuthConfig::default()
        }
    }

    #[test]
    fn disabled_auth_accepts_everything() {
        let auth = AdminAuth::new(config(false, ""));
        assert!(auth.is_valid("anything"));
        assert!(auth.authorize(None, None).is_ok());
    }

    #[test]
    fn enabled_auth_requires_matching_token() {
        let auth = AdminAuth::new(config(true, "s3cret"));
        assert!(auth.is_valid("s3cret"));
        assert!(!auth.is_valid("s3cre"));
        assert!(!auth.is_valid(""));
        assert!(!auth.is_valid("s3cret "));
    }

    #[test]
    fn blank_configured_token_never_validates() {
        let auth = AdminAuth::new(config(true, "   "));
        assert!(!auth.is_valid("anything"));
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

    #[test]
    fn authorize_falls_back_to_cookie() {
        let auth = AdminAuth::new(config(true, "s3cret"));
        assert!(auth.authorize(Some("Bearer s3cret"), None).is_ok());
        assert!(auth.authorize(None, Some("rust_rsp_admin=s3cret")).is_ok());
        assert!(auth.authorize(Some("Bearer bad"), None).is_err());
    }
}
