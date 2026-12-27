//! 代理下载并发限流。
//!
//! 每个代理（按代理仓库 ID → 代理编码 → 上游地址依次取键）有可调整的并发上限，
//! 全进程再按 Cargo 与 rustup 两类能力各持有一个公平信号量。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};

use super::endpoint::EffectiveProxyEndpoint;
use super::model::ProxyProtocolType;

/// 单代理默认并发上限。
pub const DEFAULT_MAX_CONCURRENT_DOWNLOADS: usize = 64;

/// 进程级并发限流器。
pub struct ProxyDownloadConcurrencyLimiter {
    cargo: Arc<Semaphore>,
    rustup: Arc<Semaphore>,
    limits: Mutex<HashMap<String, Arc<ProxyDownloadConcurrencyLimit>>>,
}

impl std::fmt::Debug for ProxyDownloadConcurrencyLimiter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyDownloadConcurrencyLimiter")
            .field("cargo", &self.cargo.available_permits())
            .field("rustup", &self.rustup.available_permits())
            .finish_non_exhaustive()
    }
}

impl ProxyDownloadConcurrencyLimiter {
    /// 构造限流器。
    pub fn new(cargo: u32, rustup: u32) -> Self {
        Self {
            cargo: Arc::new(Semaphore::new(
                usize::try_from(cargo.max(1)).unwrap_or(usize::MAX),
            )),
            rustup: Arc::new(Semaphore::new(
                usize::try_from(rustup.max(1)).unwrap_or(usize::MAX),
            )),
            limits: Mutex::new(HashMap::new()),
        }
    }

    /// 按配置构造限流器。
    pub fn from_config(config: &Config) -> Self {
        let concurrency = &config.proxy.concurrency;
        Self::new(
            concurrency.effective_cargo(),
            concurrency.effective_rustup(),
        )
    }

    /// 申请一次下载名额，成功返回 Drop 时自动释放的许可。
    ///
    /// 先申请全局能力信号量，再申请单个代理的并发名额：全局名额紧张时不会预占
    /// 单代理名额，避免「握着单代理名额等全局」把其它代理的可用名额占住。
    /// 任一阶段被取消时，已申请的全局许可随 future 释放。
    pub async fn acquire(
        &self,
        endpoint: &EffectiveProxyEndpoint,
    ) -> Result<ProxyDownloadPermit, AppError> {
        let semaphore = self.semaphore(endpoint.protocol());
        let global = semaphore.acquire_owned().await.map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportDownloadFailed,
                "等待代理下载并发名额时被中断",
            )
            .with_source(error)
        })?;
        let key = endpoint_key(endpoint);
        let limit = self.limit(&key);
        limit.acquire(endpoint_max_concurrency(endpoint)).await;
        Ok(ProxyDownloadPermit {
            limit,
            _global: global,
        })
    }

    /// 指定代理键当前占用的名额数。
    pub fn active_requests(&self, key: &str) -> usize {
        self.limits
            .lock()
            .map(|limits| {
                limits
                    .get(key)
                    .map(|limit| limit.active_requests())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn limit(&self, key: &str) -> Arc<ProxyDownloadConcurrencyLimit> {
        let mut limits = match self.limits.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        limits
            .entry(key.to_owned())
            .or_insert_with(|| {
                Arc::new(ProxyDownloadConcurrencyLimit::new(
                    DEFAULT_MAX_CONCURRENT_DOWNLOADS,
                ))
            })
            .clone()
    }

    fn semaphore(&self, protocol: ProxyProtocolType) -> Arc<Semaphore> {
        match protocol {
            ProxyProtocolType::Rustup => Arc::clone(&self.rustup),
            ProxyProtocolType::Cargo => Arc::clone(&self.cargo),
        }
    }
}

/// 端点键：优先代理仓库 ID，其次代理编码，最后上游地址。
pub fn endpoint_key(endpoint: &EffectiveProxyEndpoint) -> String {
    if let Some(id) = endpoint.proxy_repository_id {
        return format!("id:{id}");
    }
    if let Some(code) = endpoint
        .proxy_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return format!("code:{code}");
    }
    format!("upstream:{}", endpoint.root().unwrap_or_default())
}

fn endpoint_max_concurrency(endpoint: &EffectiveProxyEndpoint) -> usize {
    match endpoint.max_concurrent_downloads {
        Some(value) if value > 0 => {
            usize::try_from(value).unwrap_or(DEFAULT_MAX_CONCURRENT_DOWNLOADS)
        }
        _ => DEFAULT_MAX_CONCURRENT_DOWNLOADS,
    }
}

/// 进程内正在下载的缓存路径集合。
///
/// 清理任务据此跳过正在写入的
/// 缓存文件，避免删掉即将被回源结果替换的中间文件。
#[derive(Debug, Default)]
pub struct ActiveCachePaths {
    inner: Mutex<std::collections::HashSet<String>>,
}

impl ActiveCachePaths {
    /// 构造空集合。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一个活跃路径，返回的守卫在 Drop 时移除。
    pub fn insert(self: &Arc<Self>, key: &str) -> ActiveCachePathGuard {
        let normalized = super::cache::normalize_path_key(key).unwrap_or_default();
        if !normalized.is_empty() {
            self.lock().insert(normalized.clone());
        }
        ActiveCachePathGuard {
            owner: Arc::clone(self),
            key: normalized,
        }
    }

    /// 按缓存键移除登记。
    pub fn remove(&self, key: &str) {
        let normalized = super::cache::normalize_path_key(key).unwrap_or_default();
        if normalized.is_empty() {
            return;
        }
        self.lock().remove(&normalized);
    }

    /// 判断该相对路径是否正在下载。
    pub fn contains(&self, key: &str) -> bool {
        super::cache::normalize_path_key(key)
            .is_ok_and(|normalized| self.lock().contains(&normalized))
    }

    /// 当前登记数量。
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// 是否没有活跃下载。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<String>> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 活跃路径守卫。
#[derive(Debug)]
pub struct ActiveCachePathGuard {
    owner: Arc<ActiveCachePaths>,
    key: String,
}

impl Drop for ActiveCachePathGuard {
    fn drop(&mut self) {
        if self.key.is_empty() {
            return;
        }
        self.owner.lock().remove(&self.key);
    }
}

/// 一次下载占用的名额，释放由 Drop 完成。
pub struct ProxyDownloadPermit {
    limit: Arc<ProxyDownloadConcurrencyLimit>,
    _global: OwnedSemaphorePermit,
}

impl Drop for ProxyDownloadPermit {
    fn drop(&mut self) {
        self.limit.release();
    }
}

/// 单个代理的可调整并发上限。
struct ProxyDownloadConcurrencyLimit {
    state: Mutex<LimitState>,
    notify: Notify,
}

struct LimitState {
    active: usize,
    max: usize,
}

impl ProxyDownloadConcurrencyLimit {
    fn new(max: usize) -> Self {
        Self {
            state: Mutex::new(LimitState {
                active: 0,
                max: max.max(1),
            }),
            notify: Notify::new(),
        }
    }

    fn active_requests(&self) -> usize {
        self.lock_state().active
    }

    /// 申请名额：每次调用都用最新上限覆盖旧值。
    ///
    /// 先在锁外注册通知再取锁检查，保证不会漏掉并发释放；临界区只在取值期间存在，
    /// 不跨 `.await`。
    async fn acquire(&self, max: usize) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self.lock_state();
                state.max = max.max(1);
                if state.active < state.max {
                    state.active += 1;
                    return;
                }
            }
            notified.await;
        }
    }

    fn release(&self) {
        {
            let mut state = self.lock_state();
            if state.active > 0 {
                state.active -= 1;
            }
        }
        self.notify.notify_waiters();
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, LimitState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::proxy::model::ProxyEndpointKind;

    fn endpoint(max: Option<i32>) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            repository_code: "hosted".to_owned(),
            proxy_repository_id: Some(7),
            proxy_code: Some("crates-io".to_owned()),
            endpoint_kind: ProxyEndpointKind::CargoCrates.code(),
            upstream_root: Some("https://example.com/api/v1/crates".to_owned()),
            max_concurrent_downloads: max,
            ..Default::default()
        }
    }

    #[test]
    fn endpoint_key_prefers_repository_id() {
        assert_eq!(endpoint_key(&endpoint(None)), "id:7");
        let mut row = endpoint(None);
        row.proxy_repository_id = None;
        assert_eq!(endpoint_key(&row), "code:crates-io");
        row.proxy_code = Some("  ".to_owned());
        assert_eq!(
            endpoint_key(&row),
            "upstream:https://example.com/api/v1/crates"
        );
    }

    #[tokio::test]
    async fn limiter_blocks_until_permit_released() {
        let limiter = ProxyDownloadConcurrencyLimiter::new(4, 4);
        let endpoint = endpoint(Some(1));
        let key = endpoint_key(&endpoint);
        let first = limiter.acquire(&endpoint).await.expect("first permit");
        assert_eq!(limiter.active_requests(&key), 1);
        let waiting =
            tokio::time::timeout(Duration::from_millis(80), limiter.acquire(&endpoint)).await;
        assert!(waiting.is_err(), "第二个名额必须等待");
        drop(first);
        let second = tokio::time::timeout(Duration::from_millis(500), limiter.acquire(&endpoint))
            .await
            .expect("释放后应立刻拿到名额")
            .expect("acquire");
        assert_eq!(limiter.active_requests(&key), 1);
        drop(second);
        assert_eq!(limiter.active_requests(&key), 0);
    }

    #[tokio::test]
    async fn global_limit_does_not_hold_per_proxy_permit_while_waiting() {
        let limiter = ProxyDownloadConcurrencyLimiter::new(1, 4);
        let endpoint = endpoint(Some(4));
        let key = endpoint_key(&endpoint);
        let first = limiter.acquire(&endpoint).await.expect("first permit");
        assert_eq!(limiter.active_requests(&key), 1);
        let waiting =
            tokio::time::timeout(Duration::from_millis(80), limiter.acquire(&endpoint)).await;
        assert!(waiting.is_err(), "全局名额耗尽时必须等待");
        assert_eq!(
            limiter.active_requests(&key),
            1,
            "等待全局名额时不得预占单代理名额"
        );
        drop(first);
        let second = tokio::time::timeout(Duration::from_millis(500), limiter.acquire(&endpoint))
            .await
            .expect("释放全局名额后应立刻拿到名额")
            .expect("acquire");
        assert_eq!(limiter.active_requests(&key), 1);
        drop(second);
        assert_eq!(limiter.active_requests(&key), 0);
    }

    #[test]
    fn active_paths_track_insert_and_drop() {
        let active = Arc::new(ActiveCachePaths::new());
        assert!(!active.contains("cargo/proxy-cache/hosted/a/1.crate"));
        let guard = active.insert("./cargo//proxy-cache/hosted/a/1.crate");
        assert!(active.contains("cargo/proxy-cache/hosted/a/1.crate"));
        assert_eq!(active.len(), 1);
        drop(guard);
        assert!(!active.contains("cargo/proxy-cache/hosted/a/1.crate"));
        assert!(active.is_empty());
    }

    #[test]
    fn global_limit_uses_capability_semaphores() {
        let config = cratestack_config::Config::default();
        let runtime = super::super::runtime::ProxyRuntime::from_config(&config);
        let limiter = runtime.limiter();
        assert!(limiter.cargo.available_permits() >= 1);
        assert!(limiter.rustup.available_permits() >= 1);
        assert!(
            Arc::ptr_eq(&limiter, &runtime.limiter()),
            "同一运行期内限流器必须只有一个实例"
        );
    }
}
