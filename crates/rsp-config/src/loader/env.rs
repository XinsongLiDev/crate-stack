//! 环境变量覆盖、归一化与配置校验。

use super::*;

pub(super) fn apply_env(config: &mut Config) -> Result<(), ConfigError> {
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
    if let Some(value) = parse_env::<bool>("RSP_SERVER__EMBED_WEB")? {
        config.server.embed_web = value;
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
    if let Some(value) = parse_env::<bool>("RSP_LOGGING__CONSOLE_ENABLED")? {
        config.logging.console_enabled = value;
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
    if let Some(value) = env("RSP_DATABASE__USERNAME") {
        config.database.username = Some(value);
    }
    if let Some(value) = env("RSP_DATABASE__PASSWORD") {
        config.database.password = Some(value);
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
    if let Some(value) = parse_env::<u64>("RSP_STORAGE__USAGE_CACHE_TTL_MS")? {
        config.storage.usage_cache_ttl_ms = value;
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
    if let Some(value) = env("RSP_ADMIN__AUTH__USERNAME") {
        config.admin.auth.username = value;
    }
    if let Some(value) = env("RSP_ADMIN__AUTH__PASSWORD") {
        config.admin.auth.password = value;
    }
    if let Some(value) = env("RSP_ADMIN__AUTH__USERS") {
        config.admin.auth.users = parse_admin_users(&value)?;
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
    if let Some(value) = parse_env::<bool>("RSP_SERVER__FORWARD_HEADERS")? {
        config.server.forward_headers = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_SERVER__SHUTDOWN_TIMEOUT_MS")? {
        config.server.shutdown_timeout_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_DEPLOYMENT__DIRECT_UPLOAD_ENABLED")? {
        config.deployment.direct_upload_enabled = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_DEPLOYMENT__ONLINE_RUSTUP_ENABLED")? {
        config.deployment.online_rustup_enabled = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_DEPLOYMENT__CARGO_PROXY_FETCH_ENABLED")? {
        config.deployment.cargo_proxy_fetch_enabled = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_DEPLOYMENT__NETWORK_PROBE_ENABLED")? {
        config.deployment.network_probe_enabled = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_DEPLOYMENT__PROBE_TIMEOUT_MS")? {
        config.deployment.probe_timeout_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_DEPLOYMENT__PROBE_CACHE_TTL_MS")? {
        config.deployment.probe_cache_ttl_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_ADMIN__AUTH__ENABLED")? {
        config.admin.auth.enabled = value;
    }
    if let Some(value) = env("RSP_ADMIN__AUTH__COOKIE_NAME") {
        config.admin.auth.cookie_name = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_ADMIN__AUTH__SESSION_TTL_MS")? {
        config.admin.auth.session_ttl_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_ADMIN__AUTH__COOKIE_SECURE")? {
        config.admin.auth.cookie_secure = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_ADMIN__AUTH__VERBOSE_ERROR")? {
        config.admin.auth.verbose_error = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_CARGO__IMPORT__ALLOW_PARTIAL")? {
        config.cargo.import.allow_partial = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_CARGO__IMPORT__BATCH_SIZE")? {
        config.cargo.import.batch_size = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CARGO__MERGE__PROXY_INDEX_MAX_BYTES")? {
        config.cargo.merge.proxy_index_max_bytes = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_PROXY__CONCURRENCY__MAX")? {
        config.proxy.concurrency.max = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_PROXY__CONCURRENCY__CARGO")? {
        config.proxy.concurrency.cargo = Some(value);
    }
    if let Some(value) = parse_env::<u32>("RSP_PROXY__CONCURRENCY__RUSTUP")? {
        config.proxy.concurrency.rustup = Some(value);
    }
    if let Some(value) = env("RSP_PROXY__CARGO__UPSTREAM_INDEX") {
        config.proxy.cargo.upstream_index = Some(value);
    }
    if let Some(value) = env("RSP_PROXY__CARGO__UPSTREAM_CRATES") {
        config.proxy.cargo.upstream_crates = Some(value);
    }
    if let Some(value) = env("RSP_PROXY__RUSTUP__DIST_SERVER") {
        config.proxy.rustup.dist_server = Some(value);
    }
    if let Some(value) = env("RSP_PROXY__RUSTUP__UPDATE_ROOT") {
        config.proxy.rustup.update_root = Some(value);
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__CARGO_INDEX_TTL_MS")? {
        config.proxy.cache.cargo_index_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__CARGO_INDEX_STALE_TTL_MS")? {
        config.proxy.cache.cargo_index_stale_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__RUSTUP_MANIFEST_TTL_MS")? {
        config.proxy.cache.rustup_manifest_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__RUSTUP_MANIFEST_STALE_TTL_MS")? {
        config.proxy.cache.rustup_manifest_stale_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__RUSTUP_UPDATE_TTL_MS")? {
        config.proxy.cache.rustup_update_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__RUSTUP_UPDATE_STALE_TTL_MS")? {
        config.proxy.cache.rustup_update_stale_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__GENERIC_TTL_MS")? {
        config.proxy.cache.generic_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__GENERIC_STALE_TTL_MS")? {
        config.proxy.cache.generic_stale_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__CLEANUP_DELAY_MS")? {
        config.proxy.cache.cleanup_delay_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__ORPHAN_RETENTION_MS")? {
        config.proxy.cache.orphan_retention_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__TMP_RETENTION_MS")? {
        config.proxy.cache.tmp_retention_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__MAX_TOTAL_BYTES")? {
        config.proxy.cache.max_total_bytes = value;
    }
    if let Some(value) = parse_env::<u8>("RSP_PROXY__CACHE__EVICTION_TARGET_PERCENT")? {
        config.proxy.cache.eviction_target_percent = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__MAX_TEXT_BYTES")? {
        config.proxy.cache.max_text_bytes = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_PROXY__CACHE__LAST_ACCESS_UPDATE_INTERVAL_MS")? {
        config.proxy.cache.last_access_update_interval_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_PROXY__CACHE__STALE_WHILE_REVALIDATE")? {
        config.proxy.cache.stale_while_revalidate = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_PROXY__CACHE__SWR_MAX_CONCURRENCY")? {
        config.proxy.cache.swr_max_concurrency = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_PROXY__CACHE__SWR_QUEUE_CAPACITY")? {
        config.proxy.cache.swr_queue_capacity = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CHUNK_UPLOAD__SESSION_TTL_MS")? {
        config.chunk_upload.session_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CHUNK_UPLOAD__CLEANUP_DELAY_MS")? {
        config.chunk_upload.cleanup_delay_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE")? {
        config.chunk_upload.default_chunk_size = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS")? {
        config.chunk_upload.request_timeout_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_EXPORT_RETENTION__TTL_MS")? {
        config.export_retention.ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_EXPORT_RETENTION__CLEANUP_DELAY_MS")? {
        config.export_retention.cleanup_delay_ms = value;
    }
    if let Some(value) = parse_env::<i64>("RSP_EXPORT_RETENTION__MAX_TOTAL_BYTES")? {
        config.export_retention.max_total_bytes = value;
    }
    if let Some(value) = parse_env::<i64>("RSP_EXPORT_CAPACITY__MIN_FREE_BYTES")? {
        config.export_capacity.min_free_bytes = value;
    }
    if let Some(value) = parse_env::<f64>("RSP_EXPORT_CAPACITY__SAFETY_FACTOR")? {
        config.export_capacity.safety_factor = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_EXPORT_CAPACITY__MAX_CONCURRENT_JOBS")? {
        config.export_capacity.max_concurrent_jobs = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_IMPORT_STAGING__TTL_MS")? {
        config.import_staging.ttl_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_IMPORT_STAGING__CLEANUP_DELAY_MS")? {
        config.import_staging.cleanup_delay_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_IMPORT_CAPACITY__ENABLED")? {
        config.import_capacity.enabled = value;
    }
    if let Some(value) = parse_env::<i64>("RSP_IMPORT_CAPACITY__MIN_FREE_BYTES")? {
        config.import_capacity.min_free_bytes = value;
    }
    if let Some(value) = parse_env::<f64>("RSP_IMPORT_CAPACITY__SAFETY_FACTOR")? {
        config.import_capacity.safety_factor = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_JOB_QUEUE__ENABLED")? {
        config.job_queue.enabled = value;
    }
    if let Some(value) = parse_env::<usize>("RSP_JOB_QUEUE__WORKER_COUNT")? {
        config.job_queue.worker_count = value;
    }
    if let Some(value) = parse_env::<usize>("RSP_JOB_QUEUE__QUEUE_CAPACITY")? {
        config.job_queue.queue_capacity = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_JOB_QUEUE__RETRY_COUNT")? {
        config.job_queue.retry_count = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_JOB_QUEUE__RETRY_BACKOFF_MS")? {
        config.job_queue.retry_backoff_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_JOB_QUEUE__RECOVER_PENDING_ON_STARTUP")? {
        config.job_queue.recover_pending_on_startup = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_JOB_QUEUE__RECOVER_LOOKBACK_MS")? {
        config.job_queue.recover_lookback_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_LOCAL_SCAN__ENABLED")? {
        config.local_scan.enabled = value;
    }
    if let Some(value) = env("RSP_LOCAL_SCAN__IMPORT_INBOX_ROOT") {
        config.local_scan.import_inbox_root = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_LOCAL_SCAN__FIXED_DELAY_MS")? {
        config.local_scan.fixed_delay_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_LOCAL_SCAN__STABLE_QUIET_PERIOD_MS")? {
        config.local_scan.stable_quiet_period_ms = value;
    }
    if let Some(value) = parse_env::<i64>("RSP_LOCAL_SCAN__MAX_FILES_PER_RUN")? {
        config.local_scan.max_files_per_run = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_LOCAL_SCAN__LEASE_TTL_MS")? {
        config.local_scan.lease_ttl_ms = value;
    }
    if let Some(value) = parse_env::<u32>("RSP_LOCAL_SCAN__BATCH_UPDATE_SIZE")? {
        config.local_scan.batch_update_size = value;
    }
    if let Some(value) = parse_env::<i32>("RSP_RUSTUP_DOWNLOAD__MAX_CONCURRENT_DOWNLOADS")? {
        config.rustup_download.max_concurrent_downloads = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_RUSTUP_SYNC__COUNTER_REFRESH_DELAY_MS")? {
        config.rustup_sync.counter_refresh_delay_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_RUSTUP_RELEASE_SYNC__ENABLED")? {
        config.rustup_release_sync.enabled = value;
    }
    if let Some(value) = env("RSP_RUSTUP_RELEASE_SYNC__OFFICIAL_RELEASES_URL") {
        config.rustup_release_sync.official_releases_url = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_RUSTUP_RELEASE_SYNC__FIXED_DELAY_MS")? {
        config.rustup_release_sync.fixed_delay_ms = value;
    }
    if let Some(value) = parse_env::<u64>("RSP_RUSTUP_RELEASE_SYNC__INITIAL_DELAY_MS")? {
        config.rustup_release_sync.initial_delay_ms = value;
    }
    if let Some(value) = parse_env::<bool>("RSP_RUSTUP_RELEASE_SYNC__BUNDLED_FALLBACK_ENABLED")? {
        config.rustup_release_sync.bundled_fallback_enabled = value;
    }
    if let Some(value) = env("RSP_PROXY__RUSTUP__CLIENT_DIST_SERVER") {
        let trimmed = value.trim();
        config.proxy.rustup.client_dist_server = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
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

pub(super) fn validate(config: &Config) -> Result<(), ConfigError> {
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
    config
        .database
        .resolved_url()
        .map_err(|error| ConfigError::Invalid(error.to_string()))?;
    validate_admin_auth(config)?;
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
    if !(1_048_576..=536_870_912).contains(&config.chunk_upload.default_chunk_size) {
        return Err(ConfigError::Invalid(
            "chunk_upload.default_chunk_size 必须在 1 MiB 到 512 MiB 之间".to_owned(),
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
    if config.import_capacity.min_free_bytes < 0 {
        return Err(ConfigError::Invalid(
            "import_capacity.min_free_bytes 不能为负数".to_owned(),
        ));
    }
    if !config.import_capacity.safety_factor.is_finite()
        || config.import_capacity.safety_factor <= 0.0
    {
        return Err(ConfigError::Invalid(
            "import_capacity.safety_factor 必须为大于 0 的有限数".to_owned(),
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

    /// 进程环境变量是全局状态：任何读取环境变量的用例都必须先持锁，
    /// 因为 apply_env 会读取全部 121 个键，load / load_default 内部也会调它。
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
            "RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE",
            "RSP_CHUNK_UPLOAD__SESSION_TTL_MS",
            "RSP_EXPORT_CAPACITY__MIN_FREE_BYTES",
            "RSP_JOB_QUEUE__WORKER_COUNT",
            "RSP_PROXY__CACHE__MAX_TOTAL_BYTES",
        ]);
        let mut config = Config::default();
        assert_eq!(config.chunk_upload.default_chunk_size, 67_108_864);

        scope.set("RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE", "1048576");
        scope.set("RSP_CHUNK_UPLOAD__SESSION_TTL_MS", "60000");
        scope.set("RSP_EXPORT_CAPACITY__MIN_FREE_BYTES", "0");
        scope.set("RSP_JOB_QUEUE__WORKER_COUNT", "3");
        scope.set("RSP_PROXY__CACHE__MAX_TOTAL_BYTES", "1048576");
        apply_env(&mut config).expect("环境变量覆盖应成功");

        assert_eq!(config.chunk_upload.default_chunk_size, 1_048_576);
        assert_eq!(config.chunk_upload.session_ttl_ms, 60_000);
        assert_eq!(config.export_capacity.min_free_bytes, 0);
        assert_eq!(config.job_queue.worker_count, 3);
        assert_eq!(config.proxy.cache.max_total_bytes, 1_048_576);
    }

    #[test]
    fn blank_env_values_are_ignored() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec!["RSP_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS"]);
        let mut config = Config::default();
        let default_timeout = config.chunk_upload.request_timeout_ms;

        scope.set("RSP_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS", "   ");
        apply_env(&mut config).expect("空白环境变量应被忽略");

        assert_eq!(config.chunk_upload.request_timeout_ms, default_timeout);
    }

    #[test]
    fn invalid_env_value_reports_key() {
        let _guard = env_lock();
        let scope = EnvScope::new(vec!["RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE"]);
        let mut config = Config::default();

        scope.set("RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE", "64MiB");
        let error = apply_env(&mut config).expect_err("非数字分片大小应失败");
        assert!(
            error
                .to_string()
                .contains("RSP_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE")
        );
    }

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let _guard = env_lock();
        let config = load(Some(Path::new("/nonexistent/rsp.toml"))).expect("默认配置应可用");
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
    fn explicit_config_path_must_exist() {
        let _guard = env_lock();
        let overrides =
            ConfigOverrides::default().with_config_path(PathBuf::from("/nonexistent/rsp.toml"));
        let error = load_with_overrides(&overrides).expect_err("显式路径不存在应加载失败");
        assert!(matches!(error, ConfigError::Missing { .. }));
        assert!(error.to_string().contains("/nonexistent/rsp.toml"));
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
            pick(Some("/etc/rsp/a.toml"), Some("/etc/rsp/b.toml"), true),
            ("/etc/rsp/a.toml".to_owned(), ConfigSource::Cli)
        );
        assert_eq!(
            pick(None, Some("/etc/rsp/b.toml"), true),
            ("/etc/rsp/b.toml".to_owned(), ConfigSource::Env)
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
        let temp = std::env::temp_dir().join("rsp-config-exists-test.toml");
        std::fs::write(&temp, "[server]\nport = 18077\n").expect("写临时配置应成功");
        assert!(require_explicit_exists(&temp, ConfigSource::Cli).is_ok());
        assert!(require_explicit_exists(&temp, ConfigSource::Env).is_ok());
        // 默认路径允许缺失，由调用方回退内置默认值。
        assert!(require_explicit_exists(&temp, ConfigSource::Default).is_ok());
        let missing = Path::new("/nonexistent/rsp.toml");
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
        let temp = std::env::temp_dir().join("rsp-config-partial-test.toml");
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
}
