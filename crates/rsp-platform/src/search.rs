//! 检索结果缓存。
//!
//! 只缓存数据库元数据检索结果，不缓存文件内容与下载响应。
//! 每个业务命名空间持有独立的类型化缓存实例，TTL 30 秒、默认单个实例最多 512 条，写入后过期。
//! 淘汰策略与 TTL 由 `moka` 提供（W-TinyLFU + 写入后过期），值类型在编译期固定，
//! 不再通过共享类型擦除表存储任意值。

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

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
    cache: Cache<String, Arc<T>>,
    ttl: Duration,
    max_entries: usize,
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
        self.cache.get(key)
    }

    /// 写入缓存。
    pub fn put(&self, key: &str, value: Arc<T>) {
        self.cache.insert(key.to_owned(), value);
    }

    /// 失效全部条目。
    pub fn invalidate_all(&self) {
        self.cache.invalidate_all();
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
        let cache: SearchCache<i64> = SearchCache::with_limits(Duration::from_millis(10), 8);
        cache.put("k", Arc::new(1i64));
        assert!(cache.get("k").is_some());
        std::thread::sleep(Duration::from_millis(30));
        assert!(cache.get("k").is_none());
    }

    #[test]
    fn oldest_entry_is_evicted_when_full() {
        let cache: SearchCache<i64> = SearchCache::with_limits(SEARCH_CACHE_TTL, 2);
        cache.put("a", Arc::new(1i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put("b", Arc::new(2i64));
        std::thread::sleep(Duration::from_millis(2));
        cache.put("c", Arc::new(3i64));
        assert!(cache.len() <= 2);
        assert!(cache.get("a").is_none());
        assert!(cache.get("c").is_some());
    }
}
