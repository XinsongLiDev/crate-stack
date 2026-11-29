//! 代理缓存 stale-while-revalidate 后台重新验证的有界执行器。
//!
//! 对应 Java 版 `HttpProxyFetchService#revalidationExecutor`：并发上限取
//! `proxy.cache.swr_max_concurrency`，排队上限取 `proxy.cache.swr_queue_capacity`，
//! 队列满时拒绝提交并保留旧内容，绝不阻塞正在读取缓存的客户端。

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rsp_config::{Config, ProxyCacheConfig};
use tokio::sync::Semaphore;

/// 并发上限的硬上限，避免配置异常导致线程/任务爆炸。
const MAX_CONCURRENCY_LIMIT: usize = 1024;

/// 一次后台重新验证的提交结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevalidationAdmission {
    /// 已进入执行队列。
    Accepted,
    /// 同一缓存键已有在飞任务，本次跳过。
    Inflight,
    /// 执行队列已满，保留旧内容。
    Rejected,
}

/// 有界后台重新验证执行器。
pub struct ProxyRevalidationQueue {
    concurrency: usize,
    capacity: usize,
    semaphore: Arc<Semaphore>,
    admitted: Arc<AtomicUsize>,
    inflight: Arc<Mutex<HashSet<String>>>,
}

impl std::fmt::Debug for ProxyRevalidationQueue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyRevalidationQueue")
            .field("concurrency", &self.concurrency)
            .field("capacity", &self.capacity)
            .field("admitted", &self.admitted.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl ProxyRevalidationQueue {
    /// 按配置构造执行器。
    pub fn from_config(config: &Config) -> Self {
        Self::new(&config.proxy.cache)
    }

    /// 按缓存配置构造执行器。
    pub fn new(cache: &ProxyCacheConfig) -> Self {
        let concurrency = clamp_concurrency(cache.swr_max_concurrency as usize);
        let capacity = cache.swr_queue_capacity as usize;
        Self {
            concurrency,
            capacity: capacity.max(1),
            semaphore: Arc::new(Semaphore::new(concurrency)),
            admitted: Arc::new(AtomicUsize::new(0)),
            inflight: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// 并发上限。
    pub fn concurrency(&self) -> usize {
        self.concurrency
    }

    /// 排队上限。
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 当前已准入但尚未结束的任务数。
    pub fn admitted(&self) -> usize {
        self.admitted.load(Ordering::Relaxed)
    }

    /// 当前在飞的缓存键数量。
    pub fn inflight_len(&self) -> usize {
        match self.inflight.lock() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }

    /// 提交一次后台重新验证。
    ///
    /// `task` 只在准入成功后才会被 spawn；返回 [`RevalidationAdmission::Rejected`] 时
    /// 调用方必须保留旧内容并立即返回。
    pub fn submit<F>(&self, key: String, task: F) -> RevalidationAdmission
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        {
            let mut inflight = match self.inflight.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if !inflight.insert(key.clone()) {
                return RevalidationAdmission::Inflight;
            }
        }
        if !self.admit() {
            self.release_key(&key);
            return RevalidationAdmission::Rejected;
        }
        let semaphore = Arc::clone(&self.semaphore);
        let guard = RevalidationGuard {
            admitted: Arc::clone(&self.admitted),
            inflight: Arc::clone(&self.inflight),
            key,
        };
        tokio::spawn(async move {
            let _guard = guard;
            let permit = semaphore.acquire_owned().await;
            task.await;
            drop(permit);
        });
        RevalidationAdmission::Accepted
    }

    /// 抢占一个准入名额：上限 = 并发数 + 排队容量。
    fn admit(&self) -> bool {
        let limit = self.concurrency + self.capacity;
        let mut current = self.admitted.load(Ordering::Relaxed);
        loop {
            if current >= limit {
                return false;
            }
            match self.admitted.compare_exchange_weak(
                current,
                current + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    /// 归还缓存键，用于准入失败时回滚。
    fn release_key(&self, key: &str) {
        match self.inflight.lock() {
            Ok(mut guard) => guard.remove(key),
            Err(poisoned) => poisoned.into_inner().remove(key),
        };
    }
}

/// 准入名额与在飞键的释放守卫：任务结束或 panic 都会归还名额。
struct RevalidationGuard {
    admitted: Arc<AtomicUsize>,
    inflight: Arc<Mutex<HashSet<String>>>,
    key: String,
}

impl Drop for RevalidationGuard {
    fn drop(&mut self) {
        self.admitted.fetch_sub(1, Ordering::Relaxed);
        match self.inflight.lock() {
            Ok(mut guard) => guard.remove(&self.key),
            Err(poisoned) => poisoned.into_inner().remove(&self.key),
        };
    }
}
/// 并发上限钳制：至少 1，最多 [`MAX_CONCURRENCY_LIMIT`]。
fn clamp_concurrency(value: usize) -> usize {
    value.clamp(1, MAX_CONCURRENCY_LIMIT)
}

/// 进程级执行器句柄。
pub fn global_revalidation_queue(config: &Config) -> Arc<ProxyRevalidationQueue> {
    static GLOBAL: OnceLock<Arc<ProxyRevalidationQueue>> = OnceLock::new();
    Arc::clone(GLOBAL.get_or_init(|| Arc::new(ProxyRevalidationQueue::from_config(config))))
}
