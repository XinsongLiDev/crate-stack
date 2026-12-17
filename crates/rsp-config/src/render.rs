//! 配置快照渲染（`--print-config`）。
//!
//! 输出为 TOML，字段与 `config/default.toml` 一致；口令类字段在渲染前替换为 `***`，
//! 因此结果可以安全贴进工单或日志。

use crate::loader::ConfigError;
use crate::model::Config;

/// 口令脱敏占位符。
pub const REDACTED: &str = "***";

/// 把配置渲染为 TOML 文本，口令字段已脱敏。
pub fn render(config: &Config) -> Result<String, ConfigError> {
    let mut redacted = config.clone();
    redact(&mut redacted);
    toml::to_string(&redacted).map_err(|source| ConfigError::Render { source })
}

/// 就地把口令字段替换为占位符。
fn redact(config: &mut Config) {
    if !config.admin.auth.password.is_empty() {
        config.admin.auth.password = REDACTED.to_owned();
    }
    if !config.admin.auth.session_secret.is_empty() {
        config.admin.auth.session_secret = REDACTED.to_owned();
    }
    for user in &mut config.admin.auth.users {
        if !user.password.is_empty() {
            user.password = REDACTED.to_owned();
        }
    }
    config.database.url = mask_url_password(&config.database.url);
    if config
        .database
        .password
        .as_deref()
        .is_some_and(|value| !value.is_empty())
    {
        config.database.password = Some(REDACTED.to_owned());
    }
}

/// 把 `scheme://user:password@host` 中的口令替换为占位符；无口令时原样返回。
fn mask_url_password(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let authority_start = scheme_end + 3;
    let Some(at) = url[authority_start..].find('@') else {
        return url.to_owned();
    };
    let credentials = &url[authority_start..authority_start + at];
    let Some(colon) = credentials.find(':') else {
        return url.to_owned();
    };
    let mut masked = String::with_capacity(url.len());
    masked.push_str(&url[..authority_start + colon + 1]);
    masked.push_str(REDACTED);
    masked.push_str(&url[authority_start + at..]);
    masked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_database_password_and_admin_password() {
        let mut config = Config::default();
        config.database.url = "postgres://rust_rsp:s3cret@db.internal:5432/rust_rsp".to_owned();
        config.admin.auth.password = "super-secret".to_owned();
        config.admin.auth.session_secret = "session-signing-secret".to_owned();

        let text = render(&config).expect("配置应可渲染");

        assert!(!text.contains("s3cret"));
        assert!(!text.contains("super-secret"));
        assert!(!text.contains("session-signing-secret"));
        assert!(text.contains("postgres://rust_rsp:***@db.internal:5432/rust_rsp"));
        assert!(text.contains("***"));
    }

    #[test]
    fn keeps_url_without_credentials() {
        assert_eq!(
            mask_url_password("sqlite://data/rsp.db"),
            "sqlite://data/rsp.db"
        );
        assert_eq!(mask_url_password("data/rsp.db"), "data/rsp.db");
        assert_eq!(
            mask_url_password("postgres://rust_rsp@localhost/rust_rsp"),
            "postgres://rust_rsp@localhost/rust_rsp"
        );
    }

    #[test]
    fn renders_defaults_as_toml() {
        let text = render(&Config::default()).expect("默认配置应可渲染");
        assert!(text.contains("[server]"));
        assert!(text.contains("port = 8080"));
    }

    #[test]
    fn masks_external_database_password() {
        let mut config = Config::default();
        config.database.url = "postgres://db.internal:5432/rust_rsp".to_owned();
        config.database.username = Some("rust_rsp".to_owned());
        config.database.password = Some("p@ss:word/with#chars".to_owned());

        let text = render(&config).expect("配置应可渲染");

        assert!(!text.contains("p@ss:word/with#chars"));
        assert!(text.contains("password = \"***\""));
    }
}
