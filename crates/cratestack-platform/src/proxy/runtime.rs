//! 代理运行期共享状态（由 AppState 持有并注入各领域服务）。
//!
//! 过去这些对象以进程级 `OnceLock` 持有，存在两个问题：测试之间无法隔离，
//! 配置修改后无法重建。现在统一由 `ProxyRuntime` 实例承载，API 层把它挂到
//! `AppState` 并在构造领域服务时注入；单独构造领域服务时使用
//! `ProxyRuntime::from_config` 得到互相隔离的默认实例。
//!
//! `presets` 使用短临界区的 `RwLock` 包裹，启动期外部预设加载完成后可直接替换，
//! 无需重建已经持有 runtime 的服务或缓存。

use std::sync::{Arc, Mutex, RwLock};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;

use super::concurrency::{ActiveCachePaths, ProxyDownloadConcurrencyLimiter};
use super::endpoint::EffectiveProxyEndpoint;
use super::endpoint_plan::EndpointPlanCache;
use super::fetch::flight::FlightRegistry;
use super::http_client::HttpClientPool;
use super::preset::ProxyPresetRegistry;
use super::registrations::PendingRegistrations;
use super::revalidation::ProxyRevalidationQueue;
use super::support::DEFAULT_USER_AGENT;
use crate::environment::ProbeCache;

/// 代理运行期共享状态。
pub struct ProxyRuntime {
    presets: RwLock<Arc<ProxyPresetRegistry>>,
    limiter: Arc<ProxyDownloadConcurrencyLimiter>,
    endpoint_plans: Arc<EndpointPlanCache>,
    active_paths: Arc<ActiveCachePaths>,
    revalidation: Arc<ProxyRevalidationQueue>,
    pending_registrations: Arc<PendingRegistrations>,
    flights: Arc<FlightRegistry>,
    http_clients: HttpClientPool,
    probe_client: Mutex<Option<reqwest::Client>>,
    probe_cache: Arc<ProbeCache>,
}

impl std::fmt::Debug for ProxyRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyRuntime")
            .field("presets", &self.presets())
            .finish_non_exhaustive()
    }
}

impl ProxyRuntime {
    /// 按配置构造，使用内置上游预设。
    pub fn from_config(config: &Config) -> Arc<Self> {
        Self::with_presets(config, Arc::new(ProxyPresetRegistry::builtin()))
    }

    /// 按配置与指定上游预设构造。
    pub fn with_presets(config: &Config, presets: Arc<ProxyPresetRegistry>) -> Arc<Self> {
        Arc::new(Self {
            presets: RwLock::new(presets),
            limiter: Arc::new(ProxyDownloadConcurrencyLimiter::from_config(config)),
            endpoint_plans: Arc::new(EndpointPlanCache::new(
                config.proxy.fetch.endpoint_plan_cache_ttl_ms,
            )),
            active_paths: Arc::new(ActiveCachePaths::new()),
            revalidation: Arc::new(ProxyRevalidationQueue::from_config(config)),
            pending_registrations: PendingRegistrations::new(),
            flights: Arc::new(FlightRegistry::default()),
            http_clients: HttpClientPool::new(),
            probe_client: Mutex::new(None),
            probe_cache: Arc::new(ProbeCache::new()),
        })
    }

    /// 当前生效的上游预设注册表。
    pub fn presets(&self) -> Arc<ProxyPresetRegistry> {
        match self.presets.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// 替换上游预设注册表（启动期外部预设加载后调用）。
    pub fn set_presets(&self, presets: Arc<ProxyPresetRegistry>) {
        match self.presets.write() {
            Ok(mut guard) => *guard = presets,
            Err(poisoned) => *poisoned.into_inner() = presets,
        }
    }

    /// 下载并发限流器。
    pub fn limiter(&self) -> Arc<ProxyDownloadConcurrencyLimiter> {
        Arc::clone(&self.limiter)
    }

    /// 生效端点计划缓存。
    pub fn endpoint_plans(&self) -> Arc<EndpointPlanCache> {
        Arc::clone(&self.endpoint_plans)
    }

    /// 仓库、绑定或代理仓库配置变化后使端点计划缓存失效。
    pub fn invalidate_endpoint_plans(&self) {
        self.endpoint_plans.invalidate();
        self.probe_cache.invalidate();
    }

    /// 活跃缓存路径集合。
    pub fn active_paths(&self) -> Arc<ActiveCachePaths> {
        Arc::clone(&self.active_paths)
    }

    /// 后台重新验证队列。
    pub fn revalidation_queue(&self) -> Arc<ProxyRevalidationQueue> {
        Arc::clone(&self.revalidation)
    }

    /// 后台领域登记任务去重表。
    pub fn pending_registrations(&self) -> Arc<PendingRegistrations> {
        Arc::clone(&self.pending_registrations)
    }

    /// 单飞表（平台内部使用）。
    pub(crate) fn flights(&self) -> Arc<FlightRegistry> {
        Arc::clone(&self.flights)
    }

    /// 网络环境探测缓存（全进程共享，避免每个请求重复探测上游）。
    pub fn probe_cache(&self) -> Arc<ProbeCache> {
        Arc::clone(&self.probe_cache)
    }

    /// 取端点对应的共享 HTTP 客户端（不设总请求时长上限）。
    pub fn client(&self, endpoint: &EffectiveProxyEndpoint) -> Result<reqwest::Client, AppError> {
        self.http_clients.client(endpoint)
    }

    /// 取端点对应的共享 HTTP 客户端，并可选设置总请求时长上限。
    pub fn client_with_total_timeout(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        total_timeout_ms: Option<i32>,
    ) -> Result<reqwest::Client, AppError> {
        self.http_clients
            .client_with_total_timeout(endpoint, total_timeout_ms)
    }

    /// 构造探测器使用的共享客户端（独立于上游端点配置）。
    pub fn probe_client(&self) -> Result<reqwest::Client, AppError> {
        let mut guard = match self.probe_client.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(client) = guard.as_ref() {
            return Ok(client.clone());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|error| {
                AppError::with_message(ErrorCode::InternalError, "构造探测客户端失败")
                    .with_source(error)
            })?;
        *guard = Some(client.clone());
        Ok(client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtimes_are_isolated_and_presets_replaceable() {
        let config = cratestack_config::Config::default();
        let first = ProxyRuntime::from_config(&config);
        let second = ProxyRuntime::from_config(&config);
        assert!(!Arc::ptr_eq(&first.limiter(), &second.limiter()));

        let registry = Arc::new(ProxyPresetRegistry::builtin());
        first.set_presets(Arc::clone(&registry));
        assert!(Arc::ptr_eq(&registry, &first.presets()));
        assert!(!Arc::ptr_eq(&registry, &second.presets()));
    }
}
