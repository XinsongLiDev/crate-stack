//! 检索结果缓存。
//!
//! 只缓存数据库元数据检索结果，不缓存文件内容与下载响应。
//! 每个业务命名空间持有独立的类型化缓存实例，TTL 30 秒、默认单个实例最多 512 条，写入后过期。
//! 容量淘汰由 `moka` 的 LRU 提供；TTL 以写入时刻显式判定，便于测试注入时间。
//! 值类型在编译期固定，不再通过共享类型擦除表存储任意值。

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moka::policy::EvictionPolicy;
use moka::sync::Cache;

/// 缓存过期时间，SearchCacheService。
pub const SEARCH_CACHE_TTL: Duration = Duration::from_secs(30);

/// 单个命名空间的条目上限。
pub const SEARCH_CACHE_MAXIMUM_SIZE: usize = 512;

/// 键片段为 `None` 时的占位文本。
pub const NULL_PART: &str = "<null>";

/// 拼接检索缓存键：各片段 trim 后以竖线连接，缺失片段记为 `<null>`。
pub fn cache_key(parts: &[Option<String>]) -> String {
    let mut key = String::with_capacity(parts.len().saturating_mul(8));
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

/// 类型化的进程内检索结果缓存。
///
/// 一个实例只服务一个业务命名空间，缓存值类型由泛型参数 `T` 在编译期固定，
/// 不同命名空间各自持有独立实例，互不影响。
pub struct SearchCache<T> {
    cache: Cache<String, CacheEntry<T>>,
    ttl: Duration,
    max_entries: usize,
}

struct CacheEntry<T> {
    value: Arc<T>,
    stored_at: Instant,
}

impl<T> Clone for CacheEntry<T> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            stored_at: self.stored_at,
        }
    }
}

impl<T> fmt::Debug for SearchCache<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SearchCache")
            .field("ttl", &self.ttl)
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

impl<T> SearchCache<T>
where
    T: Send + Sync + 'static,
{
    /// 按默认 TTL 与条目上限构造。
    pub fn new() -> Self {
        Self::with_limits(SEARCH_CACHE_TTL, SEARCH_CACHE_MAXIMUM_SIZE)
    }

    /// 按指定 TTL 与条目上限构造，上限最小为 1。
    pub fn with_limits(ttl: Duration, max_entries: usize) -> Self {
        let max_entries = max_entries.max(1);
        let cache = Cache::builder()
            .max_capacity(u64::try_from(max_entries).unwrap_or(u64::MAX))
            .time_to_live(ttl)
            .eviction_policy(EvictionPolicy::lru())
            .build();
        Self {
            cache,
            ttl,
            max_entries,
        }
    }

    /// 缓存过期时间。
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 条目上限。
    pub fn maximum_size(&self) -> usize {
        self.max_entries
    }

    /// 读取缓存；未命中或已过期返回 None。
    pub fn get(&self, key: &str) -> Option<Arc<T>> {
        self.get_at(key, Instant::now())
    }

    fn get_at(&self, key: &str, now: Instant) -> Option<Arc<T>> {
        let entry = self.cache.get(key)?;
        if now.saturating_duration_since(entry.stored_at) >= self.ttl {
            self.cache.invalidate(key);
            return None;
        }
        Some(entry.value)
    }

    /// 写入缓存。
    pub fn put(&self, key: &str, value: Arc<T>) {
        self.put_at(key, value, Instant::now());
    }

    fn put_at(&self, key: &str, value: Arc<T>, now: Instant) {
        self.cache.insert(
            key.to_owned(),
            CacheEntry {
                value,
                stored_at: now,
            },
        );
    }

    /// 失效全部条目。
    pub fn invalidate_all(&self) {
        self.cache.invalidate_all();
        self.cache.run_pending_tasks();
    }

    /// 失效键以指定前缀开头的条目。
    ///
    /// 检索缓存条目上限为数百条，按业务维度（如 registry）精确清理可避免
    /// 一次写入让所有命名空间的无关查询同时回源。
    pub fn invalidate_prefix(&self, prefix: &str) {
        let keys: Vec<String> = self
            .cache
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, _)| key.as_ref().clone())
            .collect();
        for key in keys {
            self.cache.invalidate(&key);
        }
        self.cache.run_pending_tasks();
    }

    /// 当前条目数（会先处理待生效的过期与淘汰任务）。
    pub fn len(&self) -> usize {
        self.cache.run_pending_tasks();
        usize::try_from(self.cache.entry_count()).unwrap_or(usize::MAX)
    }

    /// 是否没有条目。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Default for SearchCache<T>
where
    T: Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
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
        let cache: SearchCache<i64> = SearchCache::new();
        cache.put("k", Arc::new(7i64));
        assert_eq!(cache.get("k").map(|value| *value), Some(7));
        assert!(cache.get("missing").is_none());
    }

    #[test]
    fn separate_caches_are_isolated() {
        let primary: SearchCache<i64> = SearchCache::new();
        let secondary: SearchCache<i64> = SearchCache::new();
        primary.put("k", Arc::new(1i64));
        assert!(secondary.get("k").is_none());
        primary.invalidate_all();
        assert!(primary.get("k").is_none());
    }

    #[test]
    fn entries_expire_after_ttl() {
        let cache: SearchCache<i64> = SearchCache::with_limits(Duration::from_secs(60), 8);
        let base = Instant::now();
        cache.put_at("k", Arc::new(1i64), base);
        assert!(cache.get_at("k", base).is_some());
        assert!(cache.get_at("k", base + Duration::from_secs(59)).is_some());
        assert!(cache.get_at("k", base + Duration::from_secs(60)).is_none());
        assert!(cache.get("k").is_none());
    }

    #[test]
    fn oldest_entry_is_evicted_when_full() {
        let cache: SearchCache<i64> = SearchCache::with_limits(SEARCH_CACHE_TTL, 2);
        cache.put("a", Arc::new(1i64));
        cache.put("b", Arc::new(2i64));
        cache.put("c", Arc::new(3i64));
        assert!(cache.len() <= 2);
        assert!(cache.get("a").is_none());
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn invalidate_prefix_removes_only_matching_entries() {
        let cache: SearchCache<i64> = SearchCache::new();
        cache.put("hosted|alpha", Arc::new(1i64));
        cache.put("hosted|beta", Arc::new(2i64));
        cache.put("mirror|alpha", Arc::new(3i64));
        cache.invalidate_prefix("hosted|");
        assert!(cache.get("hosted|alpha").is_none());
        assert!(cache.get("hosted|beta").is_none());
        assert_eq!(cache.get("mirror|alpha").map(|value| *value), Some(3));
    }
}
