//! rustup 域、分片上传、扫描、指标与任务队列配置。

use super::*;

/// rustup 文件下载并发配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RustupDownloadConfig {
    /// 全局最大并发下载数，默认 12；非正值回退 4。
    pub max_concurrent_downloads: i32,
}

impl Default for RustupDownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent_downloads: 12,
        }
    }
}

impl RustupDownloadConfig {
    /// 生效的并发下载数：非正值回退 4。
    pub fn effective_max_concurrent_downloads(&self) -> usize {
        if self.max_concurrent_downloads <= 0 {
            4
        } else {
            usize::try_from(self.max_concurrent_downloads).unwrap_or(usize::MAX)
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
    /// 同步扫描请求的最大处理时间，默认 1800000 ms（30 分钟），0 表示不限制。
    pub sync_request_timeout_ms: u64,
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
            sync_request_timeout_ms: 1_800_000,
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
    /// 单任务失败重试次数，默认 1；首次执行不计入重试。
    pub retry_count: u32,
    /// 重试退避基数，默认 5000 ms；实际等待为基数乘以 2^(n-1)，单次不超过 6 倍。
    pub retry_backoff_ms: u64,
    /// 任务租约时长，默认 300000 ms；租约过期的运行中任务会被启动恢复回收。
    pub lease_ttl_ms: u64,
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
            lease_ttl_ms: 300_000,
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

    /// 单个任务允许的执行次数：首次执行加重试次数，至少 1 次。
    pub fn max_attempts(&self) -> u32 {
        self.retry_count.saturating_add(1)
    }

    /// 生效的租约时长：0 回退 300000 ms，避免配置为 0 导致任务被立即回收。
    pub fn effective_lease_ttl_ms(&self) -> u64 {
        if self.lease_ttl_ms == 0 {
            300_000
        } else {
            self.lease_ttl_ms
        }
    }
}
