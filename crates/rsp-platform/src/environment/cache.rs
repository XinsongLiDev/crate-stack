//! 网络环境探测的进程级缓存与 single-flight 协调。
//!
//! 探测结果按配置指纹缓存 `deployment.probe_cache_ttl_ms`，并发调用按同一键
//! single-flight。这些状态必须全进程共享：`EnvironmentService` 会在每个请求里
//! 重新构造，若缓存挂在实例上，每次请求都会重新探测上游。
//!
//! 需要隔离状态的场景（测试）可以直接构造 [`ProbeCache::new`]，再用
//! [`super::EnvironmentService::with_probe_cache`] 注入，不要走 [`shared`]。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};

use super::NetworkEnvironmentView;

/// 进程级探测结果缓存的键上限，超过后清理过期条目。
const PROBE_CACHE_MAX_KEYS: usize = 64;

/// 探测结果缓存 + 在途刷新登记 + single-flight 锁表。
#[derive(Debug, Default)]
pub struct ProbeCache {
    entries: Mutex<HashMap<String, NetworkEnvironmentView>>,
    refreshing: Mutex<HashSet<String>>,
    flights: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl ProbeCache {
    /// 构造一份独立的缓存，不与进程级共享。
    pub fn new() -> Self {
        Self::default()
    }

    /// 读取仍在有效期内的缓存结果。
    pub fn get(
        &self,
        key: &str,
        ttl_ms: u64,
        now: DateTime<Utc>,
    ) -> Option<NetworkEnvironmentView> {
        let guard = lock(&self.entries);
        let view = guard.get(key)?;
        let ttl = chrono::Duration::milliseconds(i64::try_from(ttl_ms).unwrap_or(i64::MAX));
        (view.detected_at + ttl > now).then(|| view.clone())
    }

    /// 读取任意历史结果，忽略有效期：用于过期后先返回旧值再后台刷新。
    pub fn any(&self, key: &str) -> Option<NetworkEnvironmentView> {
        lock(&self.entries).get(key).cloned()
    }

    /// 写入缓存结果，必要时清理过期条目避免无界增长。
    pub fn store(&self, key: &str, view: &NetworkEnvironmentView, ttl_ms: u64, now: DateTime<Utc>) {
        let ttl = chrono::Duration::milliseconds(i64::try_from(ttl_ms).unwrap_or(i64::MAX));
        let mut guard = lock(&self.entries);
        if guard.len() >= PROBE_CACHE_MAX_KEYS {
            guard.retain(|_, cached| cached.detected_at + ttl > now);
        }
        guard.insert(key.to_owned(), view.clone());
    }

    /// 登记后台刷新：同一键已有刷新在途时返回 false。
    pub fn mark_refresh(&self, key: &str) -> bool {
        lock(&self.refreshing).insert(key.to_owned())
    }

    /// 注销后台刷新登记。
    pub fn unmark_refresh(&self, key: &str) {
        lock(&self.refreshing).remove(key);
    }

    /// 取同一键的 single-flight 锁。
    pub fn flight(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            lock(&self.flights)
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

/// 进程级缓存句柄。
pub fn shared() -> Arc<ProbeCache> {
    static SHARED: OnceLock<Arc<ProbeCache>> = OnceLock::new();
    Arc::clone(SHARED.get_or_init(|| Arc::new(ProbeCache::new())))
}

/// 取锁：缓存只保存可重建的探测结果，中毒后直接沿用内部数据。
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
