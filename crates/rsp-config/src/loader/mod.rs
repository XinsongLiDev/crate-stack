//! 配置加载与校验。
//!
//! 加载顺序见 `docs/protocols/config.md`：
//! 默认值 → 外部指定的配置文件（`-c` / `--conf` / `--config` > `RSP_CONFIG` > `config/default.toml`，
//! 文件只需写要改的键，其余保持默认）
//! → `RSP_` 环境变量（`__` 分隔层级）→ 命令行覆盖（`--host` / `--port` / `--mode`）。
//! 加载失败必须启动即退出，禁止带病启动。

use std::path::{Path, PathBuf};

use crate::model::{
    AdminUserConfig, Config, DEFAULT_PROXY_INDEX_MAX_BYTES, DeploymentMode, LicenseUnknownPolicy,
    LogFormat, METRICS_MIN_SAMPLE_INTERVAL_MS,
};

use rsp_common::AdminRole;

/// 默认配置文件相对路径。
pub const DEFAULT_CONFIG_PATH: &str = "config/default.toml";

/// 外部配置文件路径的环境变量名；用于容器与多实例部署时指向挂载目录。
pub const CONFIG_PATH_ENV: &str = "RSP_CONFIG";

/// 配置文件的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigSource {
    /// 命令行 `-c` / `--conf` / `--config` 指定。
    Cli,
    /// 环境变量 `RSP_CONFIG` 指定。
    Env,
    /// 默认路径 `config/default.toml`。
    Default,
    /// 没有任何配置文件，只使用内置默认值。
    Builtin,
}

/// 按「命令行 > `RSP_CONFIG` > 默认路径」选定配置文件（纯函数，便于测试）。
///
/// 前两者属于外部显式指定，返回的 `Some` 一定要求文件存在；默认路径不存在时返回 `None`，
/// 由调用方回退内置默认值。
fn choose_config_path(
    explicit: Option<&Path>,
    from_env: Option<&str>,
    default_exists: bool,
) -> (Option<PathBuf>, ConfigSource) {
    if let Some(path) = explicit {
        return (Some(path.to_path_buf()), ConfigSource::Cli);
    }
    if let Some(path) = from_env {
        return (Some(PathBuf::from(path)), ConfigSource::Env);
    }
    if default_exists {
        return (
            Some(PathBuf::from(DEFAULT_CONFIG_PATH)),
            ConfigSource::Default,
        );
    }
    (None, ConfigSource::Builtin)
}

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
    /// 配置文件路径不存在（显式指定时不允许静默回退默认值）。
    #[error("配置文件不存在 {path}")]
    Missing { path: String },
    /// 配置渲染失败。
    #[error("渲染配置失败: {source}")]
    Render {
        #[source]
        source: toml::ser::Error,
    },
}

/// 加载配置，不带命令行覆盖项。
///
/// 配置文件按 `RSP_CONFIG` > `config/default.toml` 选定；两者都不存在时仅使用默认值与环境变量。
/// 文件是部分配置：只覆盖其中出现的键，其余保持 `Config::default()`。
pub fn load_default() -> Result<Config, ConfigError> {
    load_with_overrides(&ConfigOverrides::default())
}

/// 按默认路径加载配置，并叠加命令行覆盖项（`--host` / `--port` / `--mode`）。
///
/// `config/default.toml` 不存在时静默回退默认值；命令行显式给出的 `--config` 路径不存在时
/// 必须报错，避免「改了路径却仍在读默认配置」这类难以定位的启动问题。
pub fn load_with_overrides(overrides: &ConfigOverrides) -> Result<Config, ConfigError> {
    let (path, source) = resolve_source(overrides);
    if let Some(path) = path.as_deref() {
        require_explicit_exists(path, source)?;
    }
    let mut config = load(path.as_deref())?;
    overrides.apply(&mut config);
    normalize(&mut config);
    validate(&config)?;
    Ok(config)
}

/// 外部显式指定（命令行 `--config` 或 `RSP_CONFIG`）的路径必须存在，
/// 避免「改了路径却仍在读默认配置」这类难以定位的启动问题；默认路径允许缺失。
fn require_explicit_exists(path: &Path, source: ConfigSource) -> Result<(), ConfigError> {
    let explicit = matches!(source, ConfigSource::Cli | ConfigSource::Env);
    if explicit && !path.exists() {
        return Err(ConfigError::Missing {
            path: path.display().to_string(),
        });
    }
    Ok(())
}

/// 计算本次加载选中的配置文件与来源。
///
/// 与加载函数使用同一套选择逻辑，供启动日志与错误提示复用，
/// 避免「提示的路径与实际读取的路径不一致」。
pub fn resolve_source(overrides: &ConfigOverrides) -> (Option<PathBuf>, ConfigSource) {
    let env_path = env(CONFIG_PATH_ENV);
    choose_config_path(
        overrides.config_path.as_deref(),
        env_path.as_deref(),
        Path::new(DEFAULT_CONFIG_PATH).exists(),
    )
}

/// 命令行对配置的覆盖项；未给出的字段保持配置文件与环境变量的结果。
#[derive(Debug, Clone, Default)]
pub struct ConfigOverrides {
    config_path: Option<PathBuf>,
    host: Option<String>,
    port: Option<u16>,
    mode: Option<DeploymentMode>,
}

impl ConfigOverrides {
    /// 指定配置文件路径（`-c` / `--conf` / `--config`），不存在时加载失败。
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// 覆盖 `server.host`（`--host`）。
    pub fn with_host(mut self, host: String) -> Self {
        self.host = Some(host);
        self
    }

    /// 覆盖 `server.port`（`--port`）。
    pub fn with_port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// 覆盖 `deployment.mode`（`--mode`）。
    pub fn with_mode(mut self, mode: DeploymentMode) -> Self {
        self.mode = Some(mode);
        self
    }

    /// 命令行显式指定的配置文件路径（`-c` / `--conf` / `--config`）。
    pub fn config_path(&self) -> Option<&Path> {
        self.config_path.as_deref()
    }

    /// 把覆盖项写入配置对象。
    pub fn apply(&self, config: &mut Config) {
        if let Some(host) = &self.host {
            config.server.host = host.clone();
        }
        if let Some(port) = self.port {
            config.server.port = port;
        }
        if let Some(mode) = self.mode {
            config.deployment.mode = mode;
        }
    }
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

/// 解析 `用户名:口令:角色` 形式的账号列表，条目间用逗号分隔。
///
/// 用于 `RSP_ADMIN__AUTH__USERS`；口令里不允许出现冒号，避免歧义。
fn parse_admin_users(value: &str) -> Result<Vec<AdminUserConfig>, ConfigError> {
    let key = "RSP_ADMIN__AUTH__USERS";
    let mut users = Vec::new();
    for entry in split_list(value) {
        let mut parts = entry.splitn(3, ':');
        let (Some(username), Some(password)) = (parts.next(), parts.next()) else {
            return Err(ConfigError::Env {
                key: key.to_owned(),
                value: value.to_owned(),
            });
        };
        let Some(role) = parts.next() else {
            return Err(ConfigError::Env {
                key: key.to_owned(),
                value: value.to_owned(),
            });
        };
        users.push(AdminUserConfig {
            username: username.trim().to_owned(),
            password: password.to_owned(),
            role: role.trim().to_owned(),
        });
    }
    Ok(users)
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

mod env;

use env::{apply_env, normalize, validate};
