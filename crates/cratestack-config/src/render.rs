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
pub(crate) fn mask_url_password(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        // 无法解析的连接串如果带有 userinfo，宁可整体脱敏也不冒险输出原始口令。
        return if url.contains("://") && url.contains('@') {
            REDACTED.to_owned()
        } else {
            url.to_owned()
        };
    };
    if parsed.password().is_none() {
        return url.to_owned();
    }
    if parsed.set_password(Some(REDACTED)).is_err() {
        return url.to_owned();
    }
    parsed.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_database_password_and_admin_password() {
        let mut config = Config::default();
        config.database.url = "postgres://cratestack:s3cret@db.internal:5432/cratestack".to_owned();
        config.admin.auth.password = "super-secret".to_owned();
        config.admin.auth.session_secret = "session-signing-secret".to_owned();

        let text = render(&config).expect("配置应可渲染");

        assert!(!text.contains("s3cret"));
        assert!(!text.contains("super-secret"));
        assert!(!text.contains("session-signing-secret"));
        assert!(text.contains("postgres://cratestack:***@db.internal:5432/cratestack"));
        assert!(text.contains("***"));
    }

    #[test]
    fn masks_percent_encoded_and_nested_at_passwords() {
        let encoded = mask_url_password("postgres://u:p%40ss@db.internal:5432/cratestack");
        assert_eq!(encoded, "postgres://u:***@db.internal:5432/cratestack");
        let nested = mask_url_password("postgres://u:p@ss@db.internal/cratestack");
        assert!(!nested.contains("ss@db.internal"), "{nested}");
        assert!(nested.contains(":***@db.internal"), "{nested}");
    }

    #[test]
    fn mask_url_password_hides_secret_when_url_is_malformed() {
        let malformed = mask_url_password("postgres://u:do-not-leak@");
        assert_eq!(malformed, REDACTED);
    }

    #[test]
    fn keeps_url_without_credentials() {
        assert_eq!(
            mask_url_password("sqlite://data/cratestack.db"),
            "sqlite://data/cratestack.db"
        );
        assert_eq!(
            mask_url_password("data/cratestack.db"),
            "data/cratestack.db"
        );
        assert_eq!(
            mask_url_password("postgres://cratestack@localhost/cratestack"),
            "postgres://cratestack@localhost/cratestack"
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
        config.database.url = "postgres://db.internal:5432/cratestack".to_owned();
        config.database.username = Some("cratestack".to_owned());
        config.database.password = Some("p@ss:word/with#chars".to_owned());

        let text = render(&config).expect("配置应可渲染");

        assert!(!text.contains("p@ss:word/with#chars"));
        assert!(text.contains("password = \"***\""));
    }
}
