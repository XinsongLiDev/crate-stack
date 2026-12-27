//! 快照 TTL 缓存：单条目通用缓存与存储占用专用缓存。

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::StorageUsageView;

/// 单条目 TTL 快照缓存。
///
/// 只保留最近一次写入的值，读取时按写入时刻判断是否过期；过期条目在读取时清除。
/// 消费方各自持有一个实例即可天然隔离口径，不需要额外的键。
/// `ttl` 为 0 表示不缓存：`get` 恒返回 `None`，`put` 不写入。
#[derive(Debug)]
pub struct SnapshotCache<T> {
    inner: Mutex<Option<CachedSnapshot<T>>>,
    ttl: Duration,
}

impl<T> SnapshotCache<T> {
    /// 按有效期构造缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(None),
            ttl,
        }
    }

    /// 按毫秒构造缓存。
    pub fn with_ttl_millis(ttl_ms: u64) -> Self {
        Self::new(Duration::from_millis(ttl_ms))
    }

    /// 有效期。
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 是否启用缓存。
    pub fn enabled(&self) -> bool {
        !self.ttl.is_zero()
    }

    /// 取未过期的快照；未命中或已过期返回 `None`，过期条目顺带清除。
    pub fn get(&self) -> Option<Arc<T>> {
        self.get_at(Instant::now())
    }

    pub(crate) fn get_at(&self, now: Instant) -> Option<Arc<T>> {
        if !self.enabled() {
            return None;
        }
        let mut guard = self.lock();
        let cached = guard.as_ref()?;
        if now.saturating_duration_since(cached.stored_at) >= self.ttl {
            *guard = None;
            return None;
        }
        Some(Arc::clone(&cached.value))
    }

    /// 写入一次真实结果。
    pub fn put(&self, value: T) {
        self.put_at(value, Instant::now());
    }

    pub(crate) fn put_at(&self, value: T, now: Instant) {
        if !self.enabled() {
            return;
        }
        *self.lock() = Some(CachedSnapshot {
            value: Arc::new(value),
            stored_at: now,
        });
    }

    /// 丢弃缓存，下一次请求必然重新计算。
    pub fn invalidate(&self) {
        *self.lock() = None;
    }

    /// 中毒的互斥锁按数据可用处理，避免一次 panic 之后统计永久失败。
    fn lock(&self) -> MutexGuard<'_, Option<CachedSnapshot<T>>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 缓存条目：值与写入时刻。
#[derive(Debug)]
struct CachedSnapshot<T> {
    value: Arc<T>,
    stored_at: Instant,
}

/// 深度扫描结果缓存：让轮询与多标签页共用同一份快照。
///
/// 全量遍历 `data/` 在 rustup 镜像达到数十 GB 时需要数秒，因此深度扫描只在显式请求时
/// 执行，结果按 `[storage].usage_cache_ttl_ms` 缓存；默认的低 IO 路径不写这份缓存。
#[derive(Debug)]
pub struct StorageUsageCache {
    pub(super) inner: SnapshotCache<StorageUsageView>,
}

impl StorageUsageCache {
    /// 按有效期构造缓存；`ttl` 为 0 表示不缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: SnapshotCache::new(ttl),
        }
    }

    /// 按毫秒构造缓存。
    pub fn with_ttl_millis(ttl_ms: u64) -> Self {
        Self::new(Duration::from_millis(ttl_ms))
    }

    /// 有效期。
    pub fn ttl(&self) -> Duration {
        self.inner.ttl()
    }

    /// 是否启用缓存。
    pub fn enabled(&self) -> bool {
        self.inner.enabled()
    }

    /// 取未过期的快照；未命中或已过期返回 `None`。
    pub fn get(&self) -> Option<Arc<StorageUsageView>> {
        self.inner.get()
    }

    /// 写入一次真实统计结果。
    pub fn put(&self, view: &StorageUsageView) {
        self.inner.put(view.clone());
    }

    /// 丢弃缓存，下一次请求必然重新扫描。
    pub fn invalidate(&self) {
        self.inner.invalidate();
    }
}
