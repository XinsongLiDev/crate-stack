//! 检索结果缓存。
//!
//! 对齐 Java SearchCacheService：只缓存数据库元数据检索结果，不缓存文件内容与下载响应。
//! 每个命名空间独立隔离，TTL 30 秒、单个命名空间最多 512 条，写入后过期，超出上限时先清理
//! 过期条目，仍超限则淘汰最早写入的条目。命名空间隔离避免通用缓存反向依赖 Cargo 或 rustup 具体类型。

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 缓存过期时间，与 Java SearchCacheService 一致。
pub const SEARCH_CACHE_TTL: Duration = Duration::from_secs(30);

/// 单个命名空间的条目上限。
pub const SEARCH_CACHE_MAXIMUM_SIZE: usize = 512;

/// 键片段为 `None` 时的占位文本。
pub const NULL_PART: &str = "<null>";

/// 制品检索命名空间。
pub const ARTIFACTS: &str = "artifacts";
/// Cargo 本地检索命名空间。
pub const CARGO_SEARCH: &str = "cargo-search";
/// Cargo 代理检索命名空间。
pub const CARGO_PROXY_SEARCH: &str = "cargo-proxy-search";
/// Cargo 版本列表命名空间。
pub const CRATE_VERSIONS: &str = "crate-versions";
/// rustup 快照列表命名空间。
pub const RUSTUP_SNAPSHOTS: &str = "rustup-snapshots";
/// rustup 包文件列表命名空间。
pub const RUSTUP_PACKAGE_FILES: &str = "rustup-package-files";
/// rustup 工具链矩阵命名空间。
pub const RUSTUP_MATRIX: &str = "rustup-matrix";

/// 拼接检索缓存键：各片段 trim 后以竖线连接，缺失片段记为 `<null>`。
pub fn cache_key(parts: &[Option<String>]) -> String {
    let mut key = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            key.push('|');
        }
        match part {
            Some(value) => key.push_str(value.trim()),
            None => key.push_str(NULL_PART),
        }
    }
    key
}

/// 缓存键片段：可选文本去空白后为空时返回 None。
pub fn key_part(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

struct CachedValue {
    value: Arc<dyn Any + Send + Sync>,
    expires_at: Instant,
    inserted_at: Instant,
}

#[derive(Default)]
struct NamespaceCache {
    entries: HashMap<String, CachedValue>,
}

impl NamespaceCache {
    fn get<T: Any + Send + Sync>(&mut self, key: &str, now: Instant) -> Option<Arc<T>> {
        let entry = self.entries.get(key)?;
        if entry.expires_at <= now {
            self.entries.remove(key);
            return None;
        }
        entry.value.clone().downcast::<T>().ok()
    }

    fn put<T: Any + Send + Sync>(
        &mut self,
        key: &str,
        value: Arc<T>,
        now: Instant,
        ttl: Duration,
        max_entries: usize,
    ) {
        if self.entries.len() >= max_entries && !self.entries.contains_key(key) {
            self.entries.retain(|_, entry| entry.expires_at > now);
            while self.entries.len() >= max_entries {
                let oldest = self
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.inserted_at)
                    .map(|(key, _)| key.clone());
                match oldest {
                    Some(oldest) => {
                        self.entries.remove(&oldest);
                    }
                    None => break,
                }
            }
        }
        self.entries.insert(
            key.to_owned(),
            CachedValue {
                value,
                expires_at: now + ttl,
                inserted_at: now,
            },
        );
    }
}

#[derive(Default)]
struct Inner {
    namespaces: HashMap<String, NamespaceCache>,
}

/// 进程内检索结果缓存。
pub struct SearchCache {
    inner: Mutex<Inner>,
    ttl: Duration,
    max_entries: usize,
}

impl std::fmt::Debug for SearchCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SearchCache")
            .field("ttl", &self.ttl)
            .field("max_entries", &self.max_entries)
            .field("namespaces", &self.namespace_count())
            .finish()
    }
}

impl Default for SearchCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchCache {
    /// 按默认 TTL 与条目上限构造。
    pub fn new() -> Self {
        Self::with_limits(SEARCH_CACHE_TTL, SEARCH_CACHE_MAXIMUM_SIZE)
    }

    /// 按指定 TTL 与条目上限构造，上限最小为 1。
    pub fn with_limits(ttl: Duration, max_entries: usize) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            ttl,
            max_entries: max_entries.max(1),
        }
    }

    /// 缓存过期时间。
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 单个命名空间的条目上限。
    pub fn maximum_size(&self) -> usize {
        self.max_entries
    }

    /// 读取缓存；未命中或已过期返回 None。
    pub fn get<T: Any + Send + Sync>(&self, namespace: &str, key: &str) -> Option<Arc<T>> {
        let mut inner = self.lock();
        let namespace = inner.namespaces.get_mut(namespace)?;
        namespace.get::<T>(key, Instant::now())
    }

    /// 写入缓存。
    pub fn put<T: Any + Send + Sync>(&self, namespace: &str, key: &str, value: Arc<T>) {
        let mut inner = self.lock();
        let max_entries = self.max_entries;
        let ttl = self.ttl;
        inner
            .namespaces
            .entry(namespace.to_owned())
            .or_default()
            .put(key, value, Instant::now(), ttl, max_entries);
    }

    /// 失效指定命名空间。
    pub fn invalidate(&self, namespaces: &[&str]) {
        let mut inner = self.lock();
        for namespace in namespaces {
            if let Some(cache) = inner.namespaces.get_mut(*namespace) {
                cache.entries.clear();
            }
        }
    }

    /// 失效全部命名空间。
    pub fn invalidate_all(&self) {
        let mut inner = self.lock();
        inner.namespaces.clear();
    }

    /// 指定命名空间的条目数，含尚未清理的过期条目。
    pub fn namespace_len(&self, namespace: &str) -> usize {
        let inner = self.lock();
        inner
            .namespaces
            .get(namespace)
            .map(|cache| cache.entries.len())
            .unwrap_or(0)
    }

    /// 命名空间数量。
    pub fn namespace_count(&self) -> usize {
        let inner = self.lock();
        inner.namespaces.len()
    }

    /// 全部命名空间的条目总数（含尚未清理的过期条目）。
    pub fn total_len(&self) -> usize {
        let inner = self.lock();
        inner
            .namespaces
            .values()
            .map(|cache| cache.entries.len())
            .sum()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_joins_parts_and_marks_missing() {
        let key = cache_key(&[Some(" hosted ".to_owned()), None, Some("20".to_owned())]);
        assert_eq!(key, "hosted|<null>|20");
    }

    #[test]
    fn key_part_trims_and_drops_blank() {
        assert_eq!(key_part(Some("  tok ")), Some("tok".to_owned()));
        assert_eq!(key_part(Some("   ")), None);
        assert_eq!(key_part(None), None);
    }

    #[test]
    fn hit_returns_stored_value() {
        let cache = SearchCache::new();
        cache.put(ARTIFACTS, "k", Arc::new(7i64));
        assert_eq!(
            cache.get::<i64>(ARTIFACTS, "k").map(|value| *value),
            Some(7)
        );
        assert!(cache.get::<i64>(ARTIFACTS, "missing").is_none());
    }

    #[test]
    fn namespaces_are_isolated() {
        let cache = SearchCache::new();
        cache.put(CARGO_SEARCH, "k", Arc::new(1i64));
        assert!(cache.get::<i64>(CARGO_PROXY_SEARCH, "k").is_none());
        cache.invalidate(&[CARGO_SEARCH]);
        assert!(cache.get::<i64>(CARGO_SEARCH, "k").is_none());
    }

    #[test]
    fn entries_expire_after_ttl() {
        let cache = SearchCache::with_limits(Duration::from_millis(10), 8);
        cache.put(CRATE_VERSIONS, "k", Arc::new(1i64));
        assert!(cache.get::<i64>(CRATE_VERSIONS, "k").is_some());
        std::thread::sleep(Duration::from_millis(30));
        assert!(cache.get::<i64>(CRATE_VERSIONS, "k").is_none());
    }

    #[test]
    fn oldest_entry_is_evicted_when_full() {
        let cache = SearchCache::with_limits(SEARCH_CACHE_TTL, 2);
        cache.put(RUSTUP_MATRIX, "a", Arc::new(1i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(RUSTUP_MATRIX, "b", Arc::new(2i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(RUSTUP_MATRIX, "c", Arc::new(3i64));
        assert_eq!(cache.namespace_len(RUSTUP_MATRIX), 2);
        assert!(cache.get::<i64>(RUSTUP_MATRIX, "a").is_none());
        assert!(cache.get::<i64>(RUSTUP_MATRIX, "c").is_some());
    }
}
