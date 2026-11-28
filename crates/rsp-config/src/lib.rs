//! 配置结构、加载顺序与校验。
//!
//! 加载顺序：内置默认值 → `config/default.toml` → `RSP_` 前缀环境变量（`__` 分隔层级）
//! → 命令行参数。语义见 `docs/protocols/config.md`。

pub mod loader;
pub mod model;

pub use loader::{ConfigError, DEFAULT_CONFIG_PATH, load, load_default};
pub use model::{
    AdminAuthConfig, AdminConfig, CargoUpstreamConfig, Config, DatabaseConfig, DeploymentConfig,
    DeploymentMode, ProxyCacheConfig, ProxyConcurrencyConfig, ProxyConfig, RustupUpstreamConfig,
    ServerConfig, StorageConfig,
};
