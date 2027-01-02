//! Webhook 与管理端配置。

use super::*;

/// Webhook 投递配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebhookConfig {
    /// 是否启用 Webhook 投递循环，默认 true；关闭后事件仍入队但不投递。
    pub enabled: bool,
    /// 投递循环执行间隔，默认 5000 ms。
    pub dispatch_delay_ms: u64,
    /// 单次投递超时，默认 10000 ms。
    pub timeout_ms: u64,
    /// 单条投递最大尝试次数（含首次），默认 5。
    pub max_attempts: u32,
    /// 失败重试指数退避基数，默认 30000 ms；第 attempt 次失败后等待基数 × 2^(attempt-1) 毫秒，单次上限 86400000 ms。
    pub retry_backoff_ms: u64,
    /// 终态投递记录（Succeeded/Failed）保留时长，默认 30 天，0 表示不清理。
    pub delivery_retention_ms: u64,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dispatch_delay_ms: 5_000,
            timeout_ms: 10_000,
            max_attempts: 5,
            retry_backoff_ms: 30_000,
            delivery_retention_ms: 30 * 24 * 60 * 60 * 1000,
        }
    }
}

impl WebhookConfig {
    /// 生效的投递间隔：0 回退 5000 ms。
    pub fn effective_dispatch_delay_ms(&self) -> u64 {
        if self.dispatch_delay_ms == 0 {
            5_000
        } else {
            self.dispatch_delay_ms
        }
    }
}

/// 管理端配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminConfig {
    pub auth: AdminAuthConfig,
}

/// 管理端会话认证配置。
///
/// 两种凭据形态可以并存，登录接口按「用户表 → 超管凭据」顺序匹配：
///
/// - `users`：角色化账号，可配置多个，按 `role` 区分权限；
/// - `username` + `password`：配置文件预设的超级用户，等价于一条 `role = "super_admin"` 的用户。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminAuthConfig {
    /// 是否启用管理端认证。关闭时全部请求按超级用户放行，仅用于本机调试。
    pub enabled: bool,
    /// 预设超级用户名，与 `password` 同时非空时生效。
    pub username: String,
    /// 预设超级用户口令，禁止写入仓库配置文件。
    pub password: String,
    /// 角色化账号列表。
    pub users: Vec<AdminUserConfig>,
    pub cookie_name: String,
    /// 会话令牌签名密钥；启用认证时必填且至少 32 字节，独立于登录口令，轮换后旧会话全部失效。
    pub session_secret: String,
    pub session_ttl_ms: u64,
    pub cookie_secure: bool,
    pub verbose_error: bool,
}

impl std::fmt::Debug for AdminAuthConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminAuthConfig")
            .field("enabled", &self.enabled)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("users", &self.users)
            .field("cookie_name", &self.cookie_name)
            .field("session_secret", &"<redacted>")
            .field("session_ttl_ms", &self.session_ttl_ms)
            .field("cookie_secure", &self.cookie_secure)
            .field("verbose_error", &self.verbose_error)
            .finish()
    }
}

impl Default for AdminAuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            username: String::new(),
            password: String::new(),
            users: Vec::new(),
            cookie_name: "cratestack_admin".to_owned(),
            session_secret: String::new(),
            session_ttl_ms: 43_200_000,
            cookie_secure: false,
            verbose_error: false,
        }
    }
}

impl AdminAuthConfig {
    /// 预设超级用户是否已配置（用户名与口令都非空）。
    pub fn has_superuser(&self) -> bool {
        !self.username.trim().is_empty() && !self.password.is_empty()
    }
}

/// 角色化账号配置。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminUserConfig {
    pub username: String,
    /// 口令，禁止写入仓库配置文件。
    pub password: String,
    /// 角色名：`super_admin` / `operator` / `viewer`，不区分大小写。
    pub role: String,
}

impl std::fmt::Debug for AdminUserConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminUserConfig")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("role", &self.role)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_documented_values() {
        let config = Config::default();
        assert_eq!(config.server.port, 8080);
        assert_eq!(config.server.request_body_limit_bytes, 8_589_934_592);
        assert_eq!(config.server.shutdown_timeout_ms, 30_000);
        assert_eq!(config.server.request_timeout_ms, 30_000);
        assert_eq!(config.local_scan.sync_request_timeout_ms, 1_800_000);
        assert_eq!(config.logging.format, LogFormat::Plain);
        assert_eq!(config.logging.timezone.as_str(), "Asia/Shanghai");
        assert!(config.logging.file_enabled);
        assert!(config.logging.console_enabled);
        assert_eq!(config.database.url, "sqlite://data/cratestack.db");
        assert_eq!(config.database.max_connections, 8);
        assert_eq!(config.database.min_connections, 1);
        assert_eq!(config.database.acquire_timeout_ms, 3_000);
        assert_eq!(config.local_scan.sha256_parallelism, 4);
        assert_eq!(config.storage.root, PathBuf::from("./data"));
        assert!(!config.storage.fsync);
        assert_eq!(config.deployment.mode, DeploymentMode::Auto);
        assert_eq!(config.deployment.probe_timeout_ms, 2_000);
        assert_eq!(config.search.cache_max_entries, 512);
        assert!(!config.cargo.auth.enabled);
        assert!(config.cargo.auth.login_url.is_empty());
        assert!(config.cargo.auth.update_last_used_time);
        assert!(config.cargo.import.allow_partial);
        assert_eq!(config.cargo.import.batch_size, 100);
        assert!(config.cargo.merge.proxy_index_enabled);
        assert_eq!(config.cargo.merge.proxy_index_max_bytes, 8_388_608);
        assert!(config.cargo.merge.proxy_index_local_first);
        assert_eq!(config.cargo.merge.proxy_index_local_wait_ms, 400);
        assert_eq!(config.admin.auth.cookie_name, "cratestack_admin");
        assert_eq!(config.admin.auth.session_ttl_ms, 43_200_000);
        assert!(config.admin.auth.session_secret.is_empty());
        assert_eq!(config.proxy.concurrency.effective_max(), 128);
        assert_eq!(config.proxy.concurrency.effective_cargo(), 128);
        assert_eq!(config.proxy.concurrency.effective_rustup(), 128);
        assert_eq!(
            config.proxy.concurrency.effective_acquire_timeout(),
            std::time::Duration::from_secs(30)
        );
        assert_eq!(config.proxy.fetch.endpoint_plan_cache_ttl_ms, 20_000);
        assert!(config.proxy.fetch.hedge_enabled);
        assert_eq!(config.proxy.fetch.hedge_delay_ms, 400);
        assert_eq!(
            config.proxy.cargo.upstream_index.as_deref(),
            Some("https://rsproxy.cn/index/")
        );
        assert_eq!(
            config.proxy.rustup.update_root.as_deref(),
            Some("https://rsproxy.cn/rustup")
        );
        assert_eq!(config.proxy.cache.cargo_index_ttl_ms, 1_800_000);
        assert_eq!(config.proxy.cache.orphan_retention_ms, 2_592_000_000);
        assert_eq!(config.proxy.cache.eviction_target_percent, 90);
        assert_eq!(config.proxy.cache.swr_max_concurrency, 64);
        assert_eq!(config.export_retention.ttl_ms, 604_800_000);
        assert_eq!(config.export_retention.cleanup_delay_ms, 3_600_000);
        assert_eq!(config.export_retention.max_total_bytes, 0);
        assert_eq!(config.export_capacity.min_free_bytes, 10_737_418_240);
        assert!((config.export_capacity.effective_safety_factor() - 1.2).abs() < f64::EPSILON);
        assert_eq!(config.export_capacity.effective_max_concurrent_jobs(), 1);
        assert_eq!(config.import_staging.ttl_ms, 86_400_000);
        assert_eq!(config.import_staging.cleanup_delay_ms, 3_600_000);
        assert!(config.import_capacity.enabled);
        assert_eq!(config.import_capacity.min_free_bytes, 0);
        assert!((config.import_capacity.effective_safety_factor() - 3.0).abs() < f64::EPSILON);
    }

    #[test]
    fn log_format_parse_accepts_plain_and_json() {
        assert_eq!(LogFormat::parse("plain"), Some(LogFormat::Plain));
        assert_eq!(LogFormat::parse(" PLAIN "), Some(LogFormat::Plain));
        assert_eq!(LogFormat::parse("json"), Some(LogFormat::Json));
        assert_eq!(LogFormat::parse("text"), None);
        assert_eq!(LogFormat::parse("yaml"), None);
    }

    #[test]
    fn log_timezone_accepts_iana_local_utc_and_fixed_offsets() {
        assert_eq!(
            LogTimezone::parse("Asia/Shanghai").unwrap().as_str(),
            "Asia/Shanghai"
        );
        assert_eq!(LogTimezone::parse("").unwrap().as_str(), "local");
        assert_eq!(LogTimezone::parse("UTC").unwrap().as_str(), "UTC");
        assert_eq!(LogTimezone::parse("+08:00").unwrap().as_str(), "+08:00");
        assert_eq!(LogTimezone::parse("-0530").unwrap().as_str(), "-0530");
        assert!(LogTimezone::parse("+24:00").is_err());
        assert!(LogTimezone::parse("Not/AZone").is_err());
    }

    #[test]
    fn fixed_offset_parser_covers_colon_and_compact_forms() {
        assert_eq!(parse_fixed_offset("+08:00"), Some(8 * 3600));
        assert_eq!(parse_fixed_offset("-05:30"), Some(-5 * 3600 - 30 * 60));
        assert_eq!(parse_fixed_offset("+0530"), Some(5 * 3600 + 30 * 60));
        assert_eq!(parse_fixed_offset("0800"), None);
        assert_eq!(parse_fixed_offset("+24:00"), None);
    }

    #[test]
    fn proxy_concurrency_overrides_inherit_global_max() {
        let config = ProxyConcurrencyConfig {
            max: 16,
            cargo: Some(4),
            rustup: None,
            acquire_timeout_ms: 5_000,
        };
        assert_eq!(config.effective_cargo(), 4);
        assert_eq!(config.effective_rustup(), 16);

        let zero = ProxyConcurrencyConfig {
            max: 0,
            cargo: Some(0),
            rustup: Some(0),
            acquire_timeout_ms: 0,
        };
        assert_eq!(zero.effective_cargo(), 128);
        assert_eq!(zero.effective_rustup(), 128);
    }

    #[test]
    fn intranet_is_detected() {
        assert!(DeploymentMode::Intranet.is_intranet());
        assert!(!DeploymentMode::Mixed.is_intranet());
    }

    #[test]
    fn debug_output_redacts_database_and_admin_credentials() {
        let mut config = Config::default();
        config.database.url = "postgres://cratestack:db-password@localhost/cratestack".to_owned();
        config.database.password = Some("database-secret".to_owned());
        config.admin.auth.username = "root".to_owned();
        config.admin.auth.password = "root-password".to_owned();
        config.admin.auth.session_secret = "session-signing-secret".to_owned();
        config.admin.auth.users = vec![AdminUserConfig {
            username: "ops".to_owned(),
            password: "ops-password".to_owned(),
            role: "operator".to_owned(),
        }];

        let rendered = format!("{config:?}");
        for secret in [
            "db-password",
            "database-secret",
            "root-password",
            "session-signing-secret",
            "ops-password",
        ] {
            assert!(!rendered.contains(secret), "Debug 输出泄露敏感值 {secret}");
        }
        assert!(rendered.contains("<redacted>"));
    }
}
