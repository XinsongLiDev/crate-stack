//! 检索结果缓存。
//!
//! 只缓存数据库元数据检索结果，不缓存文件内容与下载响应。
//! 每个命名空间独立隔离，TTL 30 秒、单个命名空间最多 512 条，写入后过期。
//! 淘汰策略与 TTL 由 `moka` 提供（W-TinyLFU + 写入后过期），命名空间隔离避免通用缓存
//! 反向依赖 Cargo 或 rustup 具体类型。

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use moka::policy::EvictionPolicy;
use moka::sync::Cache;
use rsp_common::PageResult;

use crate::artifact::ArtifactView;

/// 缓存过期时间，SearchCacheService。
pub const SEARCH_CACHE_TTL: Duration = Duration::from_secs(30);

/// 单个命名空间的条目上限。
pub const SEARCH_CACHE_MAXIMUM_SIZE: usize = 512;

/// 键片段为 `None` 时的占位文本。
pub const NULL_PART: &str = "<null>";

/// 制品检索命名空间。
pub const ARTIFACTS: SearchNamespace<PageResult<ArtifactView>> = SearchNamespace::new("artifacts");

/// 带值类型的检索缓存命名空间令牌。
///
/// 读写的命名空间与缓存值类型在编译期绑定，避免把同一命名空间误当其他类型读取
/// 而静默未命中。
pub struct SearchNamespace<T> {
    name: &'static str,
    _value: PhantomData<fn() -> T>,
}

impl<T> SearchNamespace<T> {
    /// 按命名空间名称构造令牌。
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            _value: PhantomData,
        }
    }

    /// 命名空间名称。
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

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

type NamespaceCache = Cache<String, Arc<dyn Any + Send + Sync>>;

/// 命名空间缓存键：名称与值类型共同限定，避免同名不同类型互相读到错误缓存。
///
/// 值仍以类型擦除形式存储，但访问路径只按 `(name, TypeId)` 取表；同名但类型不同的
/// 令牌各自持有独立缓存，因此 `downcast` 不会因类型错配而静默未命中。
type NamespaceKey = (String, TypeId);

/// 进程内检索结果缓存。
pub struct SearchCache {
    namespaces: Mutex<HashMap<NamespaceKey, NamespaceCache>>,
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
            namespaces: Mutex::new(HashMap::new()),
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
    pub fn get<T: Any + Send + Sync>(
        &self,
        namespace: &SearchNamespace<T>,
        key: &str,
    ) -> Option<Arc<T>> {
        let cache = self.lock().get(&Self::namespace_key(namespace)).cloned()?;
        let value = cache.get(key)?;
        value.downcast::<T>().ok()
    }

    /// 写入缓存。
    pub fn put<T: Any + Send + Sync>(
        &self,
        namespace: &SearchNamespace<T>,
        key: &str,
        value: Arc<T>,
    ) {
        let cache = self.namespace(Self::namespace_key(namespace));
        cache.insert(key.to_owned(), value);
    }

    /// 失效指定命名空间。
    pub fn invalidate(&self, namespaces: &[&str]) {
        let caches = self.lock();
        for ((name, _), cache) in caches.iter() {
            if namespaces.contains(&name.as_str()) {
                cache.invalidate_all();
            }
        }
    }

    /// 失效全部命名空间。
    pub fn invalidate_all(&self) {
        let caches = self.lock();
        for cache in caches.values() {
            cache.invalidate_all();
        }
    }

    /// 指定命名空间的条目数。
    pub fn namespace_len(&self, namespace: &str) -> usize {
        let caches: Vec<NamespaceCache> = self
            .lock()
            .iter()
            .filter(|((name, _), _)| name == namespace)
            .map(|(_, cache)| cache.clone())
            .collect();
        caches.iter().fold(0_usize, |total, cache| {
            cache.run_pending_tasks();
            total.saturating_add(usize::try_from(cache.entry_count()).unwrap_or(usize::MAX))
        })
    }

    /// 命名空间数量。
    pub fn namespace_count(&self) -> usize {
        let names: HashSet<String> = self.lock().keys().map(|(name, _)| name.clone()).collect();
        names.len()
    }

    /// 全部命名空间的条目总数。
    pub fn total_len(&self) -> usize {
        let caches: Vec<NamespaceCache> = self.lock().values().cloned().collect();
        caches.iter().fold(0_usize, |total, cache| {
            cache.run_pending_tasks();
            total.saturating_add(usize::try_from(cache.entry_count()).unwrap_or(usize::MAX))
        })
    }

    fn namespace_key<T: Any + Send + Sync>(namespace: &SearchNamespace<T>) -> NamespaceKey {
        (namespace.name().to_owned(), TypeId::of::<T>())
    }

    fn namespace(&self, namespace: NamespaceKey) -> NamespaceCache {
        let mut caches = self.lock();
        if let Some(cache) = caches.get(&namespace) {
            return cache.clone();
        }
        let cache = Cache::builder()
            .max_capacity(u64::try_from(self.max_entries).unwrap_or(u64::MAX))
            .time_to_live(self.ttl)
            .eviction_policy(EvictionPolicy::lru())
            .build();
        caches.insert(namespace, cache.clone());
        cache
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<NamespaceKey, NamespaceCache>> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_PRIMARY: SearchNamespace<i64> = SearchNamespace::new("test-primary");
    const TEST_SECONDARY: SearchNamespace<i64> = SearchNamespace::new("test-secondary");
    const TEST_TTL: SearchNamespace<i64> = SearchNamespace::new("test-ttl");
    const TEST_LRU: SearchNamespace<i64> = SearchNamespace::new("test-lru");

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
        cache.put(&TEST_PRIMARY, "k", Arc::new(7i64));
        assert_eq!(cache.get(&TEST_PRIMARY, "k").map(|value| *value), Some(7));
        assert!(cache.get(&TEST_PRIMARY, "missing").is_none());
    }

    #[test]
    fn namespaces_are_isolated() {
        let cache = SearchCache::new();
        cache.put(&TEST_PRIMARY, "k", Arc::new(1i64));
        assert!(cache.get(&TEST_SECONDARY, "k").is_none());
        cache.invalidate(&[TEST_PRIMARY.name()]);
        assert!(cache.get(&TEST_PRIMARY, "k").is_none());
    }

    #[test]
    fn same_name_with_different_types_does_not_collide() {
        const SAME_I64: SearchNamespace<i64> = SearchNamespace::new("same");
        const SAME_STRING: SearchNamespace<String> = SearchNamespace::new("same");
        let cache = SearchCache::new();
        cache.put(&SAME_I64, "k", Arc::new(1i64));
        cache.put(&SAME_STRING, "k", Arc::new("value".to_owned()));
        assert_eq!(cache.get(&SAME_I64, "k").map(|value| *value), Some(1));
        assert_eq!(
            cache.get(&SAME_STRING, "k").as_deref().map(String::as_str),
            Some("value")
        );
        assert_eq!(cache.namespace_len("same"), 2);
        cache.invalidate(&["same"]);
        assert!(cache.get(&SAME_I64, "k").is_none());
        assert!(cache.get(&SAME_STRING, "k").is_none());
    }

    #[test]
    fn entries_expire_after_ttl() {
        let cache = SearchCache::with_limits(Duration::from_millis(10), 8);
        cache.put(&TEST_TTL, "k", Arc::new(1i64));
        assert!(cache.get(&TEST_TTL, "k").is_some());
        std::thread::sleep(Duration::from_millis(30));
        assert!(cache.get(&TEST_TTL, "k").is_none());
    }

    #[test]
    fn oldest_entry_is_evicted_when_full() {
        let cache = SearchCache::with_limits(SEARCH_CACHE_TTL, 2);
        cache.put(&TEST_LRU, "a", Arc::new(1i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(&TEST_LRU, "b", Arc::new(2i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(&TEST_LRU, "c", Arc::new(3i64));
        assert!(cache.namespace_len(TEST_LRU.name()) <= 2);
        assert!(cache.get(&TEST_LRU, "a").is_none());
        assert!(cache.get(&TEST_LRU, "c").is_some());
    }
}
