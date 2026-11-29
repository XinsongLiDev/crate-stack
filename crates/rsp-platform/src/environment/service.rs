//! 网络环境探测与部署能力判定服务。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_config::{Config, DeploymentMode};
use rsp_infra::entity::proxy_repository;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;

use crate::proxy::support::{
    build_upstream_uri, cargo_crate_download_path, ensure_capability_allowed, rustup_dist_path,
};
use crate::proxy::{ProxyEndpointKind, ProxyProtocolType};

/// 探测单个上游的兜底超时，配置未给出正数时使用，单位毫秒。
const DEFAULT_PROBE_TIMEOUT_MS: u64 = 5_000;

/// 进程级探测结果缓存的键上限，超过后清理过期条目。
const PROBE_CACHE_MAX_KEYS: usize = 64;

/// 网络环境稳定 code。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkEnvironment {
    /// 未知环境，按内网安全策略处理。
    Unknown,
    /// 内网环境。
    Intranet,
    /// 外网环境。
    Internet,
    /// 混合环境。
    Mixed,
    /// 离线锁定。
    LockedOffline,
}

impl NetworkEnvironment {
    /// 稳定协议值：unknown=0、intranet=1、internet=2、mixed=3、locked_offline=4。
    pub const fn code(self) -> i32 {
        match self {
            Self::Unknown => 0,
            Self::Intranet => 1,
            Self::Internet => 2,
            Self::Mixed => 3,
            Self::LockedOffline => 4,
        }
    }
}

/// 网络环境与部署能力响应。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEnvironmentView {
    /// 部署模式稳定 code。
    pub deployment_mode: i32,
    /// 当前网络环境稳定 code。
    pub environment: i32,
    /// 是否启用离线锁定。
    pub offline_lock: bool,
    /// 是否允许直传单个制品文件。
    pub direct_upload_allowed: bool,
    /// 是否允许在线 rustup 同步或下载。
    pub online_rustup_allowed: bool,
    /// 是否允许代理从上游拉取缺失缓存。
    pub cargo_proxy_fetch_allowed: bool,
    /// 探测或计算时间。
    pub detected_at: DateTime<Utc>,
    /// 判断依据。
    pub reasons: Vec<String>,
}

/// 网络环境与部署能力服务。
#[derive(Debug, Clone)]
pub struct EnvironmentService {
    config: Config,
    database: Option<DatabaseConnection>,
}

impl EnvironmentService {
    /// 仅依赖配置构造，不参与上游探测。
    pub fn new(config: Config) -> Self {
        Self {
            config,
            database: None,
        }
    }

    /// 携带数据库连接构造，auto 模式会探测已配置的上游。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Self {
        Self {
            config,
            database: Some(database),
        }
    }

    /// 计算当前网络环境与能力开关。
    ///
    /// 结果按配置指纹在进程内缓存 `deployment.probe_cache_ttl_ms`，并发调用按同一键
    /// single-flight，避免上游探测风暴。TTL 为 0 时每次实时探测。
    pub async fn current_environment(&self) -> NetworkEnvironmentView {
        let ttl_ms = self.config.deployment.probe_cache_ttl_ms;
        if ttl_ms == 0 {
            return self.detect().await;
        }
        let key = self.probe_cache_key();
        let now = Utc::now();
        if let Some(view) = probe_cache_get(&key, ttl_ms, now) {
            return view;
        }
        let flight = probe_flight_lock(&key);
        let guard = flight.lock().await;
        if let Some(view) = probe_cache_get(&key, ttl_ms, now) {
            drop(guard);
            return view;
        }
        let view = self.detect().await;
        probe_cache_store(&key, &view, ttl_ms);
        drop(guard);
        view
    }

    /// 缓存键：能影响探测结果的配置指纹，保证不同部署模式互不串味。
    fn probe_cache_key(&self) -> String {
        let deployment = &self.config.deployment;
        let dist_server = self
            .config
            .proxy
            .rustup
            .dist_server
            .as_deref()
            .unwrap_or_default();
        let update_root = self
            .config
            .proxy
            .rustup
            .update_root
            .as_deref()
            .unwrap_or_default();
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            deployment.mode.code(),
            deployment.offline_lock,
            deployment.direct_upload_enabled,
            deployment.online_rustup_enabled,
            deployment.cargo_proxy_fetch_enabled,
            deployment.network_probe_enabled,
            deployment.probe_timeout_ms,
            deployment.probe_cache_ttl_ms,
            self.config
                .proxy
                .cargo
                .upstream_index
                .as_deref()
                .unwrap_or_default(),
            self.config
                .proxy
                .cargo
                .upstream_crates
                .as_deref()
                .unwrap_or_default(),
            dist_server,
            update_root,
        )
    }
    /// 真实执行一次探测。
    async fn detect(&self) -> NetworkEnvironmentView {
        let mode = self.config.deployment.mode;
        let mut reasons = Vec::new();
        let environment = self.resolve_environment(mode, &mut reasons).await;
        let mut direct_upload_allowed =
            environment_bound_allowed(environment, self.config.deployment.direct_upload_enabled);
        let mut online_rustup_allowed = online_allowed(
            mode,
            environment,
            self.config.deployment.online_rustup_enabled,
        );
        let mut cargo_proxy_fetch_allowed = online_allowed(
            mode,
            environment,
            self.config.deployment.cargo_proxy_fetch_enabled,
        );
        if self.config.deployment.offline_lock {
            direct_upload_allowed = false;
            online_rustup_allowed = false;
            cargo_proxy_fetch_allowed = false;
            reasons.push("offline-lock 已启用，所有直传和外联能力被强制关闭".to_owned());
        }
        NetworkEnvironmentView {
            deployment_mode: mode.code(),
            environment: environment.code(),
            offline_lock: self.config.deployment.offline_lock,
            direct_upload_allowed,
            online_rustup_allowed,
            cargo_proxy_fetch_allowed,
            detected_at: Utc::now(),
            reasons,
        }
    }

    /// 校验是否允许直传单个制品文件。
    pub async fn require_direct_upload_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.direct_upload_allowed {
            return Err(AppError::with_message(
                ErrorCode::DeploymentDirectUploadDisabled,
                "当前部署模式禁止直传单个制品文件，请使用离线包导入",
            ));
        }
        Ok(())
    }

    /// 校验是否允许在线 rustup 同步或下载。
    pub async fn require_online_rustup_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.online_rustup_allowed {
            return Err(AppError::with_message(
                ErrorCode::DeploymentOnlineRustupDisabled,
                "当前部署模式禁止在线 rustup 同步或下载，请通过离线包导入",
            ));
        }
        Ok(())
    }

    /// 校验是否允许代理回源拉取缺失缓存。
    pub async fn require_cargo_proxy_fetch_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.cargo_proxy_fetch_allowed {
            return Err(AppError::with_message(
                ErrorCode::DeploymentProxyFetchDisabled,
                "当前部署模式禁止从上游拉取缺失缓存，请先导入离线包",
            ));
        }
        Ok(())
    }

    /// 按部署模式解析网络环境。
    async fn resolve_environment(
        &self,
        mode: DeploymentMode,
        reasons: &mut Vec<String>,
    ) -> NetworkEnvironment {
        if self.config.deployment.offline_lock {
            return NetworkEnvironment::LockedOffline;
        }
        match mode {
            DeploymentMode::Intranet => {
                reasons.push("配置指定 intranet 模式".to_owned());
                NetworkEnvironment::Intranet
            }
            DeploymentMode::Internet => {
                reasons.push("配置指定 internet 模式".to_owned());
                NetworkEnvironment::Internet
            }
            DeploymentMode::Mixed => {
                reasons.push("配置指定 mixed 模式".to_owned());
                NetworkEnvironment::Mixed
            }
            DeploymentMode::Auto => self.detect_auto_mode(reasons).await,
        }
    }

    /// auto 模式：对已配置上游逐个探测，全部不可达视为内网。
    async fn detect_auto_mode(&self, reasons: &mut Vec<String>) -> NetworkEnvironment {
        if !self.config.deployment.network_probe_enabled {
            reasons.push("auto 模式未启用网络探测，按未知内网安全策略处理".to_owned());
            return NetworkEnvironment::Unknown;
        }
        let targets = self.probe_targets().await;
        let mut configured = targets.len();
        if configured == 0 && self.additional_probe_urls().is_empty() {
            reasons.push("没有配置可探测上游，按未知内网安全策略处理".to_owned());
            return NetworkEnvironment::Unknown;
        }
        let mut reachable = 0;
        for url in self.additional_probe_urls() {
            configured += 1;
            if probe_url(&self.config, &url).await {
                reachable += 1;
                reasons.push(format!("探测可达: {url}"));
            } else {
                reasons.push(format!("探测不可达: {url}"));
            }
        }
        for (label, root, kind) in targets {
            if probe_upstream(&self.config, &root, kind).await {
                reachable += 1;
                reasons.push(format!("探测可达: {label}"));
            } else {
                reasons.push(format!("探测不可达: {label}"));
            }
        }
        if reachable == 0 {
            return NetworkEnvironment::Intranet;
        }
        if reachable == configured {
            return NetworkEnvironment::Internet;
        }
        NetworkEnvironment::Mixed
    }

    /// 额外探测目标：rustup 官方发布目录，用于识别可访问外网但镜像不可达的情形。
    fn additional_probe_urls(&self) -> Vec<String> {
        let url = self
            .config
            .rustup_release_sync
            .effective_official_releases_url()
            .trim()
            .to_owned();
        if url.is_empty() {
            Vec::new()
        } else {
            vec![url]
        }
    }

    /// 收集探测目标：优先取已启用的代理仓库端点，缺失时回退到配置里的默认上游。
    async fn probe_targets(&self) -> Vec<(String, String, ProxyEndpointKind)> {
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        if let Some(database) = self.database.as_ref() {
            let proxies = proxy_repository::Entity::find()
                .filter(proxy_repository::Column::Enabled.eq(true))
                .all(database)
                .await
                .unwrap_or_default();
            for proxy in proxies {
                let Ok(protocol) = ProxyProtocolType::from_code(proxy.protocol_type) else {
                    continue;
                };
                for kind in crate::proxy::support::endpoint_kinds(protocol) {
                    let Some(root) = crate::proxy::support::endpoint_upstream_root(&proxy, kind)
                    else {
                        continue;
                    };
                    let key = format!("{}|{}", kind.code(), root);
                    if !seen.insert(key) {
                        continue;
                    }
                    targets.push((format!("{} / {}", proxy.code, root), root, kind));
                }
            }
        }
        if targets.is_empty() {
            let fallbacks = [
                (
                    "application-cargo-index".to_owned(),
                    self.config.proxy.cargo.upstream_index.clone(),
                    ProxyEndpointKind::CargoIndex,
                ),
                (
                    "application-cargo-crates".to_owned(),
                    self.config.proxy.cargo.upstream_crates.clone(),
                    ProxyEndpointKind::CargoCrates,
                ),
                (
                    "application-rustup-dist".to_owned(),
                    self.config.proxy.rustup.dist_server.clone(),
                    ProxyEndpointKind::RustupDist,
                ),
                (
                    "application-rustup-update".to_owned(),
                    self.config.proxy.rustup.update_root.clone(),
                    ProxyEndpointKind::RustupUpdate,
                ),
            ];
            for (label, root, kind) in fallbacks {
                if let Some(root) = root.filter(|value| !value.trim().is_empty()) {
                    targets.push((label, root, kind));
                }
            }
        }
        targets
    }
}

/// 直传能力只在外网或混合环境允许。
fn environment_bound_allowed(environment: NetworkEnvironment, enabled: bool) -> bool {
    enabled
        && matches!(
            environment,
            NetworkEnvironment::Internet | NetworkEnvironment::Mixed
        )
}

/// 在线能力：显式内网、离线锁定与未知环境一律禁止。
fn online_allowed(mode: DeploymentMode, environment: NetworkEnvironment, enabled: bool) -> bool {
    enabled
        && mode != DeploymentMode::Intranet
        && !matches!(
            environment,
            NetworkEnvironment::LockedOffline | NetworkEnvironment::Unknown
        )
}

/// 探测单个完整 URL，2xx..4xx 视为可达。
async fn probe_url(config: &Config, url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(probe_timeout_ms(config)))
        .build()
    else {
        return false;
    };
    match client.head(url).send().await {
        Ok(response) => (200..500).contains(&response.status().as_u16()),
        Err(_) => false,
    }
}

/// 探测单个上游根地址，2xx..4xx 视为可达。
async fn probe_upstream(config: &Config, root: &str, kind: ProxyEndpointKind) -> bool {
    if ensure_capability_allowed(config, kind).is_err() {
        return false;
    }
    let relative = match kind {
        ProxyEndpointKind::CargoIndex => "config.json".to_owned(),
        ProxyEndpointKind::CargoCrates => cargo_crate_download_path(root, "cfg-if", "1.0.0"),
        ProxyEndpointKind::RustupDist => rustup_dist_path(root, "dist/channel-rust-stable.toml"),
        ProxyEndpointKind::RustupUpdate => "release-stable.toml".to_owned(),
    };
    let Ok(url) = build_upstream_uri(root, &relative) else {
        return false;
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(probe_timeout_ms(config)))
        .build()
    else {
        return false;
    };
    match client.head(&url).send().await {
        Ok(response) => (200..500).contains(&response.status().as_u16()),
        Err(_) => false,
    }
}

/// 单次探测超时：配置为正数时优先使用配置。
fn probe_timeout_ms(config: &Config) -> u64 {
    match config.deployment.probe_timeout_ms {
        0 => DEFAULT_PROBE_TIMEOUT_MS,
        value => value,
    }
}

/// 进程级探测结果缓存。
static PROBE_CACHE: OnceLock<Mutex<HashMap<String, NetworkEnvironmentView>>> = OnceLock::new();

/// 探测 single-flight 锁表。
static PROBE_FLIGHTS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

/// 读取仍在有效期内的缓存结果。
fn probe_cache_get(key: &str, ttl_ms: u64, now: DateTime<Utc>) -> Option<NetworkEnvironmentView> {
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let view = guard.get(key)?;
    let ttl = chrono::Duration::milliseconds(ttl_ms as i64);
    (view.detected_at + ttl > now).then(|| view.clone())
}

/// 写入缓存结果，必要时清理过期条目避免无界增长。
fn probe_cache_store(key: &str, view: &NetworkEnvironmentView, ttl_ms: u64) {
    let ttl = chrono::Duration::milliseconds(ttl_ms as i64);
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let now = Utc::now();
    if guard.len() >= PROBE_CACHE_MAX_KEYS {
        guard.retain(|_, cached| cached.detected_at + ttl > now);
    }
    guard.insert(key.to_owned(), view.clone());
}

/// 取同一键的 single-flight 锁。
fn probe_flight_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    let flights = PROBE_FLIGHTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = match flights.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    Arc::clone(
        guard
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}
