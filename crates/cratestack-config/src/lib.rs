//! 配置结构、加载顺序与校验。
//!
//! 加载顺序：内置默认值 → 外部指定的配置文件（`--config` > `CRATESTACK_CONFIG` > `config/default.toml`）
//! → `CRATESTACK_` 前缀环境变量（`__` 分隔层级）→ 命令行覆盖（`--host` / `--port` / `--mode`）。
//! 语义见 `docs/protocols/config.md`。

pub mod loader;
pub mod model;
pub mod render;

pub use loader::{
    CONFIG_PATH_ENV, ConfigError, ConfigOverrides, ConfigSource, DEFAULT_CONFIG_PATH, load,
    load_default, load_with_overrides, resolve_source,
};
pub use model::{
    AdminAuthConfig, AdminConfig, AdminUserConfig, ByteSize, CargoAuthConfig, CargoConfig,
    CargoGovernanceConfig, CargoImportConfig, CargoMergeConfig, CargoUpstreamConfig,
    ChunkUploadConfig, Config, CorsConfig, DEFAULT_PROXY_INDEX_MAX_BYTES, DatabaseConfig,
    DatabaseUrlError, DeploymentConfig, DeploymentMode, ExportCapacityConfig,
    ExportRetentionConfig, ImportCapacityConfig, ImportStagingConfig, JobQueueConfig,
    LicenseUnknownPolicy, LocalScanConfig, LogFormat, LogTimezone, LoggingConfig,
    METRICS_MIN_SAMPLE_INTERVAL_MS, MetricsConfig, ProxyCacheConfig, ProxyConcurrencyConfig,
    ProxyConfig, ProxyHealthConfig, ProxyPresetConfig, RustupDownloadConfig,
    RustupReleaseSyncConfig, RustupSyncConfig, RustupUpstreamConfig,
    STORAGE_USAGE_CACHE_DEFAULT_TTL_MS, SearchConfig, ServerConfig, StorageConfig, WebhookConfig,
};
pub use render::render;
