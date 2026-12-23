//! 配置结构定义。
//!
//! 键名、默认值与语义见 `docs/protocols/config.md`，改动必须同步该文档。
//! 所有超时与时长统一使用毫秒，避免单位歧义。

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use chrono_tz::Tz as IanaTimeZone;
use serde::{Deserialize, Serialize};
use url::Url;

/// 全部运行配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub logging: LoggingConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub deployment: DeploymentConfig,
    pub admin: AdminConfig,
    pub cargo: CargoConfig,
    pub chunk_upload: ChunkUploadConfig,
    pub local_scan: LocalScanConfig,
    pub search: SearchConfig,
    pub metrics: MetricsConfig,
    pub rustup_release_sync: RustupReleaseSyncConfig,
    pub rustup_download: RustupDownloadConfig,
    pub rustup_sync: RustupSyncConfig,
    pub export_retention: ExportRetentionConfig,
    pub export_capacity: ExportCapacityConfig,
    pub import_staging: ImportStagingConfig,
    pub import_capacity: ImportCapacityConfig,
    pub job_queue: JobQueueConfig,
    pub proxy: ProxyConfig,
    pub webhook: WebhookConfig,
}

/// HTTP 服务配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// 监听地址，默认 `0.0.0.0`。
    pub host: String,
    /// 监听端口，默认 `8080`。
    pub port: u16,
    /// 对外基础 URL，用于生成下载链接。
    pub public_base_url: Option<String>,
    /// 请求体上限，默认 8 GiB。
    pub request_body_limit_bytes: u64,
    /// 是否信任 `X-Forwarded-*` 头。
    pub forward_headers: bool,
    /// 优雅关闭最长等待时间，默认 30000 ms。
    pub shutdown_timeout_ms: u64,
    /// 单个请求最长处理时间，默认 30000 ms；0 表示不限制。
    pub request_timeout_ms: u64,
    /// 是否提供内嵌的 Web 管理端，默认 true。
    ///
    /// 前端产物在编译期打进二进制，关闭后这些路由不再注册，进程只提供接口，
    /// 适合把静态资源交给既有反向代理托管、或只需要 API 的部署形态。
    pub embed_web: bool,
    /// 跨域资源共享白名单，默认空（不启用 CORS）。
    pub cors: CorsConfig,
}

/// 跨域资源共享（CORS）配置。
///
/// 默认不启用 CORS；生产环境必须显式列出来源，禁止使用通配符 `*`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CorsConfig {
    /// 允许的来源白名单，例如 [`https://repo.example.com`]；为空时不套 CORS 层。
    pub allowed_origins: Vec<String>,
}

/// 日志输出格式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum LogFormat {
    /// 纯文本（默认），便于人工阅读。
    #[default]
    Plain,
    /// 结构化 JSON，便于采集端解析。
    Json,
}

impl LogFormat {
    /// 解析格式名，允许大小写与前后空白，未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "plain" => Some(Self::Plain),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// 是否使用结构化 JSON 输出；未知的新增格式按纯文本处理。
    pub fn is_json(self) -> bool {
        matches!(self, Self::Json)
    }
}

/// 日志时区：支持 IANA 时区名、固定 UTC 偏移、`utc` 与本地时区。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LogTimezone(String);

impl LogTimezone {
    /// 解析时区配置；空值回退本地时区，非法 IANA 名称或偏移返回中文错误。
    pub fn parse(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Ok(Self("local".to_owned()));
        }
        if trimmed.eq_ignore_ascii_case("local")
            || trimmed.eq_ignore_ascii_case("utc")
            || parse_fixed_offset(trimmed).is_some()
            || IanaTimeZone::from_str(trimmed).is_ok()
        {
            return Ok(Self(trimmed.to_owned()));
        }
        Err(format!(
            "日志时区 {value:?} 不受支持，可用 IANA 时区名（如 Asia/Shanghai）、UTC、local 或固定偏移（如 +08:00）"
        ))
    }

    /// 原始配置值。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for LogTimezone {
    fn default() -> Self {
        Self("Asia/Shanghai".to_owned())
    }
}

impl FromStr for LogTimezone {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<String> for LogTimezone {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LogTimezone> for String {
    fn from(value: LogTimezone) -> Self {
        value.0
    }
}

impl fmt::Display for LogTimezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 解析 `+HH:MM` / `-HH:MM` / `+HHMM` 形式的固定 UTC 偏移（范围 -23:59..+23:59）。
///
/// 供 `cratestack-infra` 的日志时区复用，避免同一份解析规则存在两份实现。
pub fn parse_fixed_offset(value: &str) -> Option<i32> {
    let bytes = value.as_bytes();
    if bytes.len() < 5 || !matches!(bytes[0], b'+' | b'-') {
        return None;
    }
    let sign = if bytes[0] == b'-' { -1 } else { 1 };
    let (hour_part, minute_part) = match value.get(1..)?.split_once(':') {
        Some(parts) => {
            if parts.0.len() != 2 || parts.1.len() != 2 {
                return None;
            }
            parts
        }
        None => {
            let rest = value.get(1..)?;
            if rest.len() != 4 {
                return None;
            }
            (&rest[..2], &rest[2..])
        }
    };
    if !hour_part.bytes().all(|b| b.is_ascii_digit())
        || !minute_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let hours: i32 = hour_part.parse().ok()?;
    let minutes: i32 = minute_part.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60))
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_owned(),
            port: 8080,
            public_base_url: None,
            request_body_limit_bytes: 8 * 1024 * 1024 * 1024,
            forward_headers: true,
            shutdown_timeout_ms: 30_000,
            request_timeout_ms: 30_000,
            embed_web: true,
            cors: CorsConfig::default(),
        }
    }
}

/// 自适应单位的字节数：可写 `10485760`、`10MiB`、`10MB`、`1.5GiB`，等价于字节数。
///
/// 二进制单位 `KiB/MiB/GiB/TiB` 按 1024 换算，十进制单位 `KB/MB/GB/TB` 按 1000 换算；
/// `B` 与裸数字按字节计。配置解析失败时启动即退出，禁止带病启动。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ByteSize(u64);

impl ByteSize {
    /// 直接构造字节数。
    pub const fn from_bytes(bytes: u64) -> Self {
        Self(bytes)
    }

    /// 取底层字节数。
    pub const fn as_bytes(self) -> u64 {
        self.0
    }
}

impl FromStr for ByteSize {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("字节数不能为空".to_owned());
        }
        let split = trimmed
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(trimmed.len());
        let (number, suffix) = trimmed.split_at(split);
        if number.is_empty() {
            return Err(format!("字节数 {input:?} 缺少数值部分"));
        }
        let value: f64 = number
            .parse()
            .map_err(|_| format!("字节数 {input:?} 数值非法"))?;
        if !value.is_finite() || value < 0.0 {
            return Err(format!("字节数 {input:?} 必须为有限非负数"));
        }
        let multiplier = match suffix.trim().to_ascii_uppercase().as_str() {
            "" | "B" => 1u64,
            "KIB" => 1024,
            "MIB" => 1024 * 1024,
            "GIB" => 1024 * 1024 * 1024,
            "TIB" => 1024u64 * 1024 * 1024 * 1024,
            "KB" => 1000,
            "MB" => 1000 * 1000,
            "GB" => 1000 * 1000 * 1000,
            "TB" => 1000u64 * 1000 * 1000 * 1000,
            other => {
                return Err(format!(
                    "字节数单位 {other:?} 不受支持，可用 B/KiB/MiB/GiB/TiB/KB/MB/GB/TB"
                ));
            }
        };
        // 单位倍率最大为 2^40，可被 f64 精确表示；结果范围在下方统一校验。
        let bytes = value * multiplier as f64;
        if bytes >= u64::MAX as f64 {
            return Err(format!("字节数 {input:?} 超出上限"));
        }
        // 前面已确保 bytes 小于 u64::MAX，转换为整数不会截断。
        Ok(Self(bytes as u64))
    }
}

impl TryFrom<String> for ByteSize {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::from_str(&value)
    }
}

impl From<ByteSize> for String {
    fn from(value: ByteSize) -> Self {
        value.0.to_string()
    }
}

impl fmt::Display for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// 日志滚动、归档、压缩与清理配置。
///
/// 日志文件按自然日切分（新一天写入新文件）；同一天内超过 `max_file_size` 时再滚动出序号分片。
/// 空白日期不生成归档；超过 `archive_after_days` 天的日志打包为 `.gz`；清理时按修改时间升序删除
/// 最旧文件，优先删除压缩包，直到总量不超过 `max_total_size`（两者为 0 表示不限制）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    /// 是否启用文件日志，默认 `true`。
    pub file_enabled: bool,
    /// 是否输出到控制台（stdout），默认 `true`。与 `file_enabled` 相互独立，两者同时为
    /// `false` 时不输出任何日志。
    pub console_enabled: bool,
    /// 输出格式，默认纯文本；可选 `json`。
    pub format: LogFormat,
    /// 日志时间戳与文件日期使用的时区，默认 `Asia/Shanghai`（北京时间）。
    pub timezone: LogTimezone,
    /// 日志目录，默认 `./logs`。
    pub directory: PathBuf,
    /// 单个日志文件最大字节数，默认 `50MiB`；0 表示不按大小滚动。
    pub max_file_size: ByteSize,
    /// 超过该天数（按本地日期）的日志打包为 `.gz`，默认 15；0 表示不压缩。
    pub archive_after_days: u64,
    /// 日志总量上限，默认 `1GiB`；0 表示不按总量清理。
    pub max_total_size: ByteSize,
    /// 归档与清理的后台检查周期，默认 3600000 ms（1 小时）。
    pub cleanup_interval_ms: u64,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            file_enabled: true,
            console_enabled: true,
            format: LogFormat::Plain,
            timezone: LogTimezone::default(),
            directory: PathBuf::from("./logs"),
            max_file_size: ByteSize(50 * 1024 * 1024),
            archive_after_days: 15,
            max_total_size: ByteSize(1024 * 1024 * 1024),
            cleanup_interval_ms: 3_600_000,
        }
    }
}

/// 数据库配置。
///
/// 默认值是本地 SQLite 文件（`sqlite://data/cratestack.db`），单机内网开箱即可启动，不依赖任何
/// 外部数据库组件。需要 PostgreSQL 时把 `url` 改成 `postgres://` 连接串即可，后端由 scheme
/// 决定（见 `docs/architecture/database.md`）。
///
/// 账号有两种写法：直接写进 `url`，或留空后用 `username` / `password` 单独提供。
/// 后者的值按 RFC 3986 的 userinfo 规则做百分号编码，口令里出现 `@`、`:`、`/`、
/// `#`、`?`、空格等字符都不需要手工转义；两者同时存在时以 `username` / `password` 为准。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    /// 连接 URL，例如 `sqlite://data/cratestack.db` 或 `postgres://localhost:5432/cratestack`。
    pub url: String,
    /// 外置用户名；为空时沿用 `url` 里的用户名。
    pub username: Option<String>,
    /// 外置口令；为空时沿用 `url` 里的口令。
    pub password: Option<String>,
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_ms: u64,
}

impl std::fmt::Debug for DatabaseConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let masked_url = crate::render::mask_url_password(&self.url);
        let masked_password = self.password.as_ref().map(|_| "<redacted>");
        formatter
            .debug_struct("DatabaseConfig")
            .field("url", &masked_url)
            .field("username", &self.username)
            .field("password", &masked_password)
            .field("max_connections", &self.max_connections)
            .field("min_connections", &self.min_connections)
            .field("acquire_timeout_ms", &self.acquire_timeout_ms)
            .finish()
    }
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: "sqlite://data/cratestack.db".to_owned(),
            username: None,
            password: None,
            max_connections: 20,
            min_connections: 8,
            acquire_timeout_ms: 3_000,
        }
    }
}

impl DatabaseConfig {
    /// 把外置的 `username` / `password` 合并进 `url`，返回可直接交给驱动的连接串。
    ///
    /// 两者都未提供时原样返回 `url`（不解析、不改写），因此 `sqlite:` 这类没有
    /// userinfo 的连接串不会被改动。
    pub fn resolved_url(&self) -> Result<String, DatabaseUrlError> {
        let url = self.url.trim();
        let username = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let password = self.password.as_deref().filter(|value| !value.is_empty());
        if username.is_none() && password.is_none() {
            return Ok(url.to_owned());
        }
        let mut parsed =
            Url::parse(url).map_err(|error| DatabaseUrlError::Parse(error.to_string()))?;
        let scheme = parsed.scheme().to_owned();
        if scheme != "postgres" {
            return Err(DatabaseUrlError::UnsupportedScheme(scheme));
        }
        if let Some(username) = username {
            parsed
                .set_username(&escape_percent(username))
                .map_err(|()| DatabaseUrlError::Credentials)?;
        }
        if let Some(password) = password {
            parsed
                .set_password(Some(&escape_percent(password)))
                .map_err(|()| DatabaseUrlError::Credentials)?;
        }
        Ok(parsed.into())
    }
}

/// 把字面量 `%` 转义成 `%25`。
///
/// `url` crate 的 userinfo 编码集合不含 `%`（它假定调用方传入的已是合法百分号编码），
/// 因此字面量 `%` 必须先自行转义，否则驱动侧 `percent_decode` 会把 `%XX` 当成转义序列。
fn escape_percent(value: &str) -> String {
    if value.contains('%') {
        value.replace('%', "%25")
    } else {
        value.to_owned()
    }
}

/// `database.url` 与 `database.username` / `database.password` 合并失败的原因。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DatabaseUrlError {
    /// `url` 不是合法的 URL。
    #[error("database.url 无法解析为连接串: {0}")]
    Parse(String),
    /// 连接串的 scheme 不接受 userinfo。
    #[error(
        "database.url 的 scheme `{0}` 不支持 database.username / database.password，账号只能写在 url 里"
    )]
    UnsupportedScheme(String),
    /// 用户名或口令写入失败（连接串缺少主机名等）。
    #[error(
        "database.url 无法写入 database.username / database.password，请检查连接串是否包含主机名"
    )]
    Credentials,
}

#[cfg(test)]
mod database_url_tests {
    use super::*;

    #[test]
    fn keeps_url_when_no_external_credentials() {
        let config = DatabaseConfig {
            url: "postgres://cratestack:inline@localhost:5432/cratestack".to_owned(),
            ..DatabaseConfig::default()
        };

        assert_eq!(
            config.resolved_url().expect("连接串应可解析"),
            "postgres://cratestack:inline@localhost:5432/cratestack"
        );
    }

    #[test]
    fn keeps_sqlite_url_untouched() {
        let config = DatabaseConfig {
            url: "sqlite://data/cratestack.db".to_owned(),
            ..DatabaseConfig::default()
        };

        assert_eq!(
            config.resolved_url().expect("连接串应可解析"),
            "sqlite://data/cratestack.db"
        );
    }

    #[test]
    fn encodes_special_characters_in_external_credentials() {
        let config = DatabaseConfig {
            url: "postgres://db.internal:5432/cratestack".to_owned(),
            username: Some("cratestack user@corp".to_owned()),
            password: Some("p@ss:word/with#chars?&%".to_owned()),
            ..DatabaseConfig::default()
        };

        let url = config.resolved_url().expect("连接串应可解析");

        // `&` 属于 RFC 3986 的 sub-delims，userinfo 里合法，因此不编码；
        // 字面量 `%` 必须先转义成 `%25`，否则会被驱动当成转义序列前缀。
        assert_eq!(
            url,
            "postgres://cratestack%20user%40corp:p%40ss%3Aword%2Fwith%23chars%3F&%25@db.internal:5432/cratestack"
        );
    }

    #[test]
    fn external_credentials_override_inline_ones() {
        let config = DatabaseConfig {
            url: "postgres://inline:inline@db.internal:5432/cratestack".to_owned(),
            username: Some("outer".to_owned()),
            password: Some("secret".to_owned()),
            ..DatabaseConfig::default()
        };

        assert_eq!(
            config.resolved_url().expect("连接串应可解析"),
            "postgres://outer:secret@db.internal:5432/cratestack"
        );
    }

    #[test]
    fn blank_credentials_are_treated_as_absent() {
        let config = DatabaseConfig {
            url: "postgres://inline:inline@db.internal:5432/cratestack".to_owned(),
            username: Some("   ".to_owned()),
            password: Some(String::new()),
            ..DatabaseConfig::default()
        };

        assert_eq!(
            config.resolved_url().expect("连接串应可解析"),
            "postgres://inline:inline@db.internal:5432/cratestack"
        );
    }

    #[test]
    fn rejects_external_credentials_on_sqlite() {
        let config = DatabaseConfig {
            url: "sqlite://data/cratestack.db".to_owned(),
            username: Some("outer".to_owned()),
            ..DatabaseConfig::default()
        };

        let error = config.resolved_url().expect_err("SQLite 不接受外置账号");

        assert_eq!(
            error,
            DatabaseUrlError::UnsupportedScheme("sqlite".to_owned())
        );
        assert!(error.to_string().contains("database.url 的 scheme"));
    }

    #[test]
    fn rejects_unparsable_url() {
        let config = DatabaseConfig {
            url: "not a url".to_owned(),
            password: Some("secret".to_owned()),
            ..DatabaseConfig::default()
        };

        let error = config.resolved_url().expect_err("非法连接串应报错");

        assert!(matches!(error, DatabaseUrlError::Parse(_)));
        assert!(error.to_string().contains("database.url 无法解析为连接串"));
    }
}

/// 存储占用相关快照的缓存有效期默认值（毫秒）。
///
/// 同时作用于深度扫描结果与仪表盘的去重存储字节聚合，两者共用同一个有效期。
pub const STORAGE_USAGE_CACHE_DEFAULT_TTL_MS: u64 = 60_000;

/// 存储配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    /// 存储根目录，默认 `./data`。
    pub root: PathBuf,
    /// 写入后是否执行 fsync，默认 `false`。
    pub fsync: bool,
    /// 存储占用相关快照的进程内缓存有效期，单位毫秒，默认 60000，0 表示每次都重新计算。
    ///
    /// 作用于两处：
    /// - `GET /api/system/storage?scan=true` 的深度扫描结果。全量遍历 `data/` 在 rustup
    ///   镜像达到数十 GB 时需要数秒，缓存让轮询与多标签页共用同一份结果；需要实时读数时
    ///   可带 `refresh=true` 绕过缓存。缺省的低 IO 模式只做一次 `statvfs` 加一条聚合 SQL，
    ///   开销与 `data/` 规模无关，既不读也不写这份缓存。
    /// - `GET /api/dashboard` 的 `storageBytes`：对四张登记表 UNION ALL 后按 `storage_path`
    ///   去重求和，属全表扫描，因此按同一有效期缓存。
    ///
    /// 两处各自持有一个缓存实例，互不覆盖。
    pub usage_cache_ttl_ms: u64,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            root: PathBuf::from("./data"),
            fsync: false,
            usage_cache_ttl_ms: STORAGE_USAGE_CACHE_DEFAULT_TTL_MS,
        }
    }
}

/// 部署模式配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeploymentConfig {
    /// 部署模式：`auto`、`intranet`、`internet`、`mixed`。
    pub mode: DeploymentMode,
    /// 离线锁：为真时禁止一切出网请求。
    pub offline_lock: bool,
    /// 是否允许直接上传制品。
    pub direct_upload_enabled: bool,
    /// 是否允许在线同步 rustup 数据。
    pub online_rustup_enabled: bool,
    /// 是否允许回源抓取 Cargo 代理内容。
    pub cargo_proxy_fetch_enabled: bool,
    /// 是否启用网络环境探测。
    pub network_probe_enabled: bool,
    /// 单次探测超时，默认 2000 ms。
    pub probe_timeout_ms: u64,
    /// 探测结果缓存时长，默认 300000 ms。
    pub probe_cache_ttl_ms: u64,
}

impl Default for DeploymentConfig {
    fn default() -> Self {
        Self {
            mode: DeploymentMode::Auto,
            offline_lock: false,
            direct_upload_enabled: true,
            online_rustup_enabled: true,
            cargo_proxy_fetch_enabled: true,
            network_probe_enabled: true,
            probe_timeout_ms: 2_000,
            probe_cache_ttl_ms: 300_000,
        }
    }
}

/// 部署模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DeploymentMode {
    /// 启动时按网络探测结果自动判定，判定后冻结。
    Auto,
    /// 内网：禁止一切出网能力。
    Intranet,
    /// 外网：允许回源。
    Internet,
    /// 混合：内网部署但允许显式回源。
    Mixed,
}

impl DeploymentMode {
    /// 稳定协议值：`auto`=1、`intranet`=2、`internet`=3、`mixed`=4。
    pub const fn code(self) -> i32 {
        match self {
            Self::Auto => 1,
            Self::Intranet => 2,
            Self::Internet => 3,
            Self::Mixed => 4,
        }
    }

    /// 是否为内网硬边界模式。
    pub fn is_intranet(self) -> bool {
        matches!(self, Self::Intranet)
    }

    /// 解析模式字符串，未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "intranet" => Some(Self::Intranet),
            "internet" => Some(Self::Internet),
            "mixed" => Some(Self::Mixed),
            _ => None,
        }
    }
}

/// 代理与上游配置。
mod admin;
mod proxy;
mod rustup;

pub use admin::*;
pub use proxy::*;
pub use rustup::*;
