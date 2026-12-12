//! 配置结构定义。
//!
//! 键名、默认值与语义见 `docs/protocols/config.md`，改动必须同步该文档。
//! 所有超时与时长统一使用毫秒，避免单位歧义。

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use chrono_tz::Tz as IanaTimeZone;
use serde::{Deserialize, Serialize};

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
            "plain" | "text" | "textual" => Some(Self::Plain),
            "json" => Some(Self::Json),
            _ => None,
        }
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
/// 供 `rsp-infra` 的日志时区复用，避免同一份解析规则存在两份实现。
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
        let bytes = value * multiplier as f64;
        if bytes >= u64::MAX as f64 {
            return Err(format!("字节数 {input:?} 超出上限"));
        }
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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_ms: u64,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: "postgres://rust_rsp:rust_rsp@localhost:5432/rust_rsp".to_owned(),
            max_connections: 20,
            min_connections: 8,
            acquire_timeout_ms: 3_000,
        }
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyConfig {
    pub concurrency: ProxyConcurrencyConfig,
    pub cargo: CargoUpstreamConfig,
    pub rustup: RustupUpstreamConfig,
    pub cache: ProxyCacheConfig,
    pub presets: ProxyPresetConfig,
}

/// 代理上游预设来源。
///
/// 外部 TOML 文件存在时整体替换编译期内置预设；文件不存在时回退
/// `crates/rsp-platform/src/proxy/preset.rs` 的 11 条内置预设。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyPresetConfig {
    /// 外部预设文件路径，相对路径基于进程工作目录。
    pub external_path: String,
}

impl Default for ProxyPresetConfig {
    fn default() -> Self {
        Self {
            external_path: "config/proxy-upstream-presets.toml".to_owned(),
        }
    }
}

impl ProxyPresetConfig {
    /// 归一化后的外部路径，空白表示只使用内置预设。
    pub fn effective_external_path(&self) -> Option<&str> {
        let trimmed = self.external_path.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

/// 代理并发上限。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyConcurrencyConfig {
    /// 全局并发上限，默认 64。
    pub max: u32,
    /// Cargo 端点并发上限，缺省继承 `max`。
    pub cargo: Option<u32>,
    /// rustup 端点并发上限，缺省继承 `max`。
    pub rustup: Option<u32>,
}

impl Default for ProxyConcurrencyConfig {
    fn default() -> Self {
        Self {
            max: 64,
            cargo: None,
            rustup: None,
        }
    }
}

impl ProxyConcurrencyConfig {
    /// 全局并发上限，非正值回退 64。
    pub fn effective_max(&self) -> u32 {
        if self.max == 0 { 64 } else { self.max }
    }

    /// Cargo 并发上限，未配置时继承全局上限。
    pub fn effective_cargo(&self) -> u32 {
        positive(self.cargo).unwrap_or_else(|| self.effective_max())
    }

    /// rustup 并发上限，未配置时继承全局上限。
    pub fn effective_rustup(&self) -> u32 {
        positive(self.rustup).unwrap_or_else(|| self.effective_max())
    }
}

/// 默认 Cargo 上游地址。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoUpstreamConfig {
    /// 默认 sparse index 地址。
    pub upstream_index: Option<String>,
    /// 默认 crate 下载根地址。
    pub upstream_crates: Option<String>,
}

impl Default for CargoUpstreamConfig {
    fn default() -> Self {
        Self {
            upstream_index: Some("https://rsproxy.cn/index/".to_owned()),
            upstream_crates: Some("https://rsproxy.cn/api/v1/crates".to_owned()),
        }
    }
}

/// 默认 rustup 上游地址。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustupUpstreamConfig {
    /// dist 根地址（上游回源根，不是客户端地址）。
    pub dist_server: Option<String>,
    /// update 根地址。
    pub update_root: Option<String>,
    /// 客户端 manifest 重写前缀；缺省时由 public_base_url 或请求头推导。
    pub client_dist_server: Option<String>,
}

impl Default for RustupUpstreamConfig {
    fn default() -> Self {
        Self {
            dist_server: Some("https://rsproxy.cn".to_owned()),
            update_root: Some("https://rsproxy.cn/rustup".to_owned()),
            client_dist_server: None,
        }
    }
}

/// 代理缓存配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyCacheConfig {
    pub cargo_index_ttl_ms: u64,
    pub cargo_index_stale_ttl_ms: u64,
    pub rustup_manifest_ttl_ms: u64,
    pub rustup_manifest_stale_ttl_ms: u64,
    pub rustup_update_ttl_ms: u64,
    pub rustup_update_stale_ttl_ms: u64,
    pub generic_ttl_ms: u64,
    pub generic_stale_ttl_ms: u64,
    pub cleanup_delay_ms: u64,
    pub orphan_retention_ms: u64,
    pub tmp_retention_ms: u64,
    /// 缓存总容量上限，0 表示不限制。
    pub max_total_bytes: u64,
    /// 淘汰目标水位百分比，取值 1..=100。
    pub eviction_target_percent: u8,
    pub max_text_bytes: u64,
    pub last_access_update_interval_ms: u64,
    pub stale_while_revalidate: bool,
    pub swr_max_concurrency: u32,
    pub swr_queue_capacity: u32,
}

impl Default for ProxyCacheConfig {
    fn default() -> Self {
        Self {
            cargo_index_ttl_ms: 1_800_000,
            cargo_index_stale_ttl_ms: 3_600_000,
            rustup_manifest_ttl_ms: 300_000,
            rustup_manifest_stale_ttl_ms: 3_600_000,
            rustup_update_ttl_ms: 1_800_000,
            rustup_update_stale_ttl_ms: 86_400_000,
            generic_ttl_ms: 300_000,
            generic_stale_ttl_ms: 3_600_000,
            cleanup_delay_ms: 3_600_000,
            orphan_retention_ms: 2_592_000_000,
            tmp_retention_ms: 86_400_000,
            max_total_bytes: 0,
            eviction_target_percent: 90,
            max_text_bytes: 16_777_216,
            last_access_update_interval_ms: 600_000,
            stale_while_revalidate: true,
            swr_max_concurrency: 64,
            swr_queue_capacity: 512,
        }
    }
}

/// 非零正整数选项。
fn positive(value: Option<u32>) -> Option<u32> {
    value.filter(|value| *value > 0)
}
/// Cargo 域配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoConfig {
    pub auth: CargoAuthConfig,
    pub import: CargoImportConfig,
    pub merge: CargoMergeConfig,
    pub governance: CargoGovernanceConfig,
}

/// Cargo token 认证配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoAuthConfig {
    /// 是否要求 Cargo 客户端携带 token。
    pub enabled: bool,
    /// 认证失败时返回给 Cargo 客户端的登录地址。
    pub login_url: String,
    /// 认证成功是否刷新 token 的最后使用时间。
    pub update_last_used_time: bool,
    /// 认证失败是否返回详细原因。
    pub verbose_error: bool,
}

impl Default for CargoAuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            login_url: String::new(),
            update_last_used_time: true,
            verbose_error: false,
        }
    }
}

/// Cargo 仓库包导入配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoImportConfig {
    /// 是否允许部分成功的导入继续推进，默认 `true`。
    ///
    /// 为 `true` 时，包内条目不完整（manifest 声明但 zip 缺失、单条摘要或元数据校验失败、
    /// 同名 crate 内容冲突）只跳过并计入响应统计与完整性报告，不中断整包导入；
    /// 显式设为 `false` 时这些情况直接返回错误并回滚已落盘文件。
    pub allow_partial: bool,
    /// 单批写入条数。
    pub batch_size: u32,
}

impl Default for CargoImportConfig {
    fn default() -> Self {
        Self {
            allow_partial: true,
            batch_size: 100,
        }
    }
}

/// Cargo sparse index 与代理索引合并配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoMergeConfig {
    /// 是否把上游代理索引合并进本地 sparse index。
    pub proxy_index_enabled: bool,
    /// 单个代理索引文件允许的最大字节数。
    pub proxy_index_max_bytes: u64,
}

impl Default for CargoMergeConfig {
    fn default() -> Self {
        Self {
            proxy_index_enabled: true,
            proxy_index_max_bytes: 8_388_608,
        }
    }
}

/// 代理索引文件默认上限，配置值非正时回退。
pub const DEFAULT_PROXY_INDEX_MAX_BYTES: u64 = 8_388_608;

/// Cargo 索引与发布治理配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CargoGovernanceConfig {
    /// 是否启用上游索引发布年龄过滤。
    pub release_age_enabled: bool,
    /// 上游版本最小发布年龄（分钟）。
    pub release_age_min_minutes: u64,
    /// 不参与发布年龄过滤的 crate 名。
    pub release_age_exempt_crates: Vec<String>,
    /// 是否启用发布时的 SPDX 许可证过滤。
    pub license_filter_enabled: bool,
    /// 允许的 SPDX 许可证标识符，支持 `WITH` 例外。
    pub license_allowed: Vec<String>,
    /// 许可证缺失或表达式无法解析时的处理策略。
    pub license_unknown_policy: LicenseUnknownPolicy,
    /// 不参与许可证过滤的 crate 名。
    pub license_exempt_crates: Vec<String>,
}

impl Default for CargoGovernanceConfig {
    fn default() -> Self {
        Self {
            release_age_enabled: false,
            release_age_min_minutes: 1440,
            release_age_exempt_crates: Vec::new(),
            license_filter_enabled: false,
            license_allowed: Vec::new(),
            license_unknown_policy: LicenseUnknownPolicy::Deny,
            license_exempt_crates: Vec::new(),
        }
    }
}

/// 许可证未知时的处理策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LicenseUnknownPolicy {
    /// 放行：许可证缺失或 SPDX 表达式无法解析仍允许发布。
    Allow,
    /// 拒绝（默认）：许可证缺失或表达式无法解析时拒绝发布。
    #[default]
    Deny,
}

impl LicenseUnknownPolicy {
    /// 解析策略名，允许大小写与前后空白，未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// rustup 文件下载并发配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustupDownloadConfig {
    /// 全局最大并发下载数，默认 32；非正值回退 4。
    pub max_concurrent_downloads: i32,
}

impl Default for RustupDownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: 32,
        }
    }
}

impl RustupDownloadConfig {
    /// 生效的并发下载数：非正值回退 4。
    pub fn effective_max_concurrent_downloads(&self) -> usize {
        if self.max_concurrent_downloads <= 0 {
            4
        } else {
            self.max_concurrent_downloads as usize
        }
    }
}

/// rustup 同步任务运行时配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustupSyncConfig {
    /// 文件任务落定后批量刷新任务统计的延迟，默认 2000 ms。
    pub counter_refresh_delay_ms: u64,
}

impl Default for RustupSyncConfig {
    fn default() -> Self {
        Self {
            counter_refresh_delay_ms: 2_000,
        }
    }
}

impl RustupSyncConfig {
    /// 生效的统计刷新延迟：0 回退 2000 ms。
    pub fn effective_counter_refresh_delay_ms(&self) -> u64 {
        if self.counter_refresh_delay_ms == 0 {
            2_000
        } else {
            self.counter_refresh_delay_ms
        }
    }
}

/// rustup 官方发布版本目录同步配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustupReleaseSyncConfig {
    /// 是否启用定时同步，默认 false。
    pub enabled: bool,
    /// Rust 官方发布公告页 URL。
    pub official_releases_url: String,
    /// 定时同步固定延迟，默认 43200000 ms（12 小时）。
    pub fixed_delay_ms: u64,
    /// 启动后首次同步延迟，默认 60000 ms（1 分钟）。
    pub initial_delay_ms: u64,
    /// 官方目录不可用或数据库为空时是否启用内置目录兜底，默认 true。
    pub bundled_fallback_enabled: bool,
    /// 内置目录资源路径，默认 rustup/bundled-release-versions.json。
    pub bundled_catalog_path: String,
}

impl Default for RustupReleaseSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            official_releases_url: "https://blog.rust-lang.org/releases/".to_owned(),
            fixed_delay_ms: 43_200_000,
            initial_delay_ms: 60_000,
            bundled_fallback_enabled: true,
            bundled_catalog_path: "rustup/bundled-release-versions.json".to_owned(),
        }
    }
}

impl RustupReleaseSyncConfig {
    /// 生效的官方目录 URL：空白时回退官方 releases 页面。
    pub fn effective_official_releases_url(&self) -> &str {
        let configured = self.official_releases_url.trim();
        if configured.is_empty() {
            "https://blog.rust-lang.org/releases/"
        } else {
            configured
        }
    }

    /// 生效的内置目录资源路径：空白时回退默认值。
    pub fn effective_bundled_catalog_path(&self) -> &str {
        let configured = self.bundled_catalog_path.trim();
        if configured.is_empty() {
            "rustup/bundled-release-versions.json"
        } else {
            configured
        }
    }
}

/// 分片上传配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChunkUploadConfig {
    /// 会话空闲过期时间，默认 86400000 ms（24 小时）。
    pub session_ttl_ms: u64,
    /// 过期会话清理间隔，默认 900000 ms（15 分钟）。
    pub cleanup_delay_ms: u64,
    /// 会话缺省分片大小，默认 67108864 字节（64 MiB）。
    pub default_chunk_size: u64,
    /// 大请求专用超时，默认 300000 ms（5 分钟），0 表示不限制。
    ///
    /// 覆盖 `/api/chunk-uploads/**`、`/api/rustup-repositories/**` 与
    /// `/api/cargo-repositories/**` 三个前缀（它们同时被全局超时跳过）。
    /// `/api/local-scans/**` 虽也被全局超时跳过，但**不**叠加本值：同步扫描与对账
    /// 可能跨小时，需要可控耗时时应改用后台任务端点。
    ///
    /// 与 `server.request_timeout_ms` 分开配置：64 MiB 分片在 18 Mbps 链路上就要传 30 秒，
    /// 沿用全局 30 秒会让弱网下的分片请求被 408 掐断。
    pub request_timeout_ms: u64,
}

impl Default for ChunkUploadConfig {
    fn default() -> Self {
        Self {
            session_ttl_ms: 86_400_000,
            cleanup_delay_ms: 900_000,
            default_chunk_size: 64 * 1024 * 1024,
            request_timeout_ms: 300_000,
        }
    }
}

/// 本地扫描配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalScanConfig {
    /// 是否启用定时导入目录扫描，默认 false。
    pub enabled: bool,
    /// 导入收件箱根目录，空表示使用 storage.root 下的 import-inbox。
    pub import_inbox_root: String,
    /// 定时扫描间隔，默认 3600000 ms（1 小时）。
    pub fixed_delay_ms: u64,
    /// 文件稳定静默期，默认 3000 ms。
    pub stable_quiet_period_ms: u64,
    /// 单次扫描最多处理的文件数，-1 表示不限，默认 -1。
    pub max_files_per_run: i64,
    /// 扫描租约有效期，默认 86400000 ms（24 小时）。
    pub lease_ttl_ms: u64,
    /// SHA-256 并行度，-1 表示自动，默认 -1。
    pub sha256_parallelism: i64,
    /// 是否启用 SHA-256 的 mtime 缓存，默认 true。
    pub sha256_mtime_cache_enabled: bool,
    /// 元数据重建的批处理大小，默认 500。
    pub batch_update_size: u32,
}

impl Default for LocalScanConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            import_inbox_root: String::new(),
            fixed_delay_ms: 3_600_000,
            stable_quiet_period_ms: 3_000,
            max_files_per_run: -1,
            lease_ttl_ms: 86_400_000,
            sha256_parallelism: -1,
            sha256_mtime_cache_enabled: true,
            batch_update_size: 500,
        }
    }
}

impl LocalScanConfig {
    /// 生效的导入收件箱根目录：配置为空时使用 storage_root/import-inbox。
    pub fn effective_import_inbox_root(&self, storage_root: &std::path::Path) -> PathBuf {
        let configured = self.import_inbox_root.trim();
        if configured.is_empty() {
            storage_root.join("import-inbox")
        } else {
            PathBuf::from(configured)
        }
    }

    /// 生效的批处理大小：0 回退 500。
    pub fn effective_batch_update_size(&self) -> u64 {
        if self.batch_update_size == 0 {
            500
        } else {
            u64::from(self.batch_update_size)
        }
    }
}

/// 进程内检索缓存配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchConfig {
    /// 单个命名空间的条目上限，默认 512，必须大于 0。
    pub cache_max_entries: usize,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            cache_max_entries: 512,
        }
    }
}

/// 主机指标采样间隔下限（毫秒）。
///
/// sysinfo 的 CPU 使用率依赖两次采样差值，间隔小于 MINIMUM_CPU_UPDATE_INTERVAL
/// （200 ms）时读数无意义，因此配置校验要求不低于该值。
pub const METRICS_MIN_SAMPLE_INTERVAL_MS: u64 = 200;

/// 运行指标采集配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MetricsConfig {
    /// 主机指标（CPU、内存、磁盘、负载）采样间隔，单位毫秒，默认 5000，最小 200。
    ///
    /// 下限来自 sysinfo 的 MINIMUM_CPU_UPDATE_INTERVAL：小于 200 ms 的两次采样
    /// 无法算出有意义的 CPU 使用率。
    pub sample_interval_ms: u64,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            sample_interval_ms: 5000,
        }
    }
}

/// 导出文件保留策略。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExportRetentionConfig {
    /// 导出包与多卷清单最长保留时间，默认 604800000 ms（7 天）。
    pub ttl_ms: u64,
    /// 过期清理间隔，默认 3600000 ms（1 小时）。
    pub cleanup_delay_ms: u64,
    /// 导出目录总容量上限，0 表示不按容量清理。
    pub max_total_bytes: i64,
}

impl Default for ExportRetentionConfig {
    fn default() -> Self {
        Self {
            ttl_ms: 604_800_000,
            cleanup_delay_ms: 3_600_000,
            max_total_bytes: 0,
        }
    }
}

/// 重型导出容量保护配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExportCapacityConfig {
    /// 导出完成后必须保留的最小可用空间，默认 10737418240 字节（10 GiB）。
    pub min_free_bytes: i64,
    /// 预计输出大小的安全系数，默认 1.2。
    pub safety_factor: f64,
    /// 同时执行的重型导出任务上限，默认 1。
    pub max_concurrent_jobs: u32,
}

impl Default for ExportCapacityConfig {
    fn default() -> Self {
        Self {
            min_free_bytes: 10_737_418_240,
            safety_factor: 1.2,
            max_concurrent_jobs: 1,
        }
    }
}

impl ExportCapacityConfig {
    /// 生效的安全系数：非正数回退 1.0。
    pub fn effective_safety_factor(&self) -> f64 {
        if self.safety_factor.is_finite() && self.safety_factor > 0.0 {
            self.safety_factor
        } else {
            1.0
        }
    }

    /// 生效的并发上限：0 回退 1。
    pub fn effective_max_concurrent_jobs(&self) -> u32 {
        if self.max_concurrent_jobs == 0 {
            1
        } else {
            self.max_concurrent_jobs
        }
    }
}

/// 导入临时文件与 staging 文件保留策略。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImportStagingConfig {
    /// staging 文件最长保留时间，默认 86400000 ms（24 小时）。
    pub ttl_ms: u64,
    /// 清理任务执行间隔，默认 3600000 ms（1 小时）。
    pub cleanup_delay_ms: u64,
}

impl Default for ImportStagingConfig {
    fn default() -> Self {
        Self {
            ttl_ms: 86_400_000,
            cleanup_delay_ms: 3_600_000,
        }
    }
}

/// 导入前的磁盘容量预检配置。
///
/// 导入大包时会先按「预估写入量 × 安全系数 + 最小保留余量」检查目标文件系统剩余空间，
/// 不足时在写盘之前就返回 `IMPORT_CAPACITY_INSUFFICIENT`，避免跑到一半把磁盘写满。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImportCapacityConfig {
    /// 是否启用导入前磁盘预检，默认 true。
    pub enabled: bool,
    /// 导入完成后必须保留的最小可用空间，默认 0 字节（只要求放得下本包）。
    pub min_free_bytes: i64,
    /// 预估写入量的安全系数，默认 3.0；非正数按 1.0 处理。
    ///
    /// 包体通常是 tar.xz / zip 压缩过的，落盘的是解压后的 blob，
    /// 实测膨胀 1.5~5 倍，取 3.0 作为保守估计。
    pub safety_factor: f64,
}

impl Default for ImportCapacityConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_free_bytes: 0,
            safety_factor: 3.0,
        }
    }
}

impl ImportCapacityConfig {
    /// 生效的安全系数：非正数或非有限值回退 1.0。
    pub fn effective_safety_factor(&self) -> f64 {
        if self.safety_factor.is_finite() && self.safety_factor > 0.0 {
            self.safety_factor
        } else {
            1.0
        }
    }
}

/// 进程内任务队列执行器配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JobQueueConfig {
    /// 是否启用进程内任务队列，默认 true；关闭后业务服务回退为直接 spawn。
    pub enabled: bool,
    /// worker 并发数，默认 4。
    pub worker_count: usize,
    /// 队列容量，默认 1024。
    pub queue_capacity: usize,
    /// 单任务失败重试次数，默认 1。
    pub retry_count: u32,
    /// 重试退避基数，默认 5000 ms。
    pub retry_backoff_ms: u64,
    /// 启动时是否恢复未完成（Pending）任务，默认 true。
    pub recover_pending_on_startup: bool,
    /// 启动恢复的时间窗口，默认 86400000 ms（24 小时）。
    pub recover_lookback_ms: u64,
}

impl Default for JobQueueConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            worker_count: 4,
            queue_capacity: 1024,
            retry_count: 1,
            retry_backoff_ms: 5_000,
            recover_pending_on_startup: true,
            recover_lookback_ms: 86_400_000,
        }
    }
}

impl JobQueueConfig {
    /// 生效的 worker 并发数：0 回退 1。
    pub fn effective_worker_count(&self) -> usize {
        if self.worker_count == 0 {
            1
        } else {
            self.worker_count
        }
    }

    /// 生效的队列容量：0 回退 1。
    pub fn effective_queue_capacity(&self) -> usize {
        if self.queue_capacity == 0 {
            1
        } else {
            self.queue_capacity
        }
    }
}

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
    /// 失败重试退避基数，默认 30000 ms；按尝试次数线性放大。
    pub retry_backoff_ms: u64,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dispatch_delay_ms: 5_000,
            timeout_ms: 10_000,
            max_attempts: 5,
            retry_backoff_ms: 30_000,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub session_ttl_ms: u64,
    pub cookie_secure: bool,
    pub verbose_error: bool,
}

impl Default for AdminAuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            username: String::new(),
            password: String::new(),
            users: Vec::new(),
            cookie_name: "rust_rsp_admin".to_owned(),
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminUserConfig {
    pub username: String,
    /// 口令，禁止写入仓库配置文件。
    pub password: String,
    /// 角色名：`super_admin` / `operator` / `viewer`，不区分大小写。
    pub role: String,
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
        assert_eq!(config.logging.format, LogFormat::Plain);
        assert_eq!(config.logging.timezone.as_str(), "Asia/Shanghai");
        assert!(config.logging.file_enabled);
        assert!(config.logging.console_enabled);
        assert_eq!(config.database.max_connections, 20);
        assert_eq!(config.database.min_connections, 8);
        assert_eq!(config.database.acquire_timeout_ms, 3_000);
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
        assert_eq!(config.admin.auth.cookie_name, "rust_rsp_admin");
        assert_eq!(config.admin.auth.session_ttl_ms, 43_200_000);
        assert_eq!(config.proxy.concurrency.effective_max(), 64);
        assert_eq!(config.proxy.concurrency.effective_cargo(), 64);
        assert_eq!(config.proxy.concurrency.effective_rustup(), 64);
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
        assert_eq!(LogFormat::parse(" TEXT "), Some(LogFormat::Plain));
        assert_eq!(LogFormat::parse("json"), Some(LogFormat::Json));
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
        };
        assert_eq!(config.effective_cargo(), 4);
        assert_eq!(config.effective_rustup(), 16);

        let zero = ProxyConcurrencyConfig {
            max: 0,
            cargo: Some(0),
            rustup: Some(0),
        };
        assert_eq!(zero.effective_cargo(), 64);
        assert_eq!(zero.effective_rustup(), 64);
    }

    #[test]
    fn intranet_is_detected() {
        assert!(DeploymentMode::Intranet.is_intranet());
        assert!(!DeploymentMode::Mixed.is_intranet());
    }
}
