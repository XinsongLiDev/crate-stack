//! 代理下载并发限流。
//!
//! 每个代理端点（按协议类型、端点类型与上游根隔离）有可调整的并发上限，
//! 全进程再按 Cargo 与 rustup 两类能力各持有一个公平信号量。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError};

use super::endpoint::EffectiveProxyEndpoint;
use super::model::ProxyProtocolType;

/// 单代理默认并发上限。
pub const DEFAULT_MAX_CONCURRENT_DOWNLOADS: usize = 64;

/// 进程级并发限流器。
pub struct ProxyDownloadConcurrencyLimiter {
    cargo: Arc<Semaphore>,
    rustup: Arc<Semaphore>,
    limits: Mutex<HashMap<String, Arc<ProxyDownloadConcurrencyLimit>>>,
    acquire_timeout: Duration,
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
    /// 构造限流器，等待名额默认 30 秒超时。
    pub fn new(cargo: u32, rustup: u32) -> Self {
        Self::with_acquire_timeout(cargo, rustup, Duration::from_secs(30))
    }

    /// 构造限流器并指定等待名额的超时。
    pub fn with_acquire_timeout(cargo: u32, rustup: u32, acquire_timeout: Duration) -> Self {
        Self {
            cargo: Arc::new(Semaphore::new(
                usize::try_from(cargo.max(1)).unwrap_or(usize::MAX),
            )),
            rustup: Arc::new(Semaphore::new(
                usize::try_from(rustup.max(1)).unwrap_or(usize::MAX),
            )),
            limits: Mutex::new(HashMap::new()),
            acquire_timeout,
        }
    }

    /// 按配置构造限流器。
    pub fn from_config(config: &Config) -> Self {
        let concurrency = &config.proxy.concurrency;
        Self::with_acquire_timeout(
            concurrency.effective_cargo(),
            concurrency.effective_rustup(),
            concurrency.effective_acquire_timeout(),
        )
    }

    /// 申请一次下载名额，成功返回 Drop 时自动释放的许可。
    ///
    /// 申请时不在等待任一名额的同时持有另一个名额：拿到全局名额后若单端点已满，
    /// 先释放全局名额再等待单端点名额；单端点名额到手后若全局已满，先释放单端点
    /// 名额再等待全局名额。取消时也不会残留许可。整个等待过程超过
    /// `acquire_timeout` 时返回 `40801`，不会泄漏任何名额。
    pub async fn acquire(
        &self,
        endpoint: &EffectiveProxyEndpoint,
    ) -> Result<ProxyDownloadPermit, AppError> {
        match tokio::time::timeout(self.acquire_timeout, self.acquire_inner(endpoint)).await {
            Ok(result) => result,
            Err(_) => Err(AppError::with_message(
                ErrorCode::RequestTimeout,
                "等待代理下载并发名额超时",
            )),
        }
    }

    async fn acquire_inner(
        &self,
        endpoint: &EffectiveProxyEndpoint,
    ) -> Result<ProxyDownloadPermit, AppError> {
        let semaphore = self.semaphore(endpoint.protocol());
        let key = limiter_key(endpoint);
        let limit = self.limit(&key);
        let max = endpoint_max_concurrency(endpoint);
        loop {
            let global = match semaphore.clone().try_acquire_owned() {
                Ok(permit) => permit,
                Err(TryAcquireError::NoPermits) => semaphore
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(acquire_interrupted)?,
                Err(TryAcquireError::Closed) => return Err(acquire_interrupted_closed()),
            };
            if limit.try_acquire(max) {
                return Ok(ProxyDownloadPermit {
                    limit,
                    _global: global,
                });
            }
            // 单端点已满：释放刚取得的名额，等待单端点名额时不占用全局名额。
            drop(global);
            limit.acquire(max).await;
            match semaphore.clone().try_acquire_owned() {
                Ok(global) => {
                    return Ok(ProxyDownloadPermit {
                        limit,
                        _global: global,
                    });
                }
                Err(_) => {
                    // 全局名额也被占满：先归还单端点名额，再等待全局名额后重试。
                    limit.release();
                    // 不在这里额外等待一次全局名额：回到循环开头重新申请，避免醒来后
                    // 抢占已被其他请求拿到的名额或重复持有单端点名额。
                }
            }
        }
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

/// 健康、熔断与 404 负缓存键：在同一代理基础上再按端点类型与上游根隔离，
/// 避免同一镜像的 Cargo 索引、crate 下载与 rustup 通道共享失败计数。
pub fn health_key(endpoint: &EffectiveProxyEndpoint) -> String {
    format!(
        "{}|kind={}|root={}",
        endpoint_key(endpoint),
        endpoint.endpoint_kind,
        endpoint.root().unwrap_or_default()
    )
}

/// 并发限流键：按协议类型、端点类型与上游根隔离单端点名额。
pub fn limiter_key(endpoint: &EffectiveProxyEndpoint) -> String {
    format!(
        "{}|protocol={}|kind={}|root={}",
        endpoint_key(endpoint),
        endpoint.protocol().code(),
        endpoint.endpoint_kind,
        endpoint.root().unwrap_or_default()
    )
}

fn acquire_interrupted(error: tokio::sync::AcquireError) -> AppError {
    AppError::with_message(
        ErrorCode::CargoExportDownloadFailed,
        "等待代理下载并发名额时被中断",
    )
    .with_source(error)
}

fn acquire_interrupted_closed() -> AppError {
    AppError::with_message(
        ErrorCode::CargoExportDownloadFailed,
        "等待代理下载并发名额时被中断",
    )
}

fn endpoint_max_concurrency(endpoint: &EffectiveProxyEndpoint) -> usize {
    match endpoint.max_concurrent_downloads {
        Some(value) if value > 0 => {
            usize::try_from(value).unwrap_or(DEFAULT_MAX_CONCURRENT_DOWNLOADS)
        }
        _ => DEFAULT_MAX_CONCURRENT_DOWNLOADS,
    }
}

/// 进程内正在下载与正在清理的缓存路径。
///
/// 清理任务在删除文件前先取得路径的独占删除权，下载端登记活跃路径时若遇到
/// 正在删除的同路径会等待其结束，避免删掉刚回源落盘的新文件或写到已删除路径。
#[derive(Debug, Default)]
pub struct ActiveCachePaths {
    /// 活跃下载与删除中的路径状态。
    inner: Mutex<ActiveCacheState>,
    /// 删除权释放时唤醒等待登记的下载。
    notify: Notify,
}

#[derive(Debug, Default)]
struct ActiveCacheState {
    /// 每个规范化路径当前持有守卫的数量；同一路径的并发下载不会互相清除保护。
    active: HashMap<String, usize>,
    /// 正在被清理删除的路径。
    deleting: HashSet<String>,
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
            *self.lock().active.entry(normalized.clone()).or_insert(0) += 1;
        }
        ActiveCachePathGuard {
            owner: Arc::clone(self),
            key: normalized,
        }
    }

    /// 登记一个活跃路径；若同路径正在被清理删除则等待删除结束。
    pub async fn mark_active(self: &Arc<Self>, key: &str) -> ActiveCachePathGuard {
        let normalized = super::cache::normalize_path_key(key).unwrap_or_default();
        if normalized.is_empty() {
            return ActiveCachePathGuard {
                owner: Arc::clone(self),
                key: normalized,
            };
        }
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self.lock();
                if !state.deleting.contains(&normalized) {
                    *state.active.entry(normalized.clone()).or_insert(0) += 1;
                    return ActiveCachePathGuard {
                        owner: Arc::clone(self),
                        key: normalized,
                    };
                }
            }
            notified.await;
        }
    }

    /// 尝试取得路径的独占删除权；已有活跃下载或另一清理任务时返回 None。
    pub fn try_claim_deletion(self: &Arc<Self>, key: &str) -> Option<ActiveCacheDeletionGuard> {
        let normalized = super::cache::normalize_path_key(key).ok()?;
        if normalized.is_empty() {
            return None;
        }
        let mut state = self.lock();
        if state.active.contains_key(&normalized) || !state.deleting.insert(normalized.clone()) {
            return None;
        }
        Some(ActiveCacheDeletionGuard {
            owner: Arc::clone(self),
            key: normalized,
        })
    }

    /// 按缓存键移除一份登记。
    pub fn remove(&self, key: &str) {
        let normalized = super::cache::normalize_path_key(key).unwrap_or_default();
        if normalized.is_empty() {
            return;
        }
        self.release(&normalized);
    }

    /// 判断该相对路径是否正在下载。
    pub fn contains(&self, key: &str) -> bool {
        super::cache::normalize_path_key(key)
            .is_ok_and(|normalized| self.lock().active.contains_key(&normalized))
    }

    /// 当前登记数量（按路径去重）。
    pub fn len(&self) -> usize {
        self.lock().active.len()
    }

    fn release(&self, normalized: &str) {
        let mut guard = self.lock();
        if let Some(count) = guard.active.get_mut(normalized) {
            *count -= 1;
            if *count == 0 {
                guard.active.remove(normalized);
            }
        }
    }

    /// 是否没有活跃下载。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ActiveCacheState> {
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
        self.owner.release(&self.key);
    }
}

/// 清理任务的路径独占删除权，Drop 时释放并唤醒等待登记的下载。
#[derive(Debug)]
pub struct ActiveCacheDeletionGuard {
    owner: Arc<ActiveCachePaths>,
    key: String,
}

impl Drop for ActiveCacheDeletionGuard {
    fn drop(&mut self) {
        {
            let mut state = self.owner.lock();
            state.deleting.remove(&self.key);
        }
        self.owner.notify.notify_waiters();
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

    /// 非阻塞尝试占用名额，成功返回 true。
    fn try_acquire(&self, max: usize) -> bool {
        let mut state = self.lock_state();
        state.max = max.max(1);
        if state.active < state.max {
            state.active += 1;
            true
        } else {
            false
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
        let key = limiter_key(&endpoint);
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
        let key = limiter_key(&endpoint);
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

    #[tokio::test]
    async fn waiting_per_endpoint_limit_does_not_hold_global_permit() {
        let limiter = ProxyDownloadConcurrencyLimiter::new(2, 4);
        let first_endpoint = endpoint(Some(1));
        let other_endpoint = EffectiveProxyEndpoint {
            upstream_root: Some("https://other.example/api/v1/crates".to_owned()),
            max_concurrent_downloads: Some(1),
            ..endpoint(Some(1))
        };
        let first = limiter
            .acquire(&first_endpoint)
            .await
            .expect("first permit");
        let waiting_limiter = &limiter;
        let waiting_endpoint = first_endpoint.clone();
        let waiting = async move { waiting_limiter.acquire(&waiting_endpoint).await };
        let mut waiting = Box::pin(waiting);
        assert!(
            tokio::time::timeout(Duration::from_millis(80), waiting.as_mut())
                .await
                .is_err(),
            "单端点名额耗尽时必须等待"
        );
        assert_eq!(
            limiter.cargo.available_permits(),
            1,
            "等待单端点名额时不得占用全局名额"
        );
        let other =
            tokio::time::timeout(Duration::from_millis(200), limiter.acquire(&other_endpoint))
                .await
                .expect("等待单端点时全局名额仍可用")
                .expect("acquire other");
        drop(first);
        let second = tokio::time::timeout(Duration::from_millis(500), waiting.as_mut())
            .await
            .expect("释放后应拿到名额")
            .expect("acquire waiting");
        drop(second);
        drop(other);
    }

    #[test]
    fn health_and_limiter_keys_isolate_kind_and_root() {
        let index = EffectiveProxyEndpoint {
            endpoint_kind: ProxyEndpointKind::CargoIndex.code(),
            ..endpoint(None)
        };
        let crate_endpoint = endpoint(None);
        let other_root = EffectiveProxyEndpoint {
            upstream_root: Some("https://other.example/api/v1/crates".to_owned()),
            ..endpoint(None)
        };
        assert_ne!(health_key(&index), health_key(&crate_endpoint));
        assert_ne!(health_key(&crate_endpoint), health_key(&other_root));
        assert_ne!(limiter_key(&index), limiter_key(&crate_endpoint));
        assert_ne!(limiter_key(&crate_endpoint), limiter_key(&other_root));
    }

    #[test]
    fn active_paths_keep_protection_until_last_guard_drops() {
        let active = Arc::new(ActiveCachePaths::new());
        let first = active.insert("cargo/proxy-cache/hosted/a/1.crate");
        let second = active.insert("./cargo//proxy-cache/hosted/a/1.crate");
        assert_eq!(active.len(), 1);
        drop(first);
        assert!(active.contains("cargo/proxy-cache/hosted/a/1.crate"));
        drop(second);
        assert!(!active.contains("cargo/proxy-cache/hosted/a/1.crate"));
        assert!(active.is_empty());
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

    #[tokio::test]
    async fn deletion_claim_blocks_new_active_paths_until_released() {
        let active = Arc::new(ActiveCachePaths::new());
        let guard = active.insert("cargo/proxy-cache/hosted/a/1.crate");
        assert!(
            active
                .try_claim_deletion("cargo/proxy-cache/hosted/a/1.crate")
                .is_none()
        );
        drop(guard);

        let deletion = active
            .try_claim_deletion("cargo/proxy-cache/hosted/a/1.crate")
            .expect("无活跃下载时必须能取得删除权");
        assert!(
            active
                .try_claim_deletion("cargo/proxy-cache/hosted/a/1.crate")
                .is_none()
        );

        let waiter = {
            let active = Arc::clone(&active);
            tokio::spawn(async move {
                let _guard = active
                    .mark_active("cargo/proxy-cache/hosted/a/1.crate")
                    .await;
                42
            })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "删除期间新下载必须等待");
        assert!(active.is_empty());
        drop(deletion);
        assert_eq!(waiter.await.expect("等待任务不应 panic"), 42);
        assert!(active.is_empty());
    }

    #[tokio::test]
    async fn acquire_times_out_without_leaking_permits() {
        let limiter =
            ProxyDownloadConcurrencyLimiter::with_acquire_timeout(4, 4, Duration::from_millis(50));
        let endpoint = endpoint(Some(1));
        let key = limiter_key(&endpoint);
        let first = limiter.acquire(&endpoint).await.expect("first permit");
        let error = match limiter.acquire(&endpoint).await {
            Ok(_permit) => panic!("等待超过超时必须失败"),
            Err(error) => error,
        };
        assert_eq!(error.code(), ErrorCode::RequestTimeout);
        assert_eq!(limiter.active_requests(&key), 1);
        assert_eq!(limiter.cargo.available_permits(), 3);
        drop(first);
        assert_eq!(limiter.active_requests(&key), 0);
        assert_eq!(limiter.cargo.available_permits(), 4);
        let second = limiter.acquire(&endpoint).await.expect("释放后可取得名额");
        drop(second);
        assert_eq!(limiter.active_requests(&key), 0);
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
