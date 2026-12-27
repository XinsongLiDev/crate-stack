//! 环境变量覆盖、归一化与配置校验。

use super::*;
use crate::{ByteSize, LogTimezone};

/// 统一处理单条环境变量覆盖：取环境变量 → 空白判空 → 解析 → 赋值。
///
/// 未设置的变量与仅空白值的变量都按未设置处理；解析失败返回 ConfigError::Env，
/// 错误中带有完整环境变量名与原始取值。field_path 是描述表中的目标字段路径元信息。
fn apply_env_value<T>(
    config: &mut Config,
    key: &'static str,
    _field_path: &'static str,
    parse: fn(&str) -> Option<T>,
    assign: impl FnOnce(&mut Config, T),
) -> Result<(), ConfigError> {
    let Ok(raw) = std::env::var(key) else {
        return Ok(());
    };
    if raw.trim().is_empty() {
        return Ok(());
    }
    let Some(value) = parse(&raw) else {
        return Err(ConfigError::Env {
            key: key.to_owned(),
            value: raw,
        });
    };
    assign(config, value);
    Ok(())
}

/// 按 FromStr 解析去空白后的文本，供数字、布尔、字节数与日志时区复用。
fn parse_from_str<T>(value: &str) -> Option<T>
where
    T: std::str::FromStr,
{
    value.trim().parse::<T>().ok()
}

/// 按 FromStr 解析后包装为 Some，用于可选数值字段。
fn parse_some_from_str<T>(value: &str) -> Option<Option<T>>
where
    T: std::str::FromStr,
{
    value.trim().parse::<T>().ok().map(Some)
}

/// 原样保留字符串取值（仅用于已判空的环境变量文本）。
fn parse_raw(value: &str) -> Option<String> {
    Some(value.to_owned())
}

/// 把非空文本包装为 Some，用于可选字符串字段。
fn parse_some_raw(value: &str) -> Option<Option<String>> {
    Some(Some(value.to_owned()))
}

/// 解析路径字段。
fn parse_path(value: &str) -> Option<std::path::PathBuf> {
    Some(value.into())
}

/// 解析逗号分隔列表，去空白并丢弃空项。
fn parse_csv_list(value: &str) -> Option<Vec<String>> {
    Some(split_list(value))
}

/// 解析日志格式枚举。
fn parse_log_format(value: &str) -> Option<LogFormat> {
    LogFormat::parse(value)
}

/// 解析部署模式枚举。
fn parse_deployment_mode(value: &str) -> Option<DeploymentMode> {
    DeploymentMode::parse(value)
}

/// 解析许可证未知策略枚举。
fn parse_license_unknown_policy(value: &str) -> Option<LicenseUnknownPolicy> {
    LicenseUnknownPolicy::parse(value)
}

/// 解析可选的客户端分发前缀：去空白后为空返回 None，否则保留去空白后的文本。
fn parse_trimmed_optional(value: &str) -> Option<Option<String>> {
    let trimmed = value.trim();
    Some((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

/// 环境变量覆盖描述表：环境变量名 → 目标字段路径 → 解析函数 → 赋值目标字段。
pub(super) fn apply_env(config: &mut Config) -> Result<(), ConfigError> {
    apply_env_value(
        config,
        "CRATESTACK_SERVER__HOST",
        "server.host",
        parse_raw,
        |target, value| target.server.host = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__PORT",
        "server.port",
        parse_from_str::<u16>,
        |target, value| target.server.port = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__PUBLIC_BASE_URL",
        "server.public_base_url",
        parse_some_raw,
        |target, value| target.server.public_base_url = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__REQUEST_BODY_LIMIT_BYTES",
        "server.request_body_limit_bytes",
        parse_from_str::<u64>,
        |target, value| target.server.request_body_limit_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__REQUEST_TIMEOUT_MS",
        "server.request_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.server.request_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__EMBED_WEB",
        "server.embed_web",
        parse_from_str::<bool>,
        |target, value| target.server.embed_web = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS",
        "server.cors.allowed_origins",
        parse_csv_list,
        |target, value| target.server.cors.allowed_origins = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SEARCH__CACHE_MAX_ENTRIES",
        "search.cache_max_entries",
        parse_from_str::<usize>,
        |target, value| target.search.cache_max_entries = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_METRICS__SAMPLE_INTERVAL_MS",
        "metrics.sample_interval_ms",
        parse_from_str::<u64>,
        |target, value| target.metrics.sample_interval_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__FILE_ENABLED",
        "logging.file_enabled",
        parse_from_str::<bool>,
        |target, value| target.logging.file_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__CONSOLE_ENABLED",
        "logging.console_enabled",
        parse_from_str::<bool>,
        |target, value| target.logging.console_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__FORMAT",
        "logging.format",
        parse_log_format,
        |target, value| target.logging.format = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__TIMEZONE",
        "logging.timezone",
        parse_from_str::<LogTimezone>,
        |target, value| target.logging.timezone = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__DIRECTORY",
        "logging.directory",
        parse_path,
        |target, value| target.logging.directory = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__MAX_FILE_SIZE",
        "logging.max_file_size",
        parse_from_str::<ByteSize>,
        |target, value| target.logging.max_file_size = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__ARCHIVE_AFTER_DAYS",
        "logging.archive_after_days",
        parse_from_str::<u64>,
        |target, value| target.logging.archive_after_days = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__MAX_TOTAL_SIZE",
        "logging.max_total_size",
        parse_from_str::<ByteSize>,
        |target, value| target.logging.max_total_size = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOGGING__CLEANUP_INTERVAL_MS",
        "logging.cleanup_interval_ms",
        parse_from_str::<u64>,
        |target, value| target.logging.cleanup_interval_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__URL",
        "database.url",
        parse_raw,
        |target, value| target.database.url = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__USERNAME",
        "database.username",
        parse_some_raw,
        |target, value| target.database.username = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__PASSWORD",
        "database.password",
        parse_some_raw,
        |target, value| target.database.password = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__MAX_CONNECTIONS",
        "database.max_connections",
        parse_from_str::<u32>,
        |target, value| target.database.max_connections = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__MIN_CONNECTIONS",
        "database.min_connections",
        parse_from_str::<u32>,
        |target, value| target.database.min_connections = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DATABASE__ACQUIRE_TIMEOUT_MS",
        "database.acquire_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.database.acquire_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_STORAGE__ROOT",
        "storage.root",
        parse_path,
        |target, value| target.storage.root = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_STORAGE__USAGE_CACHE_TTL_MS",
        "storage.usage_cache_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.storage.usage_cache_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__MODE",
        "deployment.mode",
        parse_deployment_mode,
        |target, value| target.deployment.mode = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__OFFLINE_LOCK",
        "deployment.offline_lock",
        parse_from_str::<bool>,
        |target, value| target.deployment.offline_lock = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__USERNAME",
        "admin.auth.username",
        parse_raw,
        |target, value| target.admin.auth.username = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__PASSWORD",
        "admin.auth.password",
        parse_raw,
        |target, value| target.admin.auth.password = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__USERS",
        "admin.auth.users",
        parse_admin_users,
        |target, value| target.admin.auth.users = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__AUTH__ENABLED",
        "cargo.auth.enabled",
        parse_from_str::<bool>,
        |target, value| target.cargo.auth.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__AUTH__LOGIN_URL",
        "cargo.auth.login_url",
        parse_raw,
        |target, value| target.cargo.auth.login_url = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__MERGE__PROXY_INDEX_ENABLED",
        "cargo.merge.proxy_index_enabled",
        parse_from_str::<bool>,
        |target, value| target.cargo.merge.proxy_index_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_ENABLED",
        "cargo.governance.release_age_enabled",
        parse_from_str::<bool>,
        |target, value| target.cargo.governance.release_age_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_MIN_MINUTES",
        "cargo.governance.release_age_min_minutes",
        parse_from_str::<u64>,
        |target, value| target.cargo.governance.release_age_min_minutes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES",
        "cargo.governance.release_age_exempt_crates",
        parse_csv_list,
        |target, value| target.cargo.governance.release_age_exempt_crates = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__LICENSE_FILTER_ENABLED",
        "cargo.governance.license_filter_enabled",
        parse_from_str::<bool>,
        |target, value| target.cargo.governance.license_filter_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__LICENSE_ALLOWED",
        "cargo.governance.license_allowed",
        parse_csv_list,
        |target, value| target.cargo.governance.license_allowed = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY",
        "cargo.governance.license_unknown_policy",
        parse_license_unknown_policy,
        |target, value| target.cargo.governance.license_unknown_policy = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__GOVERNANCE__LICENSE_EXEMPT_CRATES",
        "cargo.governance.license_exempt_crates",
        parse_csv_list,
        |target, value| target.cargo.governance.license_exempt_crates = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_WEBHOOK__ENABLED",
        "webhook.enabled",
        parse_from_str::<bool>,
        |target, value| target.webhook.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS",
        "webhook.dispatch_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.webhook.dispatch_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_WEBHOOK__TIMEOUT_MS",
        "webhook.timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.webhook.timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_WEBHOOK__MAX_ATTEMPTS",
        "webhook.max_attempts",
        parse_from_str::<u32>,
        |target, value| target.webhook.max_attempts = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS",
        "webhook.retry_backoff_ms",
        parse_from_str::<u64>,
        |target, value| target.webhook.retry_backoff_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__FORWARD_HEADERS",
        "server.forward_headers",
        parse_from_str::<bool>,
        |target, value| target.server.forward_headers = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_SERVER__SHUTDOWN_TIMEOUT_MS",
        "server.shutdown_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.server.shutdown_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__DIRECT_UPLOAD_ENABLED",
        "deployment.direct_upload_enabled",
        parse_from_str::<bool>,
        |target, value| target.deployment.direct_upload_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__ONLINE_RUSTUP_ENABLED",
        "deployment.online_rustup_enabled",
        parse_from_str::<bool>,
        |target, value| target.deployment.online_rustup_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__CARGO_PROXY_FETCH_ENABLED",
        "deployment.cargo_proxy_fetch_enabled",
        parse_from_str::<bool>,
        |target, value| target.deployment.cargo_proxy_fetch_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__NETWORK_PROBE_ENABLED",
        "deployment.network_probe_enabled",
        parse_from_str::<bool>,
        |target, value| target.deployment.network_probe_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__PROBE_TIMEOUT_MS",
        "deployment.probe_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.deployment.probe_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_DEPLOYMENT__PROBE_CACHE_TTL_MS",
        "deployment.probe_cache_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.deployment.probe_cache_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__ENABLED",
        "admin.auth.enabled",
        parse_from_str::<bool>,
        |target, value| target.admin.auth.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__COOKIE_NAME",
        "admin.auth.cookie_name",
        parse_raw,
        |target, value| target.admin.auth.cookie_name = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__SESSION_SECRET",
        "admin.auth.session_secret",
        parse_raw,
        |target, value| target.admin.auth.session_secret = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__SESSION_TTL_MS",
        "admin.auth.session_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.admin.auth.session_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__COOKIE_SECURE",
        "admin.auth.cookie_secure",
        parse_from_str::<bool>,
        |target, value| target.admin.auth.cookie_secure = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_ADMIN__AUTH__VERBOSE_ERROR",
        "admin.auth.verbose_error",
        parse_from_str::<bool>,
        |target, value| target.admin.auth.verbose_error = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__IMPORT__ALLOW_PARTIAL",
        "cargo.import.allow_partial",
        parse_from_str::<bool>,
        |target, value| target.cargo.import.allow_partial = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__IMPORT__BATCH_SIZE",
        "cargo.import.batch_size",
        parse_from_str::<u32>,
        |target, value| target.cargo.import.batch_size = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CARGO__MERGE__PROXY_INDEX_MAX_BYTES",
        "cargo.merge.proxy_index_max_bytes",
        parse_from_str::<u64>,
        |target, value| target.cargo.merge.proxy_index_max_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CONCURRENCY__MAX",
        "proxy.concurrency.max",
        parse_from_str::<u32>,
        |target, value| target.proxy.concurrency.max = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CONCURRENCY__CARGO",
        "proxy.concurrency.cargo",
        parse_some_from_str::<u32>,
        |target, value| target.proxy.concurrency.cargo = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CONCURRENCY__RUSTUP",
        "proxy.concurrency.rustup",
        parse_some_from_str::<u32>,
        |target, value| target.proxy.concurrency.rustup = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CARGO__UPSTREAM_INDEX",
        "proxy.cargo.upstream_index",
        parse_some_raw,
        |target, value| target.proxy.cargo.upstream_index = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CARGO__UPSTREAM_CRATES",
        "proxy.cargo.upstream_crates",
        parse_some_raw,
        |target, value| target.proxy.cargo.upstream_crates = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__RUSTUP__DIST_SERVER",
        "proxy.rustup.dist_server",
        parse_some_raw,
        |target, value| target.proxy.rustup.dist_server = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__RUSTUP__UPDATE_ROOT",
        "proxy.rustup.update_root",
        parse_some_raw,
        |target, value| target.proxy.rustup.update_root = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__CARGO_INDEX_TTL_MS",
        "proxy.cache.cargo_index_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.cargo_index_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__CARGO_INDEX_STALE_TTL_MS",
        "proxy.cache.cargo_index_stale_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.cargo_index_stale_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_TTL_MS",
        "proxy.cache.rustup_manifest_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.rustup_manifest_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_STALE_TTL_MS",
        "proxy.cache.rustup_manifest_stale_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.rustup_manifest_stale_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_TTL_MS",
        "proxy.cache.rustup_update_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.rustup_update_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_STALE_TTL_MS",
        "proxy.cache.rustup_update_stale_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.rustup_update_stale_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__GENERIC_TTL_MS",
        "proxy.cache.generic_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.generic_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__GENERIC_STALE_TTL_MS",
        "proxy.cache.generic_stale_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.generic_stale_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__CLEANUP_DELAY_MS",
        "proxy.cache.cleanup_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.cleanup_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__ORPHAN_RETENTION_MS",
        "proxy.cache.orphan_retention_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.orphan_retention_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__TMP_RETENTION_MS",
        "proxy.cache.tmp_retention_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.tmp_retention_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__MAX_TOTAL_BYTES",
        "proxy.cache.max_total_bytes",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.max_total_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__EVICTION_TARGET_PERCENT",
        "proxy.cache.eviction_target_percent",
        parse_from_str::<u8>,
        |target, value| target.proxy.cache.eviction_target_percent = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__MAX_TEXT_BYTES",
        "proxy.cache.max_text_bytes",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.max_text_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__LAST_ACCESS_UPDATE_INTERVAL_MS",
        "proxy.cache.last_access_update_interval_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.cache.last_access_update_interval_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__STALE_WHILE_REVALIDATE",
        "proxy.cache.stale_while_revalidate",
        parse_from_str::<bool>,
        |target, value| target.proxy.cache.stale_while_revalidate = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__SWR_MAX_CONCURRENCY",
        "proxy.cache.swr_max_concurrency",
        parse_from_str::<u32>,
        |target, value| target.proxy.cache.swr_max_concurrency = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__CACHE__SWR_QUEUE_CAPACITY",
        "proxy.cache.swr_queue_capacity",
        parse_from_str::<u32>,
        |target, value| target.proxy.cache.swr_queue_capacity = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__ENABLED",
        "proxy.health.enabled",
        parse_from_str::<bool>,
        |target, value| target.proxy.health.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__FAILURE_THRESHOLD",
        "proxy.health.failure_threshold",
        parse_from_str::<u32>,
        |target, value| target.proxy.health.failure_threshold = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__COOLDOWN_MS",
        "proxy.health.cooldown_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.cooldown_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__PROBE_INTERVAL_MS",
        "proxy.health.probe_interval_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.probe_interval_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__EWMA_ALPHA",
        "proxy.health.ewma_alpha",
        parse_from_str::<f64>,
        |target, value| target.proxy.health.ewma_alpha = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__NOT_FOUND_TTL_MS",
        "proxy.health.not_found_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.not_found_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_MIN_BYTES_PER_SECOND",
        "proxy.health.slow_source_min_bytes_per_second",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.slow_source_min_bytes_per_second = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_WINDOW_MS",
        "proxy.health.slow_source_window_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.slow_source_window_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_INITIAL_WINDOW_MS",
        "proxy.health.slow_source_initial_window_ms",
        parse_from_str::<u64>,
        |target, value| target.proxy.health.slow_source_initial_window_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CHUNK_UPLOAD__SESSION_TTL_MS",
        "chunk_upload.session_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.chunk_upload.session_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CHUNK_UPLOAD__CLEANUP_DELAY_MS",
        "chunk_upload.cleanup_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.chunk_upload.cleanup_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE",
        "chunk_upload.default_chunk_size",
        parse_from_str::<u64>,
        |target, value| target.chunk_upload.default_chunk_size = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS",
        "chunk_upload.request_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.chunk_upload.request_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_RETENTION__TTL_MS",
        "export_retention.ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.export_retention.ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_RETENTION__CLEANUP_DELAY_MS",
        "export_retention.cleanup_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.export_retention.cleanup_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_RETENTION__MAX_TOTAL_BYTES",
        "export_retention.max_total_bytes",
        parse_from_str::<i64>,
        |target, value| target.export_retention.max_total_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES",
        "export_capacity.min_free_bytes",
        parse_from_str::<i64>,
        |target, value| target.export_capacity.min_free_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_CAPACITY__SAFETY_FACTOR",
        "export_capacity.safety_factor",
        parse_from_str::<f64>,
        |target, value| target.export_capacity.safety_factor = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_EXPORT_CAPACITY__MAX_CONCURRENT_JOBS",
        "export_capacity.max_concurrent_jobs",
        parse_from_str::<u32>,
        |target, value| target.export_capacity.max_concurrent_jobs = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_IMPORT_STAGING__TTL_MS",
        "import_staging.ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.import_staging.ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_IMPORT_STAGING__CLEANUP_DELAY_MS",
        "import_staging.cleanup_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.import_staging.cleanup_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_IMPORT_CAPACITY__ENABLED",
        "import_capacity.enabled",
        parse_from_str::<bool>,
        |target, value| target.import_capacity.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES",
        "import_capacity.min_free_bytes",
        parse_from_str::<i64>,
        |target, value| target.import_capacity.min_free_bytes = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_IMPORT_CAPACITY__SAFETY_FACTOR",
        "import_capacity.safety_factor",
        parse_from_str::<f64>,
        |target, value| target.import_capacity.safety_factor = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__ENABLED",
        "job_queue.enabled",
        parse_from_str::<bool>,
        |target, value| target.job_queue.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__WORKER_COUNT",
        "job_queue.worker_count",
        parse_from_str::<usize>,
        |target, value| target.job_queue.worker_count = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__QUEUE_CAPACITY",
        "job_queue.queue_capacity",
        parse_from_str::<usize>,
        |target, value| target.job_queue.queue_capacity = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__RETRY_COUNT",
        "job_queue.retry_count",
        parse_from_str::<u32>,
        |target, value| target.job_queue.retry_count = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__RETRY_BACKOFF_MS",
        "job_queue.retry_backoff_ms",
        parse_from_str::<u64>,
        |target, value| target.job_queue.retry_backoff_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__LEASE_TTL_MS",
        "job_queue.lease_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.job_queue.lease_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__RECOVER_PENDING_ON_STARTUP",
        "job_queue.recover_pending_on_startup",
        parse_from_str::<bool>,
        |target, value| target.job_queue.recover_pending_on_startup = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_JOB_QUEUE__RECOVER_LOOKBACK_MS",
        "job_queue.recover_lookback_ms",
        parse_from_str::<u64>,
        |target, value| target.job_queue.recover_lookback_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__ENABLED",
        "local_scan.enabled",
        parse_from_str::<bool>,
        |target, value| target.local_scan.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__SYNC_REQUEST_TIMEOUT_MS",
        "local_scan.sync_request_timeout_ms",
        parse_from_str::<u64>,
        |target, value| target.local_scan.sync_request_timeout_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__IMPORT_INBOX_ROOT",
        "local_scan.import_inbox_root",
        parse_raw,
        |target, value| target.local_scan.import_inbox_root = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__FIXED_DELAY_MS",
        "local_scan.fixed_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.local_scan.fixed_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__STABLE_QUIET_PERIOD_MS",
        "local_scan.stable_quiet_period_ms",
        parse_from_str::<u64>,
        |target, value| target.local_scan.stable_quiet_period_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__MAX_FILES_PER_RUN",
        "local_scan.max_files_per_run",
        parse_from_str::<i64>,
        |target, value| target.local_scan.max_files_per_run = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__LEASE_TTL_MS",
        "local_scan.lease_ttl_ms",
        parse_from_str::<u64>,
        |target, value| target.local_scan.lease_ttl_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_LOCAL_SCAN__BATCH_UPDATE_SIZE",
        "local_scan.batch_update_size",
        parse_from_str::<u32>,
        |target, value| target.local_scan.batch_update_size = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_DOWNLOAD__MAX_CONCURRENT_DOWNLOADS",
        "rustup_download.max_concurrent_downloads",
        parse_from_str::<i32>,
        |target, value| target.rustup_download.max_concurrent_downloads = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_SYNC__COUNTER_REFRESH_DELAY_MS",
        "rustup_sync.counter_refresh_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.rustup_sync.counter_refresh_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_RELEASE_SYNC__ENABLED",
        "rustup_release_sync.enabled",
        parse_from_str::<bool>,
        |target, value| target.rustup_release_sync.enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_RELEASE_SYNC__OFFICIAL_RELEASES_URL",
        "rustup_release_sync.official_releases_url",
        parse_raw,
        |target, value| target.rustup_release_sync.official_releases_url = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_RELEASE_SYNC__FIXED_DELAY_MS",
        "rustup_release_sync.fixed_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.rustup_release_sync.fixed_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_RELEASE_SYNC__INITIAL_DELAY_MS",
        "rustup_release_sync.initial_delay_ms",
        parse_from_str::<u64>,
        |target, value| target.rustup_release_sync.initial_delay_ms = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_RUSTUP_RELEASE_SYNC__BUNDLED_FALLBACK_ENABLED",
        "rustup_release_sync.bundled_fallback_enabled",
        parse_from_str::<bool>,
        |target, value| target.rustup_release_sync.bundled_fallback_enabled = value,
    )?;
    apply_env_value(
        config,
        "CRATESTACK_PROXY__RUSTUP__CLIENT_DIST_SERVER",
        "proxy.rustup.client_dist_server",
        parse_trimmed_optional,
        |target, value| target.proxy.rustup.client_dist_server = value,
    )?;
    Ok(())
}

/// 归一化配置：内网硬边界与零值回退。
pub(super) fn normalize(config: &mut Config) {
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
    // 内网模式的硬边界是「不做出网动作」，但 offline_lock 表达的是「连探测都不做」，
    // 二者语义不同：内网仍需探测以确认没有意外出网能力。这里只关四个能力开关，
    // 由 resolve_environment 直接判定为 Intranet（code 1），环境页也才显示「内网」而非「离线锁定」。
    if config.deployment.mode.is_intranet() {
        config.deployment.direct_upload_enabled = false;
        config.deployment.online_rustup_enabled = false;
        config.deployment.cargo_proxy_fetch_enabled = false;
        config.deployment.network_probe_enabled = false;
    }
}

/// 校验管理端认证配置：凭据齐全、角色合法、用户名不重复。
///
/// 启用认证时必须至少有一条可用凭据（预设超级用户或账号列表），
/// 否则服务会进入「要求登录但没人能登录」的死锁状态。
pub(super) fn validate_admin_auth(config: &Config) -> Result<(), ConfigError> {
    let auth = &config.admin.auth;
    let has_username = !auth.username.trim().is_empty();
    let has_password = !auth.password.is_empty();
    if has_username != has_password {
        return Err(ConfigError::Invalid(
            "admin.auth.username 与 admin.auth.password 必须同时配置".to_owned(),
        ));
    }
    if auth.enabled && auth.session_secret.len() < 32 {
        return Err(ConfigError::Invalid(
            "admin.auth.enabled 为 true 时 admin.auth.session_secret 必须至少 32 字节".to_owned(),
        ));
    }
    if auth.enabled && !auth.has_superuser() && auth.users.is_empty() {
        return Err(ConfigError::Invalid(
            "admin.auth.enabled 为 true 时至少需要一条凭据：admin.auth.username/admin.auth.password 或 admin.auth.users"
                .to_owned(),
        ));
    }
    let mut names: Vec<&str> = Vec::new();
    if auth.has_superuser() {
        names.push(auth.username.trim());
    }
    for user in &auth.users {
        let username = user.username.trim();
        if username.is_empty() {
            return Err(ConfigError::Invalid(
                "admin.auth.users 中的 username 不能为空".to_owned(),
            ));
        }
        if user.password.is_empty() {
            return Err(ConfigError::Invalid(format!(
                "admin.auth.users 中 {username} 的 password 不能为空"
            )));
        }
        if AdminRole::parse(&user.role).is_none() {
            return Err(ConfigError::Invalid(format!(
                "admin.auth.users 中 {username} 的 role 只能是 super_admin / operator / viewer，当前为 `{}`",
                user.role
            )));
        }
        if names.contains(&username) {
            return Err(ConfigError::Invalid(format!(
                "admin.auth 中的用户名 {username} 重复"
            )));
        }
        names.push(username);
    }
    Ok(())
}

/// 校验 server.port 不能为 0。
fn validate_server_port(config: &Config) -> Result<(), ConfigError> {
    if config.server.port == 0 {
        return Err(ConfigError::Invalid("server.port 不能为 0".to_owned()));
    }
    Ok(())
}

/// 校验 server.cors.allowed_origins 的每一项都是显式 http(s) 来源。
fn validate_cors_origins(config: &Config) -> Result<(), ConfigError> {
    for origin in &config.server.cors.allowed_origins {
        let origin = origin.trim();
        if origin == "*" {
            return Err(ConfigError::Invalid(
                "server.cors.allowed_origins 不支持通配符 `*`，必须显式列出来源".to_owned(),
            ));
        }
        let valid = url::Url::parse(origin).is_ok_and(|parsed| {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.query().is_none()
                && parsed.fragment().is_none()
                && parsed.path() == "/"
                && !origin.ends_with('/')
        });
        if !valid {
            return Err(ConfigError::Invalid(format!(
                "server.cors.allowed_origins 中的来源 `{origin}` 必须是不带路径的 http:// 或 https:// 完整来源"
            )));
        }
    }
    Ok(())
}

/// 校验 proxy.rustup.client_dist_server 非空时必须是完整 http(s) 地址。
fn validate_client_dist_server(config: &Config) -> Result<(), ConfigError> {
    if let Some(value) = config.proxy.rustup.client_dist_server.as_deref() {
        let value = value.trim();
        if !value.is_empty()
            && !url::Url::parse(value).is_ok_and(|parsed| {
                matches!(parsed.scheme(), "http" | "https")
                    && parsed.host_str().is_some()
                    && parsed.query().is_none()
                    && parsed.fragment().is_none()
            })
        {
            return Err(ConfigError::Invalid(format!(
                "proxy.rustup.client_dist_server 中的 {} 必须是 http:// 或 https:// 开头的完整地址",
                value
            )));
        }
    }
    Ok(())
}

/// 校验 logging.cleanup_interval_ms 必须大于 0。
fn validate_logging_cleanup_interval(config: &Config) -> Result<(), ConfigError> {
    if config.logging.cleanup_interval_ms == 0 {
        return Err(ConfigError::Invalid(
            "logging.cleanup_interval_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 database.max_connections 必须大于 0。
fn validate_database_max_connections(config: &Config) -> Result<(), ConfigError> {
    if config.database.max_connections == 0 {
        return Err(ConfigError::Invalid(
            "database.max_connections 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 database.min_connections 不大于 database.max_connections。
fn validate_database_connection_bounds(config: &Config) -> Result<(), ConfigError> {
    if config.database.min_connections > config.database.max_connections {
        return Err(ConfigError::Invalid(
            "database.min_connections 不能大于 database.max_connections".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 database.url 与外置账号可以合并为合法连接串。
fn validate_database_url(config: &Config) -> Result<(), ConfigError> {
    config
        .database
        .resolved_url()
        .map_err(|error| ConfigError::Invalid(error.to_string()))?;
    Ok(())
}

/// 校验文件系统路径配置在启动期具备可用的基本形态。
///
/// 这里只做平台无关的最小校验（非空、无 NUL、UTF-8），完整路径安全校验
/// 由 `LocalStorage` 与各业务模块在解析相对路径时完成。
fn validate_filesystem_paths(config: &Config) -> Result<(), ConfigError> {
    validate_non_empty_path("storage.root", &config.storage.root)?;
    validate_non_empty_path("logging.directory", &config.logging.directory)?;
    let inbox = &config.local_scan.import_inbox_root;
    if !inbox.is_empty() && inbox.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "local_scan.import_inbox_root 不能仅包含空白".to_owned(),
        ));
    }
    if inbox.contains('\0') {
        return Err(ConfigError::Invalid(
            "local_scan.import_inbox_root 不能包含 NUL 字符".to_owned(),
        ));
    }
    Ok(())
}

fn validate_non_empty_path(name: &str, value: &std::path::Path) -> Result<(), ConfigError> {
    let text = value
        .as_os_str()
        .to_str()
        .ok_or_else(|| ConfigError::Invalid(format!("{name} 必须是有效 UTF-8 路径")))?;
    if text.trim().is_empty() {
        return Err(ConfigError::Invalid(format!("{name} 不能为空")));
    }
    if text.contains('\0') {
        return Err(ConfigError::Invalid(format!("{name} 不能包含 NUL 字符")));
    }
    Ok(())
}

/// 校验 proxy.cache.eviction_target_percent 取值在 1 到 100 之间。
fn validate_proxy_cache_eviction_target(config: &Config) -> Result<(), ConfigError> {
    if !(1..=100).contains(&config.proxy.cache.eviction_target_percent) {
        return Err(ConfigError::Invalid(
            "proxy.cache.eviction_target_percent 必须在 1 到 100 之间".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 proxy.cache.swr_max_concurrency 必须大于 0。
fn validate_proxy_cache_swr_max_concurrency(config: &Config) -> Result<(), ConfigError> {
    if config.proxy.cache.swr_max_concurrency == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.swr_max_concurrency 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 cargo.import.batch_size 必须大于 0。
fn validate_cargo_import_batch_size(config: &Config) -> Result<(), ConfigError> {
    if config.cargo.import.batch_size == 0 {
        return Err(ConfigError::Invalid(
            "cargo.import.batch_size 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验启用发布年龄过滤时最小发布年龄必须大于 0。
fn validate_cargo_release_age(config: &Config) -> Result<(), ConfigError> {
    if config.cargo.governance.release_age_enabled
        && config.cargo.governance.release_age_min_minutes == 0
    {
        return Err(ConfigError::Invalid(
            "cargo.governance.release_age_enabled 为 true 时 cargo.governance.release_age_min_minutes 必须大于 0"
                .to_owned(),
        ));
    }
    Ok(())
}

/// 校验启用许可证过滤时允许清单不能为空。
fn validate_cargo_license_filter(config: &Config) -> Result<(), ConfigError> {
    if config.cargo.governance.license_filter_enabled
        && config.cargo.governance.license_allowed.is_empty()
    {
        return Err(ConfigError::Invalid(
            "cargo.governance.license_filter_enabled 为 true 时 cargo.governance.license_allowed 不能为空"
                .to_owned(),
        ));
    }
    Ok(())
}

/// 校验 chunk_upload.session_ttl_ms 必须大于 0。
fn validate_chunk_upload_session_ttl(config: &Config) -> Result<(), ConfigError> {
    if config.chunk_upload.session_ttl_ms == 0 {
        return Err(ConfigError::Invalid(
            "chunk_upload.session_ttl_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 chunk_upload.cleanup_delay_ms 必须大于 0。
fn validate_chunk_upload_cleanup_delay(config: &Config) -> Result<(), ConfigError> {
    if config.chunk_upload.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "chunk_upload.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 chunk_upload.default_chunk_size 在 1 MiB 到 512 MiB 之间。
fn validate_chunk_upload_default_chunk_size(config: &Config) -> Result<(), ConfigError> {
    if !(1_048_576..=536_870_912).contains(&config.chunk_upload.default_chunk_size) {
        return Err(ConfigError::Invalid(
            "chunk_upload.default_chunk_size 必须在 1 MiB 到 512 MiB 之间".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 local_scan.fixed_delay_ms 必须大于 0。
fn validate_local_scan_fixed_delay(config: &Config) -> Result<(), ConfigError> {
    if config.local_scan.fixed_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "local_scan.fixed_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 local_scan.lease_ttl_ms 必须大于 0。
fn validate_local_scan_lease_ttl(config: &Config) -> Result<(), ConfigError> {
    if config.local_scan.lease_ttl_ms == 0 {
        return Err(ConfigError::Invalid(
            "local_scan.lease_ttl_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 search.cache_max_entries 必须大于 0。
fn validate_search_cache_max_entries(config: &Config) -> Result<(), ConfigError> {
    if config.search.cache_max_entries == 0 {
        return Err(ConfigError::Invalid(
            "search.cache_max_entries 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 metrics.sample_interval_ms 不低于采样下限。
fn validate_metrics_sample_interval(config: &Config) -> Result<(), ConfigError> {
    if config.metrics.sample_interval_ms < METRICS_MIN_SAMPLE_INTERVAL_MS {
        return Err(ConfigError::Invalid(format!(
            "metrics.sample_interval_ms 必须大于等于 {METRICS_MIN_SAMPLE_INTERVAL_MS}"
        )));
    }
    Ok(())
}

/// 校验 local_scan.sha256_parallelism 只能为 -1 或 1..=32。
fn validate_local_scan_sha256_parallelism(config: &Config) -> Result<(), ConfigError> {
    let parallelism = config.local_scan.sha256_parallelism;
    if parallelism != -1 && !(1..=32).contains(&parallelism) {
        return Err(ConfigError::Invalid(
            "local_scan.sha256_parallelism 只能为 -1 或 1..=32".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 rustup_sync.counter_refresh_delay_ms 必须大于 0。
fn validate_rustup_sync_counter_refresh_delay(config: &Config) -> Result<(), ConfigError> {
    if config.rustup_sync.counter_refresh_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "rustup_sync.counter_refresh_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 rustup_release_sync.fixed_delay_ms 必须大于 0。
fn validate_rustup_release_sync_fixed_delay(config: &Config) -> Result<(), ConfigError> {
    if config.rustup_release_sync.fixed_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "rustup_release_sync.fixed_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 proxy.cache.swr_queue_capacity 必须大于 0。
fn validate_proxy_cache_swr_queue_capacity(config: &Config) -> Result<(), ConfigError> {
    if config.proxy.cache.swr_queue_capacity == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.swr_queue_capacity 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 proxy.cache.cleanup_delay_ms 必须大于 0。
fn validate_proxy_cache_cleanup_delay(config: &Config) -> Result<(), ConfigError> {
    if config.proxy.cache.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "proxy.cache.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 export_retention.cleanup_delay_ms 必须大于 0。
fn validate_export_retention_cleanup_delay(config: &Config) -> Result<(), ConfigError> {
    if config.export_retention.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "export_retention.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 export_retention.max_total_bytes 不能为负数。
fn validate_export_retention_max_total_bytes(config: &Config) -> Result<(), ConfigError> {
    if config.export_retention.max_total_bytes < 0 {
        return Err(ConfigError::Invalid(
            "export_retention.max_total_bytes 不能为负数".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 export_capacity.min_free_bytes 不能为负数。
fn validate_export_capacity_min_free_bytes(config: &Config) -> Result<(), ConfigError> {
    if config.export_capacity.min_free_bytes < 0 {
        return Err(ConfigError::Invalid(
            "export_capacity.min_free_bytes 不能为负数".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 export_capacity.safety_factor 为大于 0 的有限数。
fn validate_export_capacity_safety_factor(config: &Config) -> Result<(), ConfigError> {
    if !config.export_capacity.safety_factor.is_finite()
        || config.export_capacity.safety_factor <= 0.0
    {
        return Err(ConfigError::Invalid(
            "export_capacity.safety_factor 必须为大于 0 的有限数".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 import_staging.cleanup_delay_ms 必须大于 0。
fn validate_import_staging_cleanup_delay(config: &Config) -> Result<(), ConfigError> {
    if config.import_staging.cleanup_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "import_staging.cleanup_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 import_capacity.min_free_bytes 不能为负数。
fn validate_import_capacity_min_free_bytes(config: &Config) -> Result<(), ConfigError> {
    if config.import_capacity.min_free_bytes < 0 {
        return Err(ConfigError::Invalid(
            "import_capacity.min_free_bytes 不能为负数".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 import_capacity.safety_factor 为大于 0 的有限数。
fn validate_import_capacity_safety_factor(config: &Config) -> Result<(), ConfigError> {
    if !config.import_capacity.safety_factor.is_finite()
        || config.import_capacity.safety_factor <= 0.0
    {
        return Err(ConfigError::Invalid(
            "import_capacity.safety_factor 必须为大于 0 的有限数".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 job_queue.worker_count 必须大于 0。
fn validate_job_queue_worker_count(config: &Config) -> Result<(), ConfigError> {
    if config.job_queue.worker_count == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.worker_count 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 job_queue.queue_capacity 必须大于 0。
fn validate_job_queue_queue_capacity(config: &Config) -> Result<(), ConfigError> {
    if config.job_queue.queue_capacity == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.queue_capacity 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 job_queue.recover_lookback_ms 必须大于 0。
fn validate_job_queue_recover_lookback(config: &Config) -> Result<(), ConfigError> {
    if config.job_queue.recover_lookback_ms == 0 {
        return Err(ConfigError::Invalid(
            "job_queue.recover_lookback_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 webhook.dispatch_delay_ms 必须大于 0。
fn validate_webhook_dispatch_delay(config: &Config) -> Result<(), ConfigError> {
    if config.webhook.dispatch_delay_ms == 0 {
        return Err(ConfigError::Invalid(
            "webhook.dispatch_delay_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 webhook.timeout_ms 必须大于 0。
fn validate_webhook_timeout(config: &Config) -> Result<(), ConfigError> {
    if config.webhook.timeout_ms == 0 {
        return Err(ConfigError::Invalid(
            "webhook.timeout_ms 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 webhook.max_attempts 必须大于 0。
fn validate_webhook_max_attempts(config: &Config) -> Result<(), ConfigError> {
    if config.webhook.max_attempts == 0 {
        return Err(ConfigError::Invalid(
            "webhook.max_attempts 必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 proxy.presets.external_path 不能为空。
fn validate_proxy_presets_external_path(config: &Config) -> Result<(), ConfigError> {
    if config.proxy.presets.external_path.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "proxy.presets.external_path 不能为空，如需禁用外部预设请删除该配置段".to_owned(),
        ));
    }
    Ok(())
}

/// 校验 proxy.health 配置取值。
fn validate_proxy_health(config: &Config) -> Result<(), ConfigError> {
    let health = &config.proxy.health;
    if health.failure_threshold == 0 {
        return Err(ConfigError::Invalid(
            "proxy.health.failure_threshold 必须大于 0".to_owned(),
        ));
    }
    if health.cooldown_ms == 0 {
        return Err(ConfigError::Invalid(
            "proxy.health.cooldown_ms 必须大于 0".to_owned(),
        ));
    }
    if health.probe_interval_ms == 0 {
        return Err(ConfigError::Invalid(
            "proxy.health.probe_interval_ms 必须大于 0".to_owned(),
        ));
    }
    if !(health.ewma_alpha > 0.0 && health.ewma_alpha <= 1.0) {
        return Err(ConfigError::Invalid(
            "proxy.health.ewma_alpha 必须在 (0.0, 1.0] 范围内".to_owned(),
        ));
    }
    if health.slow_source_min_bytes_per_second > 0 && health.slow_source_window_ms == 0 {
        return Err(ConfigError::Invalid(
            "proxy.health.slow_source_min_bytes_per_second 大于 0 时 slow_source_window_ms 必须大于 0"
                .to_owned(),
        ));
    }
    Ok(())
}

/// 校验入口：按既定顺序调用各具名校验函数，任一失败立即返回。
pub(super) fn validate(config: &Config) -> Result<(), ConfigError> {
    validate_server_port(config)?;
    validate_cors_origins(config)?;
    validate_client_dist_server(config)?;
    validate_logging_cleanup_interval(config)?;
    validate_database_max_connections(config)?;
    validate_database_connection_bounds(config)?;
    validate_database_url(config)?;
    validate_filesystem_paths(config)?;
    validate_admin_auth(config)?;
    validate_proxy_cache_eviction_target(config)?;
    validate_proxy_cache_swr_max_concurrency(config)?;
    validate_cargo_import_batch_size(config)?;
    validate_cargo_release_age(config)?;
    validate_cargo_license_filter(config)?;
    validate_chunk_upload_session_ttl(config)?;
    validate_chunk_upload_cleanup_delay(config)?;
    validate_chunk_upload_default_chunk_size(config)?;
    validate_local_scan_fixed_delay(config)?;
    validate_local_scan_lease_ttl(config)?;
    validate_search_cache_max_entries(config)?;
    validate_metrics_sample_interval(config)?;
    validate_local_scan_sha256_parallelism(config)?;
    validate_rustup_sync_counter_refresh_delay(config)?;
    validate_rustup_release_sync_fixed_delay(config)?;
    validate_proxy_cache_swr_queue_capacity(config)?;
    validate_proxy_cache_cleanup_delay(config)?;
    validate_export_retention_cleanup_delay(config)?;
    validate_export_retention_max_total_bytes(config)?;
    validate_export_capacity_min_free_bytes(config)?;
    validate_export_capacity_safety_factor(config)?;
    validate_import_staging_cleanup_delay(config)?;
    validate_import_capacity_min_free_bytes(config)?;
    validate_import_capacity_safety_factor(config)?;
    validate_job_queue_worker_count(config)?;
    validate_job_queue_queue_capacity(config)?;
    validate_job_queue_recover_lookback(config)?;
    validate_webhook_dispatch_delay(config)?;
    validate_webhook_timeout(config)?;
    validate_webhook_max_attempts(config)?;
    validate_proxy_presets_external_path(config)?;
    validate_proxy_health(config)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 进程环境变量是全局状态：任何读取环境变量的用例都必须先持锁，
    /// 因为 apply_env 会读取描述表中的全部 132 个键，load / load_default 内部也会调它。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 用例结束时清理写入的环境变量，避免影响同进程内的其他用例；锁由调用方持有。
    struct EnvScope {
        keys: Vec<&'static str>,
    }

    impl EnvScope {
        fn new(keys: Vec<&'static str>) -> Self {
            for key in &keys {
                // SAFETY: 调用方持有 ENV_LOCK，本模块无其他用例并发读写环境变量。
                unsafe { std::env::remove_var(key) };
            }
            Self { keys }
        }

        fn set(&self, key: &'static str, value: &str) {
            assert!(
                self.keys.contains(&key),
                "未登记的环境变量 {key} 不会被清理"
            );
            // SAFETY: 同 new()，调用方持有 ENV_LOCK。
            unsafe { std::env::set_var(key, value) };
        }
    }

    impl Drop for EnvScope {
        fn drop(&mut self) {
            for key in &self.keys {
                // SAFETY: 仍持有 ENV_LOCK，且随后不再被本用例使用。
                unsafe { std::env::remove_var(key) };
            }
        }
    }

    #[test]
    fn env_overrides_cover_non_whitelisted_sections() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec![
            "CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE",
            "CRATESTACK_CHUNK_UPLOAD__SESSION_TTL_MS",
            "CRATESTACK_LOCAL_SCAN__SYNC_REQUEST_TIMEOUT_MS",
            "CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES",
            "CRATESTACK_JOB_QUEUE__WORKER_COUNT",
            "CRATESTACK_PROXY__CACHE__MAX_TOTAL_BYTES",
        ]);
        let mut config = Config::default();
        assert_eq!(config.chunk_upload.default_chunk_size, 67_108_864);

        scope.set("CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE", "1048576");
        scope.set("CRATESTACK_CHUNK_UPLOAD__SESSION_TTL_MS", "60000");
        scope.set("CRATESTACK_LOCAL_SCAN__SYNC_REQUEST_TIMEOUT_MS", "90000");
        scope.set("CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES", "0");
        scope.set("CRATESTACK_JOB_QUEUE__WORKER_COUNT", "3");
        scope.set("CRATESTACK_PROXY__CACHE__MAX_TOTAL_BYTES", "1048576");
        apply_env(&mut config).expect("环境变量覆盖应成功");

        assert_eq!(config.chunk_upload.default_chunk_size, 1_048_576);
        assert_eq!(config.chunk_upload.session_ttl_ms, 60_000);
        assert_eq!(config.local_scan.sync_request_timeout_ms, 90_000);
        assert_eq!(config.export_capacity.min_free_bytes, 0);
        assert_eq!(config.job_queue.worker_count, 3);
        assert_eq!(config.proxy.cache.max_total_bytes, 1_048_576);
    }

    #[test]
    fn blank_env_values_are_ignored() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec!["CRATESTACK_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS"]);
        let mut config = Config::default();
        let default_timeout = config.chunk_upload.request_timeout_ms;

        scope.set("CRATESTACK_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS", "   ");
        apply_env(&mut config).expect("空白环境变量应被忽略");

        assert_eq!(config.chunk_upload.request_timeout_ms, default_timeout);
    }

    #[test]
    fn invalid_env_value_reports_key() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec!["CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE"]);
        let mut config = Config::default();

        scope.set("CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE", "64MiB");
        let error = apply_env(&mut config).expect_err("非数字分片大小应失败");
        let message = error.to_string();
        assert!(
            message.contains("CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE"),
            "错误信息必须包含完整环境变量名：{message}"
        );
        assert!(
            message.contains("64MiB"),
            "错误信息必须包含实际取值：{message}"
        );
    }

    #[test]
    fn unknown_env_keys_are_ignored() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec!["CRATESTACK_DOES__NOT__EXIST"]);
        scope.set("CRATESTACK_DOES__NOT__EXIST", "1");
        let mut config = Config::default();
        apply_env(&mut config).expect("未登记的环境变量不应影响加载");
        assert_eq!(config.server.port, 8080);
    }

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let _guard = env_lock();
        let config = load(Some(Path::new("/nonexistent/cratestack.toml"))).expect("默认配置应可用");
        assert_eq!(config.server.port, 8080);
    }

    #[test]
    fn intranet_mode_forces_offline_capabilities() {
        let mut config = Config::default();
        config.deployment.mode = DeploymentMode::Intranet;
        normalize(&mut config);
        // 内网只关能力开关，不再把 offline_lock 打开：后者会让环境判定退化成 LockedOffline(4)，
        // 与环境页的「内网」语义不符。
        assert!(!config.deployment.offline_lock);
        assert!(!config.deployment.direct_upload_enabled);
        assert!(!config.deployment.online_rustup_enabled);
        assert!(!config.deployment.cargo_proxy_fetch_enabled);
        assert!(!config.deployment.network_probe_enabled);
    }

    #[test]
    fn proxy_cache_cleanup_delay_must_be_positive() {
        let _guard = env_lock();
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
        for invalid in [
            "https://repo.example.com/path",
            "https://repo.example.com/",
            "https://user@repo.example.com",
            "https://repo.example.com?x=1",
            "ftp://repo.example.com",
        ] {
            config.server.cors.allowed_origins = vec![invalid.to_owned()];
            assert!(validate(&config).is_err(), "{invalid} 应校验失败");
        }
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

    #[test]
    fn enabled_auth_requires_independent_session_secret() {
        let mut config = Config::default();
        config.admin.auth.enabled = true;
        config.admin.auth.username = "root".to_owned();
        config.admin.auth.password = "root-pass".to_owned();
        let missing = validate(&config).expect_err("缺少会话密钥应校验失败");
        assert!(missing.to_string().contains("session_secret"));

        config.admin.auth.session_secret = "too-short".to_owned();
        let short = validate(&config).expect_err("不足 32 字节应校验失败");
        assert!(short.to_string().contains("至少 32 字节"));

        config.admin.auth.session_secret = "0123456789abcdef0123456789abcdef".to_owned();
        assert!(validate(&config).is_ok(), "32 字节独立会话密钥应通过校验");
    }

    #[test]
    fn explicit_config_path_must_exist() {
        let _guard = env_lock();
        let overrides = ConfigOverrides::default()
            .with_config_path(PathBuf::from("/nonexistent/cratestack.toml"));
        let error = load_with_overrides(&overrides).expect_err("显式路径不存在应加载失败");
        assert!(matches!(error, ConfigError::Missing { .. }));
        assert!(error.to_string().contains("/nonexistent/cratestack.toml"));
    }

    fn pick(
        explicit: Option<&str>,
        from_env: Option<&str>,
        default_exists: bool,
    ) -> (String, ConfigSource) {
        let explicit = explicit.map(PathBuf::from);
        let (path, source) = choose_config_path(explicit.as_deref(), from_env, default_exists);
        (
            path.map(|path| path.display().to_string())
                .unwrap_or_else(|| "-".to_owned()),
            source,
        )
    }

    #[test]
    fn config_path_priority_is_cli_then_env_then_default() {
        assert_eq!(
            pick(
                Some("/etc/cratestack/a.toml"),
                Some("/etc/cratestack/b.toml"),
                true
            ),
            ("/etc/cratestack/a.toml".to_owned(), ConfigSource::Cli)
        );
        assert_eq!(
            pick(None, Some("/etc/cratestack/b.toml"), true),
            ("/etc/cratestack/b.toml".to_owned(), ConfigSource::Env)
        );
        assert_eq!(
            pick(None, None, true),
            (DEFAULT_CONFIG_PATH.to_owned(), ConfigSource::Default)
        );
        assert_eq!(
            pick(None, None, false),
            ("-".to_owned(), ConfigSource::Builtin)
        );
    }

    #[test]
    fn explicit_config_path_is_required_to_exist() {
        let temp = std::env::temp_dir().join("cratestack-config-exists-test.toml");
        std::fs::write(&temp, "[server]\nport = 18077\n").expect("写临时配置应成功");
        assert!(require_explicit_exists(&temp, ConfigSource::Cli).is_ok());
        assert!(require_explicit_exists(&temp, ConfigSource::Env).is_ok());
        // 默认路径允许缺失，由调用方回退内置默认值。
        assert!(require_explicit_exists(&temp, ConfigSource::Default).is_ok());
        let missing = Path::new("/nonexistent/cratestack.toml");
        assert!(matches!(
            require_explicit_exists(missing, ConfigSource::Cli),
            Err(ConfigError::Missing { .. })
        ));
        assert!(matches!(
            require_explicit_exists(missing, ConfigSource::Env),
            Err(ConfigError::Missing { .. })
        ));
        assert!(require_explicit_exists(missing, ConfigSource::Default).is_ok());
        let _ = std::fs::remove_file(&temp);
    }

    #[test]
    fn partial_config_file_keeps_defaults_for_absent_fields() {
        let temp = std::env::temp_dir().join("cratestack-config-partial-test.toml");
        std::fs::write(
            &temp,
            "[server]\nport = 18111\n\n[database]\nmax_connections = 33\n",
        )
        .expect("写临时配置应成功");
        let _guard = env_lock();
        let overrides = ConfigOverrides::default().with_config_path(temp.clone());
        let config = load_with_overrides(&overrides).expect("部分配置应可加载");
        let _ = std::fs::remove_file(&temp);
        // 文件里给出的字段生效。
        assert_eq!(config.server.port, 18111);
        assert_eq!(config.database.max_connections, 33);
        // 未出现的字段仍取内置默认值。
        let defaults = Config::default();
        assert_eq!(config.server.host, defaults.server.host);
        assert_eq!(
            config.server.request_body_limit_bytes,
            defaults.server.request_body_limit_bytes
        );
        assert_eq!(config.database.url, defaults.database.url);
        assert_eq!(config.storage.root, defaults.storage.root);
        assert_eq!(config.logging.format, defaults.logging.format);
        assert_eq!(config.deployment.mode, defaults.deployment.mode);
    }

    #[test]
    fn overrides_win_over_loaded_config() {
        let overrides = ConfigOverrides::default()
            .with_host("127.0.0.1".to_owned())
            .with_port(18099)
            .with_mode(DeploymentMode::Intranet);
        let mut config = Config::default();
        overrides.apply(&mut config);
        assert_eq!(config.server.host, "127.0.0.1");
        assert_eq!(config.server.port, 18099);
        assert_eq!(config.deployment.mode, DeploymentMode::Intranet);
    }

    #[test]
    fn empty_overrides_keep_loaded_values() {
        let mut config = Config::default();
        config.server.host = "10.0.0.1".to_owned();
        config.server.port = 9001;
        config.deployment.mode = DeploymentMode::Mixed;
        ConfigOverrides::default().apply(&mut config);
        assert_eq!(config.server.host, "10.0.0.1");
        assert_eq!(config.server.port, 9001);
        assert_eq!(config.deployment.mode, DeploymentMode::Mixed);
    }

    #[test]
    fn filesystem_paths_are_validated() {
        let mut config = Config::default();
        config.storage.root = PathBuf::from("   ");
        let error = validate(&config).expect_err("空白存储根应校验失败");
        assert!(error.to_string().contains("storage.root"));
        config.storage.root = PathBuf::from("data\0bad");
        assert!(validate(&config).is_err());
        config.storage.root = PathBuf::from("data");
        config.logging.directory = PathBuf::new();
        let error = validate(&config).expect_err("空日志目录应校验失败");
        assert!(error.to_string().contains("logging.directory"));
        config.logging.directory = PathBuf::from("logs");
        config.local_scan.import_inbox_root = "  ".to_owned();
        let error = validate(&config).expect_err("空白导入收件箱应校验失败");
        assert!(error.to_string().contains("local_scan.import_inbox_root"));
        config.local_scan.import_inbox_root = String::new();
        assert!(validate(&config).is_ok());
    }
}
