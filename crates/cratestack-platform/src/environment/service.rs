//! 网络环境探测与部署能力判定服务。

use std::collections::HashSet;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{Config, DeploymentMode};
use cratestack_infra::entity::proxy_repository;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;

use crate::proxy::support::{
    build_upstream_uri, cargo_crate_download_path, ensure_capability_allowed, rustup_dist_path,
};
use crate::proxy::{ProxyEndpointKind, ProxyProtocolSet};

use super::cache::ProbeCache;

/// 探测单个上游的兜底超时，配置未给出正数时使用，单位毫秒。
const DEFAULT_PROBE_TIMEOUT_MS: u64 = 5_000;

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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

/// 后台刷新登记的 RAII 守卫。
///
/// `Drop` 时注销 `ProbeCache` 中的刷新标记，保证刷新任务无论正常结束、
/// 提前返回、被取消还是 panic 都不会让该键永久停在「刷新在途」状态。
struct RefreshGuard {
    cache: Arc<ProbeCache>,
    key: String,
}

impl RefreshGuard {
    /// 尝试登记刷新；同一键已有刷新在途时返回 `None`。
    fn acquire(cache: Arc<ProbeCache>, key: String) -> Option<Self> {
        if !cache.mark_refresh(&key) {
            return None;
        }
        Some(Self { cache, key })
    }
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        self.cache.unmark_refresh(&self.key);
    }
}

/// 网络环境与部署能力服务。
#[derive(Debug, Clone)]
pub struct EnvironmentService {
    config: Config,
    database: Option<DatabaseConnection>,
    probe_cache: Arc<ProbeCache>,
    clock: Clock,
}

impl EnvironmentService {
    /// 仅依赖配置构造，不参与上游探测。
    pub fn new(config: Config) -> Self {
        Self::assemble(config, None)
    }

    /// 携带数据库连接构造，auto 模式会探测已配置的上游。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Self {
        Self::assemble(config, Some(database))
    }

    /// 唯一构造入口：默认使用独立探测缓存，共享实例由调用方通过
    /// [`Self::with_probe_cache`] 注入（API 层由 `ProxyRuntime` 持有）。
    fn assemble(config: Config, database: Option<DatabaseConnection>) -> Self {
        Self {
            config,
            database,
            probe_cache: Arc::new(ProbeCache::new()),
            clock: Clock::system(),
        }
    }

    /// 换用指定的探测缓存，用于跨请求共享或测试隔离。
    pub fn with_probe_cache(mut self, probe_cache: Arc<ProbeCache>) -> Self {
        self.probe_cache = probe_cache;
        self
    }

    /// 换用指定的时间源，供测试控制缓存 TTL 与探测时间。
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 计算当前网络环境与能力开关。
    ///
    /// 结果按配置指纹在进程内缓存 `deployment.probe_cache_ttl_ms`，并发调用按同一键
    /// single-flight，避免上游探测风暴。TTL 为 0 时每次实时探测。
    ///
    /// 缓存过期后优先返回上一轮结果，同时在后台刷新（stale-while-revalidate），
    /// 只有进程内没有任何历史结果时才同步探测。这样 TTL 边界不会把上游探测的
    /// 最坏耗时压到首个读取方身上。
    pub async fn current_environment(&self) -> NetworkEnvironmentView {
        let ttl_ms = self.config.deployment.probe_cache_ttl_ms;
        if ttl_ms == 0 {
            return self.detect().await;
        }
        let key = self.probe_cache_key();
        let now = self.clock.now();
        if let Some(view) = self.probe_cache.get(&key, ttl_ms, now) {
            return view;
        }
        match self.probe_cache.any(&key) {
            // 过期但仍有历史值：先返回旧值，把探测交给后台，避免读路径等待上游。
            Some(view) => {
                self.spawn_revalidate(key.clone(), ttl_ms);
                view
            }
            // 进程内首次判定：只能同步探测，结果同时供并发调用共享。
            None => self.detect_and_store(&key, ttl_ms).await,
        }
    }

    /// 启动预热：立即执行一次探测并写入缓存，供后续读取直接命中。
    ///
    /// 由进程启动时的后台任务调用，让 TTL 起点落在无人等待的时刻，
    /// 首个访问首页的请求不必承担上游探测耗时。
    pub async fn warm_up(&self) -> NetworkEnvironmentView {
        let ttl_ms = self.config.deployment.probe_cache_ttl_ms;
        if ttl_ms == 0 {
            return self.detect().await;
        }
        let key = self.probe_cache_key();
        self.detect_and_store(&key, ttl_ms).await
    }

    /// 同步探测并在 single-flight 保护下写缓存。
    ///
    /// 拿到锁后二次读缓存，避免并发调用重复探测；被调用方已经返回过期结果时，
    /// 这里的探测只服务「进程启动后首个读取方」。
    async fn detect_and_store(&self, key: &str, ttl_ms: u64) -> NetworkEnvironmentView {
        let flight = self.probe_cache.flight(key);
        let guard = flight.lock().await;
        let now = self.clock.now();
        if let Some(view) = self.probe_cache.get(key, ttl_ms, now) {
            return view;
        }
        let view = self.detect().await;
        self.probe_cache.store(key, &view, ttl_ms, self.clock.now());
        drop(guard);
        view
    }

    /// 在后台刷新过期缓存；同一键已有刷新在途时直接跳过。
    fn spawn_revalidate(&self, key: String, ttl_ms: u64) {
        let now = self.clock.now();
        if self.probe_cache.get(&key, ttl_ms, now).is_some() {
            return;
        }
        let Some(refresh_guard) = RefreshGuard::acquire(Arc::clone(&self.probe_cache), key.clone())
        else {
            return;
        };
        let service = self.clone();
        let cache = Arc::clone(&self.probe_cache);
        tokio::spawn(async move {
            // 守卫移入任务：正常结束、提前返回、任务被取消或 panic 时都会注销刷新标记。
            let _refresh_guard = refresh_guard;
            let flight = cache.flight(&key);
            let guard = flight.lock().await;
            if cache.get(&key, ttl_ms, service.clock.now()).is_none() {
                let view = service.detect().await;
                cache.store(&key, &view, ttl_ms, service.clock.now());
            }
            drop(guard);
        });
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
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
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
            self.config
                .rustup_release_sync
                .effective_official_releases_url()
                .trim(),
            self.probe_cache.generation(),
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
            detected_at: self.clock.now(),
            reasons,
        }
    }

    /// 校验是否允许直传单个制品文件。
    pub async fn require_direct_upload_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.direct_upload_allowed {
            return Err(AppError::with_message(
                ErrorCode::DefaultProxyBindingDeleteDenied,
                "当前部署模式禁止直传单个制品文件，请使用离线包导入",
            ));
        }
        Ok(())
    }

    /// 校验是否允许在线 rustup 同步或下载。
    pub async fn require_online_rustup_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.online_rustup_allowed {
            return Err(AppError::with_message(
                ErrorCode::DefaultProxyBindingDeleteDenied,
                "当前部署模式禁止在线 rustup 同步或下载，请通过离线包导入",
            ));
        }
        Ok(())
    }

    /// 校验是否允许代理回源拉取缺失缓存。
    pub async fn require_cargo_proxy_fetch_allowed(&self) -> Result<(), AppError> {
        if !self.current_environment().await.cargo_proxy_fetch_allowed {
            return Err(AppError::with_message(
                ErrorCode::DefaultProxyBindingDeleteDenied,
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
            _ => {
                reasons.push("未知部署模式，按内网安全策略处理".to_owned());
                NetworkEnvironment::Intranet
            }
        }
    }

    /// auto 模式：并发探测全部目标，全部不可达视为内网。
    ///
    /// 目标之间没有依赖，并发执行把最坏耗时从「目标数 × 单次超时」压到「单次超时」；
    /// 理由列表仍按配置顺序输出，保证响应可比对。
    async fn detect_auto_mode(&self, reasons: &mut Vec<String>) -> NetworkEnvironment {
        if !self.config.deployment.network_probe_enabled {
            reasons.push("auto 模式未启用网络探测，按未知内网安全策略处理".to_owned());
            return NetworkEnvironment::Unknown;
        }
        // 先解析出全部探测目标：None 表示受部署能力约束或地址非法，直接判定不可达。
        let mut probes: Vec<(String, Option<String>)> = Vec::new();
        for url in self.additional_probe_urls() {
            probes.push((url.clone(), Some(url)));
        }
        let targets = match self.probe_targets().await {
            Ok(targets) => targets,
            Err(error) => {
                tracing::warn!(error = %error, "读取启用的代理仓库探测目标失败，按未知环境处理");
                reasons.push("读取代理仓库探测目标失败，按未知内网安全策略处理".to_owned());
                return NetworkEnvironment::Unknown;
            }
        };
        for (label, root, kind) in targets {
            if ensure_capability_allowed(&self.config, kind).is_err() {
                probes.push((label, None));
                continue;
            }
            let url = build_upstream_uri(&root, &probe_relative_path(&root, kind)).ok();
            probes.push((label, url));
        }
        let configured = probes.len();
        if configured == 0 {
            reasons.push("没有配置可探测上游，按未知内网安全策略处理".to_owned());
            return NetworkEnvironment::Unknown;
        }
        // 所有目标共用一个客户端：探测之间无状态依赖，共用可省掉重复的 TLS 初始化。
        let client = probe_client(&self.config);
        let outcomes = futures_util::future::join_all(probes.iter().map(|(_, url)| {
            // Client 内部是 Arc，clone 只是引用计数；url 需要 move 进 future 才能并发持有。
            let client = client.clone();
            let url = url.clone();
            async move {
                match (url, client) {
                    (Some(url), Some(client)) => probe_head(&client, &url).await,
                    _ => false,
                }
            }
        }))
        .await;
        let mut reachable = 0;
        for ((label, _), ok) in probes.iter().zip(outcomes) {
            if ok {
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
    async fn probe_targets(
        &self,
    ) -> Result<Vec<(String, String, ProxyEndpointKind)>, sea_orm::DbErr> {
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        if let Some(database) = self.database.as_ref() {
            let proxies = proxy_repository::Entity::find()
                .filter(proxy_repository::Column::Enabled.eq(true))
                .all(database)
                .await?;
            for proxy in proxies {
                let protocols = ProxyProtocolSet::parse(&proxy.protocol_types);
                let kinds = protocols
                    .protocols()
                    .into_iter()
                    .flat_map(crate::proxy::support::endpoint_kinds);
                for kind in kinds {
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
        Ok(targets)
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

/// 探测上游端点时使用的相对路径。
///
/// 路径规整依赖上游根地址的形态（例如以 `/api/v1/crates` 结尾时走 `download` 路径），
/// 因此必须传入真实根地址而不是空串。
fn probe_relative_path(root: &str, kind: ProxyEndpointKind) -> String {
    match kind {
        ProxyEndpointKind::CargoIndex => "config.json".to_owned(),
        ProxyEndpointKind::CargoCrates => cargo_crate_download_path(root, "cfg-if", "1.0.0"),
        ProxyEndpointKind::RustupDist => rustup_dist_path(root, "dist/channel-rust-stable.toml"),
        ProxyEndpointKind::RustupUpdate => "release-stable.toml".to_owned(),
    }
}

/// 构造探测专用客户端，单次请求超时取 `deployment.probe_timeout_ms`。
///
/// 一轮判定内所有目标共用同一个客户端：目标之间并发执行，单个目标不可达不会拖慢
/// 其余目标，而共用客户端省掉了每个目标一次的 TLS 初始化开销。
fn probe_client(config: &Config) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(probe_timeout_ms(config)))
        .build()
        .ok()
}

/// 探测单个完整 URL，2xx..4xx 视为可达。
async fn probe_head(client: &reqwest::Client, url: &str) -> bool {
    match client.head(url).send().await {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 守卫持有期间重复登记应被拒绝，守卫 Drop 后应可重新登记。
    #[test]
    fn refresh_guard_unmarks_on_drop() {
        let cache = Arc::new(ProbeCache::new());
        let guard = RefreshGuard::acquire(Arc::clone(&cache), "k".to_owned());
        assert!(guard.is_some(), "首次登记应成功");
        assert!(
            !cache.mark_refresh("k"),
            "守卫持有期间同一键的第二次登记应返回 false"
        );
        // mark_refresh 返回 false 没有插入新标记，refreshing 中只有守卫持有的那一条。
        drop(guard);
        assert!(cache.mark_refresh("k"), "守卫 Drop 后应允许重新登记");
        cache.unmark_refresh("k");
    }

    /// 同一键已有刷新在途时 acquire 返回 None 且不破坏既有标记。
    #[test]
    fn refresh_guard_acquire_returns_none_when_already_refreshing() {
        let cache = Arc::new(ProbeCache::new());
        assert!(cache.mark_refresh("k"));
        let guard = RefreshGuard::acquire(Arc::clone(&cache), "k".to_owned());
        assert!(guard.is_none(), "已登记刷新时 acquire 应返回 None");
        assert!(!cache.mark_refresh("k"), "既有标记应保持");
        cache.unmark_refresh("k");
        assert!(cache.mark_refresh("k"), "注销后应可重新登记");
        cache.unmark_refresh("k");
    }

    /// 守卫随异步任务被取消（future 被 drop）时也应清理刷新标记。
    #[tokio::test]
    async fn refresh_guard_unmarks_when_task_is_cancelled() {
        let cache = Arc::new(ProbeCache::new());
        let guard = RefreshGuard::acquire(Arc::clone(&cache), "k".to_owned());
        assert!(guard.is_some());
        let cache_clone = Arc::clone(&cache);
        let handle = tokio::spawn(async move {
            let _guard = guard;
            // 模拟长时间探测，让任务被取消而不是正常跑完。
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        handle.abort();
        let _ = handle.await;
        assert!(
            cache_clone.mark_refresh("k"),
            "任务被取消后守卫应已注销刷新标记"
        );
        cache.unmark_refresh("k");
    }
}
