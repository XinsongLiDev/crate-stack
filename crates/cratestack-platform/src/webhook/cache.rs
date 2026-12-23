//! Webhook 订阅列表进程内缓存。
//!
//! 事件入队需要知道「哪些启用订阅关心本次事件」。若每个事件都扫一遍
//! `webhook_endpoint`，批量发布会形成持续的整表查询；这里缓存启用订阅的
//! 最小投影，订阅增删改时显式失效，并保留兜底 TTL 以覆盖多实例部署下
//! 其他实例的改动。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cratestack_infra::entity::webhook_endpoint;

use super::model::decode_events;

/// 缓存兜底有效期：其他实例的订阅变更最迟在该时长后可见。
pub const WEBHOOK_SUBSCRIPTION_TTL: Duration = Duration::from_secs(30);

/// 单个启用订阅的入队投影。
#[derive(Clone, PartialEq, Eq)]
pub struct EndpointRule {
    /// 订阅 ID。
    pub id: i64,
    /// 回调地址。
    pub url: String,
    /// 签名密钥。
    pub secret: String,
    /// 订阅的事件类型稳定 code。
    pub events: Vec<i32>,
}

impl std::fmt::Debug for EndpointRule {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EndpointRule")
            .field("id", &self.id)
            .field("url", &self.url)
            .field("secret", &"<redacted>")
            .field("events", &self.events)
            .finish()
    }
}

impl EndpointRule {
    /// 由订阅实体构造；`events_json` 非法时按「不订阅任何事件」处理。
    pub fn from_model(model: &webhook_endpoint::Model) -> Self {
        Self {
            id: model.id,
            url: model.url.clone(),
            secret: model.secret.clone(),
            events: decode_events(&model.events_json),
        }
    }

    /// 是否订阅指定事件。
    pub fn subscribes(&self, event_type: i32) -> bool {
        self.events.contains(&event_type)
    }
}

/// 缓存条目。
#[derive(Debug)]
struct Entry {
    rules: Arc<Vec<EndpointRule>>,
    loaded_at: Instant,
}

/// 启用订阅列表的进程内缓存。
///
/// 缓存按应用实例隔离：集成测试各自构建 `AppState`，互不串用。
#[derive(Debug, Default)]
pub struct WebhookSubscriptionCache {
    entry: Mutex<Option<Entry>>,
    generation: AtomicU64,
}

impl WebhookSubscriptionCache {
    /// 构造空缓存。
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 取缓存快照；未写入或已过兜底 TTL 时返回 None。
    pub fn snapshot(&self) -> Option<Arc<Vec<EndpointRule>>> {
        self.snapshot_at(Instant::now())
    }

    fn snapshot_at(&self, now: Instant) -> Option<Arc<Vec<EndpointRule>>> {
        let guard = self.entry.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = guard.as_ref()?;
        if now.saturating_duration_since(entry.loaded_at) >= WEBHOOK_SUBSCRIPTION_TTL {
            return None;
        }
        Some(Arc::clone(&entry.rules))
    }

    /// 当前失效代次。加载前读取、写回时比对，避免用旧数据覆盖新状态。
    pub fn generation(&self) -> u64 {
        // 与 invalidate 的 AcqRel 配对，读取代次时同步缓存失效前的状态。
        self.generation.load(Ordering::Acquire)
    }

    /// 写入快照；若加载期间发生过失效则丢弃本次结果。
    pub fn store_if_current(&self, generation: u64, rules: Arc<Vec<EndpointRule>>) {
        self.store_if_current_at(generation, rules, Instant::now());
    }

    fn store_if_current_at(&self, generation: u64, rules: Arc<Vec<EndpointRule>>, now: Instant) {
        let mut guard = self.entry.lock().unwrap_or_else(PoisonError::into_inner);
        if self.generation() != generation {
            return;
        }
        *guard = Some(Entry {
            rules,
            loaded_at: now,
        });
    }

    /// 失效缓存；订阅增删改后必须调用。
    pub fn invalidate(&self) {
        // AcqRel 同时提供读取旧代次与发布新代次所需同步，配合 generation 的 Acquire 读取。
        self.generation.fetch_add(1, Ordering::AcqRel);
        let mut guard = self.entry.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, events: &[i32]) -> EndpointRule {
        EndpointRule {
            id,
            url: format!("http://127.0.0.1/{id}"),
            secret: "0123456789abcdef".to_owned(),
            events: events.to_vec(),
        }
    }

    #[test]
    fn snapshot_round_trips_stored_rules() {
        let cache = WebhookSubscriptionCache::default();
        assert!(cache.snapshot().is_none());
        let generation = cache.generation();
        cache.store_if_current(generation, Arc::new(vec![rule(1, &[1, 2])]));
        let rules = cache.snapshot().expect("写入后应命中缓存");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].subscribes(2));
        assert!(!rules[0].subscribes(3));
    }

    #[test]
    fn invalidate_drops_snapshot_and_bumps_generation() {
        let cache = WebhookSubscriptionCache::default();
        let generation = cache.generation();
        cache.store_if_current(generation, Arc::new(vec![rule(1, &[1])]));
        assert!(cache.snapshot().is_some());
        cache.invalidate();
        assert!(cache.snapshot().is_none());
        assert_eq!(cache.generation(), generation + 1);
    }

    #[test]
    fn stale_generation_is_not_stored() {
        let cache = WebhookSubscriptionCache::default();
        let generation = cache.generation();
        cache.invalidate();
        cache.store_if_current(generation, Arc::new(vec![rule(1, &[1])]));
        assert!(cache.snapshot().is_none(), "加载期间失效后不得写入旧结果");
    }

    #[test]
    fn snapshot_expires_at_exact_ttl_without_real_wait() {
        let cache = WebhookSubscriptionCache::default();
        let start = Instant::now();
        let generation = cache.generation();
        cache.store_if_current_at(generation, Arc::new(vec![rule(1, &[1])]), start);
        assert!(
            cache
                .snapshot_at(start + WEBHOOK_SUBSCRIPTION_TTL - Duration::from_nanos(1))
                .is_some()
        );
        assert!(
            cache
                .snapshot_at(start + WEBHOOK_SUBSCRIPTION_TTL)
                .is_none()
        );
    }
}
