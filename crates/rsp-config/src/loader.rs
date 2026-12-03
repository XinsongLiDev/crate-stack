//! 配置加载与校验。
//!
//! 加载顺序见 `docs/protocols/config.md`：
//! 默认值 → `config/default.toml` → `RSP_` 环境变量（`__` 分隔层级）→ 命令行。
//! 加载失败必须启动即退出，禁止带病启动。

use std::path::{Path, PathBuf};

use crate::model::{
    Config, DEFAULT_PROXY_INDEX_MAX_BYTES, DeploymentMode, LicenseUnknownPolicy, LogFormat,
    METRICS_MIN_SAMPLE_INTERVAL_MS,
};

/// 默认配置文件相对路径。
pub const DEFAULT_CONFIG_PATH: &str = "config/default.toml";

/// 配置加载错误。
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// 配置文件读取失败。
    #[error("读取配置文件失败 {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// 配置文件解析失败。
    #[error("解析配置文件失败 {path}: {source}")]
    Parse {
        path: String,
        #[source]
        source: toml::de::Error,
    },
    /// 环境变量取值非法。
    #[error("环境变量取值非法 {key}: {value}")]
    Env { key: String, value: String },
    /// 配置校验失败。
    #[error("配置校验失败: {0}")]
    Invalid(String),
}

/// 按默认路径加载配置；`config/default.toml` 不存在时仅使用默认值与环境变量。
pub fn load_default() -> Result<Config, ConfigError> {
    let path = PathBuf::from(DEFAULT_CONFIG_PATH);
    load(if path.exists() {
        Some(path.as_path())
    } else {
        None
    })
}

/// 按「默认值 → 指定文件 → 环境变量」的顺序加载配置。
pub fn load(path: Option<&Path>) -> Result<Config, ConfigError> {
    let mut config = match path {
        Some(path) if path.exists() => {
            let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
                path: path.display().to_string(),
                source,
            })?;
            toml::from_str(&text).map_err(|source| ConfigError::Parse {
                path: path.display().to_string(),
                source,
            })?
        }
        _ => Config::default(),
    };

    apply_env(&mut config)?;
    normalize(&mut config);
    validate(&config)?;
    Ok(config)
}

fn env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn parse_env<T: std::str::FromStr>(key: &str) -> Result<Option<T>, ConfigError> {
    match env(key) {
        None => Ok(None),
        Some(value) => value
            .trim()
            .parse::<T>()
            .map(Some)
            .map_err(|_| ConfigError::Env {
                key: key.to_owned(),
                value,
            }),
    }
}

/// 解析逗号分隔的列表，去空白并丢掉空项。
fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn apply_env(config: &mut Config) -> Result<(), ConfigError> {
    if let Some(value) = env("RSP_SERVER__HOST") {
        config.server.host = value;
    }
    if let Some(value) = parse_env::<u16>("RSP_SERVER__PORT")? {
        config.server.port = value;
    }
    if let Some(value) = env("RSP_SERVER__PUBLIC_BASE_URL") {
        config.server.public_base_url = Some(value);
    }
    if let Some(value) = parse_env::<u64>("RSP_SERVER__REQUEST_BODY_LIMIT_BYTES")? {
        config.server.request_body_limit_bytes = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_SERVER__REQUEST_TIMEOUT_MS")? {
        config.server.request_timeout_ms = value;
    }
    if let Some(value) = env("RSP_SERVER__CORS__ALLOWED_ORIGINS") {
        config.server.cors.allowed_origins = value
            .split(',')
            .map(str::trim)
            .filter(|origin| !origin.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if let Some(value) = parse_env::<usize>("RSP_SEARCH__CACHE_MAX_ENTRIES")? {
        config.search.cache_max_entries = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_METRICS__SAMPLE_INTERVAL_MS")? {
        config.metrics.sample_interval_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_LOGGING__FILE_ENABLED")? {
        config.logging.file_enabled = value;
    }
    if let Some(value) = env("RSP_LOGGING__FORMAT") {
        config.logging.format = LogFormat::parse(&value).ok_or_else(|| ConfigError::Env {
            key: "RSP_LOGGING__FORMAT".to_owned(),
            value,
        })?;
    }
    if let Some(value) = env("RSP_LOGGING__TIMEZONE") {
        config.logging.timezone = value.parse().map_err(|_| ConfigError::Env {
            key: "RSP_LOGGING__TIMEZONE".to_owned(),
            value,
        })?;
    }
    if let Some(value) = env("RSP_LOGGING__DIRECTORY") {
        config.logging.directory = value.into();
    }
    if let Some(value) = env("RSP_LOGGING__MAX_FILE_SIZE") {
        config.logging.max_file_size = value.parse().map_err(|_| ConfigError::Env {
            key: "RSP_LOGGING__MAX_FILE_SIZE".to_owned(),
            value,
        })?;
    }
    if let Some(value) = parse_env::<u64>("RSP_LOGGING__ARCHIVE_AFTER_DAYS")? {
        config.logging.archive_after_days = value;
    }
    if let Some(value) = env("RSP_LOGGING__MAX_TOTAL_SIZE") {
        config.logging.max_total_size = value.parse().map_err(|_| ConfigError::Env {
            key: "RSP_LOGGING__MAX_TOTAL_SIZE".to_owned(),
            value,
        })?;
    }
    if let Some(value) = parse_env::<u64>("RSP_LOGGING__CLEANUP_INTERVAL_MS")? {
        config.logging.cleanup_interval_ms = value;
    }
    if let Some(value) = env("RSP_DATABASE__URL") {
        config.database.url = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_DATABASE__MAX_CONNECTIONS")? {
        config.database.max_connections = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_DATABASE__MIN_CONNECTIONS")? {
        config.database.min_connections = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_DATABASE__ACQUIRE_TIMEOUT_MS")? {
        config.database.acquire_timeout_ms = value;
    }
    if let Some(value) = env("RSP_STORAGE__ROOT") {
        config.storage.root = value.into();
    }
    if let Some(value) = env("RSP_DEPLOYMENT__MODE") {
        config.deployment.mode = DeploymentMode::parse(&value).ok_or_else(|| ConfigError::Env {
            key: "RSP_DEPLOYMENT__MODE".to_owned(),
            value,
        })?;
    }
    if let Some(value) = parse_env::<bool>("RSP_DEPLOYMENT__OFFLINE_LOCK")? {
        config.deployment.offline_lock = value;
    }
    if let Some(value) = env("RSP_ADMIN__AUTH__TOKEN") {
        config.admin.auth.token = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_CARGO__AUTH__ENABLED")? {
        config.cargo.auth.enabled = value;
    }
    if let Some(value) = env("RSP_CARGO__AUTH__LOGIN_URL") {
        config.cargo.auth.login_url = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_CARGO__MERGE__PROXY_INDEX_ENABLED")? {
        config.cargo.merge.proxy_index_enabled = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_CARGO__GOVERNANCE__RELEASE_AGE_ENABLED")? {
        config.cargo.governance.release_age_enabled = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CARGO__GOVERNANCE__RELEASE_AGE_MIN_MINUTES")? {
        config.cargo.governance.release_age_min_minutes = value;
    }
    if let Some(value) = env("RSP_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES") {
        config.cargo.governance.release_age_exempt_crates = split_list(&value);
    }
    if let Some(value) = parse_env::<bool>("RSP_CARGO__GOVERNANCE__LICENSE_FILTER_ENABLED")? {
        config.cargo.governance.license_filter_enabled = value;
    }
    if let Some(value) = env("RSP_CARGO__GOVERNANCE__LICENSE_ALLOWED") {
        config.cargo.governance.license_allowed = split_list(&value);
    }
    if let Some(value) = env("RSP_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY") {
        config.cargo.governance.license_unknown_policy = LicenseUnknownPolicy::parse(&value)
            .ok_or_else(|| ConfigError::Env {
                key: "RSP_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY".to_owned(),
                value,
            })?;
    }
    if let Some(value) = env("RSP_CARGO__GOVERNANCE__LICENSE_EXEMPT_CRATES") {
        config.cargo.governance.license_exempt_crates = split_list(&value);
    }
    if let Some(value) = parse_env::<bool>("RSP_WEBHOOK__ENABLED")? {
        config.webhook.enabled = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_WEBHOOK__DISPATCH_DELAY_MS")? {
        config.webhook.dispatch_delay_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_WEBHOOK__TIMEOUT_MS")? {
        config.webhook.timeout_ms = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_WEBHOOK__MAX_ATTEMPTS")? {
        config.webhook.max_attempts = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_WEBHOOK__RETRY_BACKOFF_MS")? {
        config.webhook.retry_backoff_ms = value;
    }
    if let Some(value) = env("RSP_PROXY__RUSTUP__CLIENT_DIST_SERVER") {
        let trimmed = value.trim();
        config.proxy.rustup.client_dist_server = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    Ok(())
}

/// 归一化配置：内网硬边界与零值回退。
fn normalize(config: &mut Config) {
    if config
        .proxy
        .rustup
        .client_dist_server
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        config.proxy.rustup.client_dist_server = None;
    }
    if config.cargo.merge.proxy_index_max_bytes == 0 {
        config.cargo.merge.proxy_index_max_bytes = DEFAULT_PROXY_INDEX_MAX_BYTES;
    }
    if config.deployment.mode.is_intranet() {
        config.deployment.offline_lock = true;
        config.deployment.direct_upload_enabled = false;
        config.deployment.online_rustup_enabled = false;
        config.deployment.cargo_proxy_fetch_enabled = false;
        config.deployment.network_probe_enabled = false;
    }
}

fn validate(config: &Config) -> Result<(), ConfigError> {
    if config.server.port == 0 {
        return Err(ConfigError::Invalid("server.port 不能为 0".to_owned()));
    }
    for origin in &config.server.cors.allowed_origins {
        let origin = origin.trim();
        if origin == "*" {
            return Err(ConfigError::Invalid(
                "server.cors.allowed_origins 不支持通配符 `*`，必须显式列出来源".to_owned(),
            ));
        }
        if !(origin.starts_with("http://") || origin.starts_with("https://")) {
            return Err(ConfigError::Invalid(format!(
                "server.cors.allowed_origins 中的来源 `{origin}` 必须是 http:// 或 https:// 开头的完整来源"
            )));
        }
    }
    if let Some(value) = config.proxy.rustup.client_dist_server.as_deref() {
        let value = value.trim();
        if !value.is_empty() && !(value.starts_with("http://") || value.starts_with("https://")) {
            return Err(ConfigError::Invalid(format!(
                "proxy.rustup.client_dist_server 中的 {} 必须是 http:// 或 https:// 开头的完整地址",
                value
            )));
        }
    }
    if config.logging.cleanup_interval_ms == 0 {
        return Err(ConfigError::Invalid(
            "logging.cleanup_interval_ms 必须大于 0".to_owned(),
        ));
    }
    if config.database.max_connections == 0 {
        return Err(ConfigError::Invalid(
            "database.max_connections 必须大于 0".to_owned(),
        ));
    }
    if config.database.min_connections > config.database.max_connections {
        return Err(ConfigError::Invalid(
            "database.min_connections 不能大于 database.max_connections".to_owned(),
        ));
    }
    if config.admin.auth.enabled && config.admin.auth.token.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "admin.auth.enabled 为 true 时 admin.auth.token 不能为空".to_owned(),
        ));
    }
    if !(1..=100).contains(&config.proxy.cache.eviction_target_percent) {
        return Err(ConfigError::Invalid(
            "proxy.cache.eviction_target_percent 必须在 1 到 100 之间".to_owned(),
        ));
    }
    if config.proxy.cache.swr_max_concurrency == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.swr_max_concurrency 必须大于 0".to_owned(),
        ));
    }
    if config.cargo.import.batch_size == 0 {
        return Err(ConfigError::Invalid(
            "cargo.import.batch_size 必须大于 0".to_owned(),
        ));
    }
    if config.cargo.governance.release_age_enabled
        && config.cargo.governance.release_age_min_minutes == 0
    {
        return Err(ConfigError::Invalid(
            "cargo.governance.release_age_enabled 为 true 时 cargo.governance.release_age_min_minutes 必须大于 0"
                .to_owned(),
        ));
    }
    if config.cargo.governance.license_filter_enabled
        && config.cargo.governance.license_allowed.is_empty()
    {
        return Err(ConfigError::Invalid(
            "cargo.governance.license_filter_enabled 为 true 时 cargo.governance.license_allowed 不能为空"
                .to_owned(),
        ));
    }
    if config.chunk_upload.session_ttl_ms == 0 {
        return Err(ConfigError::Invalid(
            "chunk_upload.session_ttl_ms 必须大于 0".to_owned(),
        ));
    }
    if config.chunk_upload.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "chunk_upload.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.local_scan.fixed_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "local_scan.fixed_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.local_scan.lease_ttl_ms == 0 {
        return Err(ConfigError::Invalid(
            "local_scan.lease_ttl_ms 必须大于 0".to_owned(),
        ));
    }
    if config.search.cache_max_entries == 0 {
        return Err(ConfigError::Invalid(
            "search.cache_max_entries 必须大于 0".to_owned(),
        ));
    }
    if config.metrics.sample_interval_ms < METRICS_MIN_SAMPLE_INTERVAL_MS {
        return Err(ConfigError::Invalid(format!(
            "metrics.sample_interval_ms 必须大于等于 {METRICS_MIN_SAMPLE_INTERVAL_MS}"
        )));
    }
    let parallelism = config.local_scan.sha256_parallelism;
    if parallelism != -1 && !(1..=32).contains(&parallelism) {
        return Err(ConfigError::Invalid(
            "local_scan.sha256_parallelism 只能为 -1 或 1..=32".to_owned(),
        ));
    }
    if config.rustup_sync.counter_refresh_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "rustup_sync.counter_refresh_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.rustup_release_sync.fixed_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "rustup_release_sync.fixed_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.proxy.cache.swr_queue_capacity == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.swr_queue_capacity 必须大于 0".to_owned(),
        ));
    }
    if config.proxy.cache.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.export_retention.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "export_retention.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.export_retention.max_total_bytes < 0 {
        return Err(ConfigError::Invalid(
            "export_retention.max_total_bytes 不能为负数".to_owned(),
        ));
    }
    if config.export_capacity.min_free_bytes < 0 {
        return Err(ConfigError::Invalid(
            "export_capacity.min_free_bytes 不能为负数".to_owned(),
        ));
    }
    if !config.export_capacity.safety_factor.is_finite()
        || config.export_capacity.safety_factor <= 0.0
    {
        return Err(ConfigError::Invalid(
            "export_capacity.safety_factor 必须为大于 0 的有限数".to_owned(),
        ));
    }
    if config.import_staging.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "import_staging.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.job_queue.worker_count == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.worker_count 必须大于 0".to_owned(),
        ));
    }
    if config.job_queue.queue_capacity == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.queue_capacity 必须大于 0".to_owned(),
        ));
    }
    if config.job_queue.recover_lookback_ms == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.recover_lookback_ms 必须大于 0".to_owned(),
        ));
    }
    if config.webhook.dispatch_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "webhook.dispatch_delay_ms 必须大于 0".to_owned(),
        ));
    }
    if config.webhook.timeout_ms == 0 {
        return Err(ConfigError::Invalid(
            "webhook.timeout_ms 必须大于 0".to_owned(),
        ));
    }
    if config.webhook.max_attempts == 0 {
        return Err(ConfigError::Invalid(
            "webhook.max_attempts 必须大于 0".to_owned(),
        ));
    }
    if config.proxy.presets.external_path.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "proxy.presets.external_path 不能为空，如需禁用外部预设请删除该配置段".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let config = load(Some(Path::new("/nonexistent/rsp.toml"))).expect("默认配置应可用");
        assert_eq!(config.server.port, 8080);
    }

    #[test]
    fn intranet_mode_forces_offline_capabilities() {
        let mut config = Config::default();
        config.deployment.mode = DeploymentMode::Intranet;
        normalize(&mut config);
        assert!(config.deployment.offline_lock);
        assert!(!config.deployment.direct_upload_enabled);
        assert!(!config.deployment.online_rustup_enabled);
        assert!(!config.deployment.cargo_proxy_fetch_enabled);
        assert!(!config.deployment.network_probe_enabled);
    }

    #[test]
    fn proxy_cache_cleanup_delay_must_be_positive() {
        let mut config = load_default().expect("默认配置应可加载");
        config.proxy.cache.cleanup_delay_ms = 0;
        let error = validate(&config).expect_err("0 清理周期应校验失败");
        assert!(error.to_string().contains("proxy.cache.cleanup_delay_ms"));
    }

    #[test]
    fn cors_origins_are_validated() {
        let mut config = Config::default();
        config.server.cors.allowed_origins = vec!["*".to_owned()];
        assert!(validate(&config).is_err());
        config.server.cors.allowed_origins = vec!["repo.example.com".to_owned()];
        assert!(validate(&config).is_err());
        config.server.cors.allowed_origins = vec!["https://repo.example.com".to_owned()];
        assert!(validate(&config).is_ok());
    }

    #[test]
    fn client_dist_server_must_be_absolute_http_url() {
        let mut config = Config::default();
        config.proxy.rustup.client_dist_server = Some("mirror.example.com".to_owned());
        let error = validate(&config).expect_err("缺少 scheme 应校验失败");
        assert!(
            error
                .to_string()
                .contains("proxy.rustup.client_dist_server")
        );
        config.proxy.rustup.client_dist_server = Some("https://mirror.example.com".to_owned());
        assert!(validate(&config).is_ok());
        config.proxy.rustup.client_dist_server = None;
        assert!(validate(&config).is_ok());
    }

    #[test]
    fn enabled_auth_requires_token() {
        let mut config = Config::default();
        config.admin.auth.enabled = true;
        assert!(validate(&config).is_err());
    }
}
