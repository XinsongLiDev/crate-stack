//! 代理、上游与 Cargo 域配置。

use super::*;

/// 代理子系统配置：并发、上游、缓存、预设与健康检查。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyConfig {
    pub concurrency: ProxyConcurrencyConfig,
    pub cargo: CargoUpstreamConfig,
    pub rustup: RustupUpstreamConfig,
    pub fetch: ProxyFetchConfig,
    pub cache: ProxyCacheConfig,
    pub presets: ProxyPresetConfig,
    pub health: ProxyHealthConfig,
}

/// 代理回源取数策略配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyFetchConfig {
    /// 生效端点计划缓存时长（毫秒），默认 20000；0 表示禁用缓存。
    pub endpoint_plan_cache_ttl_ms: u64,
    /// 是否对索引与小文本回源启用并行竞速（hedge），默认开启。
    pub hedge_enabled: bool,
    /// 并行竞速时备用端点的延迟启动时间（毫秒），默认 400。
    pub hedge_delay_ms: u64,
}

impl Default for ProxyFetchConfig {
    fn default() -> Self {
        Self {
            endpoint_plan_cache_ttl_ms: 20_000,
            hedge_enabled: true,
            hedge_delay_ms: 400,
        }
    }
}

/// 代理上游预设来源。
///
/// 外部 TOML 文件存在时整体替换编译期内置预设；文件不存在时回退
/// `crates/cratestack-platform/src/proxy/preset.rs` 的内置预设。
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

/// 代理端点健康与熔断配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyHealthConfig {
    /// 是否启用运行时健康排序与熔断，默认 true。
    pub enabled: bool,
    /// 连续失败多少次后熔断（Open），默认 3。
    pub failure_threshold: u32,
    /// 熔断冷却时间（毫秒），到期后进入 HalfOpen 允许一次探测，默认 30000。
    pub cooldown_ms: u64,
    /// 探测间隔（毫秒），Open 状态到期前最短探测间隔，默认 30000。
    pub probe_interval_ms: u64,
    /// EWMA 延迟平滑系数，取值 (0.0, 1.0]，默认 0.3。
    pub ewma_alpha: f64,
    /// 上游 404 负缓存时长（毫秒），默认 300000；0 表示禁用负缓存。
    pub not_found_ttl_ms: u64,
    /// 慢源保护的最低平均吞吐（字节/秒），默认 32768；0 表示禁用慢源保护。
    pub slow_source_min_bytes_per_second: u64,
    /// 慢源保护统计窗口（毫秒），默认 30000；启用慢源保护时必须大于 0。
    pub slow_source_window_ms: u64,
    /// 慢源保护首次判定窗口（毫秒），默认 10000；0 或大于统计窗口时按统计窗口生效。
    pub slow_source_initial_window_ms: u64,
}

impl Default for ProxyHealthConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            failure_threshold: 3,
            cooldown_ms: 30_000,
            probe_interval_ms: 30_000,
            ewma_alpha: 0.3,
            not_found_ttl_ms: 300_000,
            slow_source_min_bytes_per_second: 32_768,
            slow_source_window_ms: 30_000,
            slow_source_initial_window_ms: 10_000,
        }
    }
}

/// 代理并发上限与等待超时。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProxyConcurrencyConfig {
    /// 全局并发上限，默认 128。
    pub max: u32,
    /// Cargo 端点并发上限，缺省继承 `max`。
    pub cargo: Option<u32>,
    /// rustup 端点并发上限，缺省继承 `max`。
    pub rustup: Option<u32>,
    /// 等待下载并发名额的超时（毫秒），默认 30000；0 回退 30000。
    pub acquire_timeout_ms: u64,
}

impl Default for ProxyConcurrencyConfig {
    fn default() -> Self {
        Self {
            max: 128,
            cargo: None,
            rustup: None,
            acquire_timeout_ms: 30_000,
        }
    }
}

impl ProxyConcurrencyConfig {
    /// 全局并发上限，非正值回退 128。
    pub fn effective_max(&self) -> u32 {
        if self.max == 0 { 128 } else { self.max }
    }

    /// Cargo 并发上限，未配置时继承全局上限。
    pub fn effective_cargo(&self) -> u32 {
        positive(self.cargo).unwrap_or_else(|| self.effective_max())
    }

    /// rustup 并发上限，未配置时继承全局上限。
    pub fn effective_rustup(&self) -> u32 {
        positive(self.rustup).unwrap_or_else(|| self.effective_max())
    }

    /// 等待下载并发名额的超时，0 回退 30000 毫秒。
    pub fn effective_acquire_timeout(&self) -> std::time::Duration {
        let millis = if self.acquire_timeout_ms == 0 {
            30_000
        } else {
            self.acquire_timeout_ms
        };
        std::time::Duration::from_millis(millis)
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
    /// 正常缓存条目自最后访问起的保留期，超过后由清理任务删除。
    pub expired_retention_ms: u64,
    /// 孤儿文件（无数据库条目引用的缓存文件）的保留期。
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
            expired_retention_ms: 2_592_000_000,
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
    /// 本地已有版本时是否优先返回本地索引，仅等待有限预算的上游结果。
    pub proxy_index_local_first: bool,
    /// 本地优先合并时等待上游索引的预算（毫秒），默认 400。
    pub proxy_index_local_wait_ms: u64,
}

impl Default for CargoMergeConfig {
    fn default() -> Self {
        Self {
            proxy_index_enabled: true,
            proxy_index_max_bytes: 8_388_608,
            proxy_index_local_first: true,
            proxy_index_local_wait_ms: 400,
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
