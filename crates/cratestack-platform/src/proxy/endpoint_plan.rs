//! 代理生效端点计划的短期缓存。
//!
//! 生效端点解析每次需要查询仓库、绑定与代理仓库三张表；同一仓库的同一端点类型
//! 在短时间内结果稳定，因此按「仓库编码:端点类型」缓存解析结果。任何仓库、绑定或
//! 代理仓库配置变更都会递增代数并清空缓存，避免旧计划在变更后继续生效。

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::endpoint::EffectiveProxyEndpoint;

/// 生效端点计划缓存。
#[derive(Debug)]
pub struct EndpointPlanCache {
    ttl_ms: u64,
    generation: AtomicU64,
    entries: Mutex<HashMap<String, CachedEndpointPlan>>,
}

#[derive(Debug, Clone)]
struct CachedEndpointPlan {
    generation: u64,
    expires_at: Instant,
    endpoints: Vec<EffectiveProxyEndpoint>,
}

impl EndpointPlanCache {
    /// 按缓存时长构造；0 表示禁用缓存。
    pub fn new(ttl_ms: u64) -> Self {
        Self {
            ttl_ms,
            generation: AtomicU64::new(0),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 是否启用缓存。
    pub fn enabled(&self) -> bool {
        self.ttl_ms > 0
    }

    /// 当前缓存代数；在查询数据库前读取，写回时用于拒绝过期结果。
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// 读取有效计划；过期或代数不一致时返回 None。
    pub fn get(&self, key: &str) -> Option<Vec<EffectiveProxyEndpoint>> {
        self.get_at(key, Instant::now())
    }

    fn get_at(&self, key: &str, now: Instant) -> Option<Vec<EffectiveProxyEndpoint>> {
        if !self.enabled() {
            return None;
        }
        let mut entries = self.lock();
        let entry = entries.get(key)?;
        if entry.generation != self.generation() || entry.expires_at <= now {
            entries.remove(key);
            return None;
        }
        Some(entry.endpoints.clone())
    }

    /// 写回计划；若期间发生过配置变更（代数变化）则丢弃，返回是否写入。
    pub fn store_if_generation(
        &self,
        key: &str,
        generation: u64,
        endpoints: &[EffectiveProxyEndpoint],
    ) -> bool {
        if !self.enabled() || generation != self.generation() {
            return false;
        }
        let now = Instant::now();
        let Some(expires_at) = now.checked_add(Duration::from_millis(self.ttl_ms)) else {
            return false;
        };
        let mut entries = self.lock();
        if generation != self.generation() {
            return false;
        }
        entries.retain(|_, entry| entry.expires_at > now);
        entries.insert(
            key.to_owned(),
            CachedEndpointPlan {
                generation,
                expires_at,
                endpoints: endpoints.to_vec(),
            },
        );
        true
    }

    /// 配置变更后失效全部缓存并推进代数。
    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.lock().clear();
    }

    /// 当前缓存条目数量。
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// 是否没有缓存条目。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CachedEndpointPlan>> {
        match self.entries.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::model::ProxyEndpointKind;

    fn endpoint(code: &str) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            repository_code: "hosted".to_owned(),
            proxy_code: Some(code.to_owned()),
            endpoint_kind: ProxyEndpointKind::CargoIndex.code(),
            upstream_root: Some(format!("https://{code}.example.com/index")),
            ..Default::default()
        }
    }

    #[test]
    fn caches_plan_until_expiry() {
        let cache = EndpointPlanCache::new(1_000);
        assert!(cache.enabled());
        let plan = vec![endpoint("a")];
        let generation = cache.generation();
        assert!(cache.store_if_generation("hosted:1", generation, &plan));
        assert_eq!(cache.len(), 1);
        let cached = cache.get("hosted:1").expect("cached plan");
        assert_eq!(cached, plan);
        assert!(
            cache
                .get_at("hosted:1", Instant::now() + Duration::from_secs(5))
                .is_none()
        );
    }

    #[test]
    fn invalidate_rejects_inflight_store() {
        let cache = EndpointPlanCache::new(5_000);
        let generation = cache.generation();
        cache.store_if_generation("hosted:1", generation, &[endpoint("a")]);
        cache.invalidate();
        assert!(cache.is_empty());
        assert!(!cache.store_if_generation("hosted:1", generation, &[endpoint("b")]));
        assert!(cache.get("hosted:1").is_none());
    }

    #[test]
    fn disabled_cache_never_stores() {
        let cache = EndpointPlanCache::new(0);
        assert!(!cache.enabled());
        assert!(!cache.store_if_generation("hosted:1", cache.generation(), &[endpoint("a")]));
        assert!(cache.get("hosted:1").is_none());
    }
}
