//! 配置结构定义。
//!
//! 键名、默认值与语义见 `docs/protocols/config.md`，改动必须同步该文档。
//! 所有超时与时长统一使用毫秒，避免单位歧义。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 全部运行配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub deployment: DeploymentConfig,
    pub admin: AdminConfig,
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

/// 存储配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    /// 存储根目录，默认 `./data`。
    pub root: PathBuf,
    /// 写入后是否执行 fsync，默认 `false`。
    pub fsync: bool,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            root: PathBuf::from("./data"),
            fsync: false,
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

/// 管理端配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminConfig {
    pub auth: AdminAuthConfig,
}

/// 管理端会话认证配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminAuthConfig {
    pub enabled: bool,
    /// 共享 token，禁止写入仓库配置文件。
    pub token: String,
    pub cookie_name: String,
    pub session_ttl_ms: u64,
    pub cookie_secure: bool,
    pub verbose_error: bool,
}

impl Default for AdminAuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            token: String::new(),
            cookie_name: "rust_rsp_admin".to_owned(),
            session_ttl_ms: 43_200_000,
            cookie_secure: false,
            verbose_error: false,
        }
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
        assert_eq!(config.database.max_connections, 20);
        assert_eq!(config.database.min_connections, 8);
        assert_eq!(config.database.acquire_timeout_ms, 3_000);
        assert_eq!(config.storage.root, PathBuf::from("./data"));
        assert!(!config.storage.fsync);
        assert_eq!(config.deployment.mode, DeploymentMode::Auto);
        assert_eq!(config.deployment.probe_timeout_ms, 2_000);
        assert_eq!(config.admin.auth.cookie_name, "rust_rsp_admin");
        assert_eq!(config.admin.auth.session_ttl_ms, 43_200_000);
    }

    #[test]
    fn intranet_is_detected() {
        assert!(DeploymentMode::Intranet.is_intranet());
        assert!(!DeploymentMode::Mixed.is_intranet());
    }
}
