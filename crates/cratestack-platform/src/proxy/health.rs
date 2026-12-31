//! 代理端点运行时健康状态、熔断与排序。
//!
//! 进程内共享的轻量状态：按 `health_key` 记录 EWMA 延迟、连续失败次数与
//! 熔断状态。排序带迟滞：Open / HalfOpen 端点排在最后；Closed 端点按
//! 「连续失败惩罚 + EWMA 延迟」排序，差异在阈值内保持原绑定顺序。
//! 状态只保存在内存中，重启后回到初始 Closed。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cratestack_config::ProxyHealthConfig;

use super::concurrency::health_key;
use super::endpoint::EffectiveProxyEndpoint;
use super::throughput::SlowSourcePolicy;

/// 连续失败一次折算的排序惩罚（毫秒），远大于常见延迟差异。
const FAILURE_PENALTY_MS: f64 = 10_000.0;
/// 慢源失败一次额外增加的排序惩罚（毫秒），让慢源在同轮失败后暂时靠后。
const SLOW_SOURCE_FAILURE_PENALTY_MS: f64 = 20_000.0;
/// 只有足够大的响应才参与吞吐 EWMA，避免小索引文件被延迟污染。
const THROUGHPUT_SAMPLE_MIN_BYTES: u64 = 64 * 1024;
/// 吞吐折算惩罚的参考传输量：256 KiB。
const THROUGHPUT_PENALTY_REFERENCE_BYTES: f64 = 256.0 * 1024.0;
/// 吞吐折算惩罚上限（毫秒）。
const THROUGHPUT_PENALTY_MAX_MS: f64 = 60_000.0;
/// 延迟差异小于该阈值时保持原 priority 顺序，避免频繁抖动。
const SCORE_HYSTERESIS_MS: f64 = 500.0;
/// HalfOpen 探测失败后的最大冷却倍数（相对 `cooldown_ms`）。
const MAX_COOLDOWN_MULTIPLIER: u32 = 8;
/// 404 负缓存条目上限，超出时淘汰最早到期的条目。
const MAX_NOT_FOUND_ENTRIES: usize = 2048;
/// 负缓存键的分隔符，避免端点 key 与上游路径拼接时产生歧义。
const NOT_FOUND_KEY_SEPARATOR: char = '\u{1f}';

/// 熔断状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    /// 正常可用。
    Closed,
    /// 已熔断，冷却期内跳过。
    Open,
    /// 冷却到期，允许一次真实请求探测。
    HalfOpen,
}

/// 单个端点的健康快照（只读展示与测试用）。
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointHealthView {
    /// EWMA 延迟（毫秒），尚未成功过时为 None。
    pub ewma_latency_ms: Option<f64>,
    /// 连续失败次数。
    pub consecutive_failures: u32,
    /// 最近一次失败的错误码（展示用）。
    pub last_failure_category: Option<u16>,
    /// 当前熔断状态。
    pub state: CircuitState,
}

#[derive(Debug, Clone)]
struct EndpointHealth {
    ewma_latency_ms: Option<f64>,
    /// 观测到的响应吞吐（字节/秒），仅在响应体足够大时更新。
    ewma_throughput_bps: Option<f64>,
    consecutive_failures: u32,
    /// 其中由慢源保护中止的失败次数，成功后退零。
    slow_source_failures: u32,
    last_success_at: Option<Instant>,
    last_failure_at: Option<Instant>,
    last_failure_category: Option<u16>,
    state: CircuitState,
    open_until: Option<Instant>,
    current_cooldown_ms: u64,
    probe_in_flight: bool,
    /// 当前探测的序号：仅持有同一序号的 AdmissionGuard 可以在 Drop 时释放探测位，
    /// 避免旧请求的守卫清理掉后续请求新获得的探测位。
    probe_sequence: u64,
    last_probe_at: Option<Instant>,
}

impl EndpointHealth {
    fn closed() -> Self {
        Self {
            ewma_latency_ms: None,
            ewma_throughput_bps: None,
            consecutive_failures: 0,
            slow_source_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            last_failure_category: None,
            state: CircuitState::Closed,
            open_until: None,
            current_cooldown_ms: 0,
            probe_in_flight: false,
            probe_sequence: 0,
            last_probe_at: None,
        }
    }
}

/// 代理端点健康注册表，进程内共享。
#[derive(Debug)]
pub struct ProxyHealthRegistry {
    config: ProxyHealthConfig,
    entries: Mutex<HashMap<String, EndpointHealth>>,
    not_found: Mutex<HashMap<String, Instant>>,
}

/// 一次 `admit` 的凭证：请求结束（包括提前返回、取消或 panic 展开）时自动释放探测位。
#[derive(Debug)]
pub struct AdmissionGuard<'a> {
    registry: &'a ProxyHealthRegistry,
    key: String,
    probe_sequence: Option<u64>,
}

impl Drop for AdmissionGuard<'_> {
    fn drop(&mut self) {
        if let Some(sequence) = self.probe_sequence {
            self.registry.release_probe(&self.key, sequence);
        }
    }
}

impl ProxyHealthRegistry {
    /// 按配置构造空注册表（不占进程级单例，便于测试独立构造）。
    pub fn from_config(config: &ProxyHealthConfig) -> Self {
        Self {
            config: config.clone(),
            entries: Mutex::new(HashMap::new()),
            not_found: Mutex::new(HashMap::new()),
        }
    }

    /// 是否启用健康排序与熔断。
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// 当前配置对应的慢源保护策略；未启用时为 `None`。
    pub fn slow_source_policy(&self) -> Option<SlowSourcePolicy> {
        SlowSourcePolicy::from_health(&self.config)
    }

    /// 该端点该上游路径是否在 404 负缓存有效期内。
    pub fn is_not_found(&self, key: &str, upstream_path: &str) -> bool {
        self.is_not_found_at(key, upstream_path, Instant::now())
    }

    fn is_not_found_at(&self, key: &str, upstream_path: &str, now: Instant) -> bool {
        if self.config.not_found_ttl_ms == 0 {
            return false;
        }
        let cache_key = not_found_key(key, upstream_path);
        self.not_found
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&cache_key)
            .is_some_and(|expires_at| *expires_at > now)
    }

    /// 记录一次 404 负缓存；TTL 为 0 或过期时间溢出时不写入。
    pub fn record_not_found(&self, key: &str, upstream_path: &str) {
        self.record_not_found_at(key, upstream_path, Instant::now());
    }

    fn record_not_found_at(&self, key: &str, upstream_path: &str, now: Instant) {
        if self.config.not_found_ttl_ms == 0 {
            return;
        }
        let Some(expires_at) = now.checked_add(Duration::from_millis(self.config.not_found_ttl_ms))
        else {
            return;
        };
        let cache_key = not_found_key(key, upstream_path);
        let mut entries = self
            .not_found
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, until| *until > now);
        if entries.len() >= MAX_NOT_FOUND_ENTRIES {
            let oldest = entries
                .iter()
                .min_by_key(|(_, until)| **until)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                entries.remove(&oldest);
            }
        }
        entries.insert(cache_key, expires_at);
    }

    /// 上游成功返回后清除该端点该路径的 404 负缓存。
    pub fn clear_not_found(&self, key: &str, upstream_path: &str) {
        let cache_key = not_found_key(key, upstream_path);
        self.not_found
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&cache_key);
    }

    /// 手动重试失败文件时，清除这些路径在所有端点上的 404 负缓存。
    ///
    /// 负缓存只保存「端点 + 上游路径」，这里按路径后缀匹配，让下一次下载重新试探
    /// 各代理；若仍返回 404 会再次写入缓存，不影响其他无关路径。
    pub fn clear_not_found_for_paths(&self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let suffixes: Vec<String> = paths
            .iter()
            .map(|path| format!("{NOT_FOUND_KEY_SEPARATOR}{path}"))
            .collect();
        let mut entries = self
            .not_found
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stale: Vec<String> = entries
            .keys()
            .filter(|key| suffixes.iter().any(|suffix| key.ends_with(suffix)))
            .cloned()
            .collect();
        for key in stale {
            entries.remove(&key);
        }
    }

    /// 按健康状态重排候选端点；禁用时保持原顺序。
    ///
    /// 使用稳定排序：Open / HalfOpen 端点排到 Closed 端点之后，Closed 端点内
    /// 按分数排序，分数差异在迟滞阈值内保持原 priority 顺序。
    pub fn sort_endpoints(&self, endpoints: &mut [EffectiveProxyEndpoint]) {
        self.sort_endpoints_at(endpoints, Instant::now());
    }

    fn sort_endpoints_at(&self, endpoints: &mut [EffectiveProxyEndpoint], now: Instant) {
        if !self.config.enabled {
            return;
        }
        let keys = endpoints.iter().map(health_key).collect::<Vec<_>>();
        let scores = {
            let entries = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            keys.iter()
                .map(|key| score_of(entries.get(key), now))
                .collect::<Vec<_>>()
        };
        let mut order = (0..endpoints.len()).collect::<Vec<_>>();
        // 先按「是否不健康、分数、原序号」做严格全序排序，保证比较关系可传递；
        // 迟滞在排序后按分数聚类处理：相邻分数差不超过阈值视为同一簇，簇内恢复原优先级顺序。
        order.sort_by(|left, right| {
            let (left_unhealthy, left_score) = scores[*left];
            let (right_unhealthy, right_score) = scores[*right];
            left_unhealthy
                .cmp(&right_unhealthy)
                .then_with(|| left_score.total_cmp(&right_score))
                .then_with(|| left.cmp(right))
        });
        let mut clustered: Vec<usize> = Vec::with_capacity(order.len());
        let mut start = 0;
        while start < order.len() {
            let mut end = start + 1;
            let (base_unhealthy, mut previous_score) = scores[order[start]];
            while end < order.len() {
                let (unhealthy, score) = scores[order[end]];
                if unhealthy != base_unhealthy || base_unhealthy {
                    break;
                }
                if (score - previous_score).abs() > SCORE_HYSTERESIS_MS {
                    break;
                }
                previous_score = score;
                end += 1;
            }
            let mut cluster = order[start..end].to_vec();
            cluster.sort_unstable();
            clustered.extend(cluster);
            start = end;
        }
        let mut reordered = Vec::with_capacity(endpoints.len());
        for index in clustered {
            reordered.push(endpoints[index].clone());
        }
        for (slot, endpoint) in endpoints.iter_mut().zip(reordered) {
            *slot = endpoint;
        }
    }

    /// 判断该端点本次是否允许发起真实请求。
    ///
    /// 返回的 `AdmissionGuard` 必须活到本次请求结束；探测请求的守卫在 Drop 时释放探测位。
    /// 调用方不要只保留布尔值，否则探测位会在获取后立即释放。
    ///
    /// - Closed：允许，返回非探测守卫；
    /// - Open：冷却未到期跳过，到期后转 HalfOpen 并放行一次探测；
    /// - HalfOpen：探测进行中或距离上次探测不足 `probe_interval_ms` 时跳过。
    pub fn admit(&self, key: &str) -> Option<AdmissionGuard<'_>> {
        self.admit_at(key, Instant::now())
    }

    fn admit_at(&self, key: &str, now: Instant) -> Option<AdmissionGuard<'_>> {
        if !self.config.enabled {
            return Some(AdmissionGuard {
                registry: self,
                key: key.to_owned(),
                probe_sequence: None,
            });
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let health = entries
            .entry(key.to_owned())
            .or_insert_with(EndpointHealth::closed);
        let probe_sequence = match health.state {
            CircuitState::Closed => None,
            CircuitState::Open => {
                let ready = health.open_until.is_none_or(|until| now >= until);
                if !ready {
                    return None;
                }
                health.state = CircuitState::HalfOpen;
                Some(next_probe_sequence(health))
            }
            CircuitState::HalfOpen => {
                if health.probe_in_flight {
                    return None;
                }
                let interval_ok = health.last_probe_at.is_none_or(|at| {
                    now.duration_since(at) >= Duration::from_millis(self.config.probe_interval_ms)
                });
                if !interval_ok {
                    return None;
                }
                Some(next_probe_sequence(health))
            }
        };
        if probe_sequence.is_some() {
            health.last_probe_at = Some(now);
        }
        Some(AdmissionGuard {
            registry: self,
            key: key.to_owned(),
            probe_sequence,
        })
    }

    /// 仅当探测位仍属于该序号时释放，防止旧守卫清理新探测。
    fn release_probe(&self, key: &str, sequence: u64) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(health) = entries.get_mut(key)
            && health.probe_in_flight
            && health.probe_sequence == sequence
        {
            health.probe_in_flight = false;
        }
    }

    /// 记录一次端点失败，但跳过不代表端点故障的错误。
    ///
    /// 上游返回 404（`ArtifactFileNotFound`）说明端点本身可达，只是该路径不存在；
    /// 「代理上游未配置」属于配置缺失。把它们计入熔断会让一次正常的「文件不存在」
    /// 或可选 sidecar 缺失拖垮整个端点，因此只有真正的上游错误才累计连续失败。
    /// 调用方应持有 `admit` 返回的 `AdmissionGuard`，被跳过的错误由守卫 Drop 释放探测位。
    pub fn record_failure_for_error(&self, key: &str, code: cratestack_common::ErrorCode) {
        self.record_failure_for_error_at(key, code, Instant::now());
    }

    fn record_failure_for_error_at(
        &self,
        key: &str,
        code: cratestack_common::ErrorCode,
        now: Instant,
    ) {
        self.record_failure_with_slow_source_at(key, code, false, now);
    }

    /// 记录一次上游失败；slow_source 为真时额外累计慢源失败惩罚，
    /// 让低吞吐源在后续排序中靠后，但 404 等非端点故障仍不计入。
    pub fn record_failure_with_slow_source(
        &self,
        key: &str,
        code: cratestack_common::ErrorCode,
        slow_source: bool,
    ) {
        self.record_failure_with_slow_source_at(key, code, slow_source, Instant::now());
    }

    fn record_failure_with_slow_source_at(
        &self,
        key: &str,
        code: cratestack_common::ErrorCode,
        slow_source: bool,
        now: Instant,
    ) {
        if matches!(
            code,
            cratestack_common::ErrorCode::ArtifactFileNotFound
                | cratestack_common::ErrorCode::CargoRepositoryZipMissingEntry
                | cratestack_common::ErrorCode::CargoExportFileNameInvalid
                | cratestack_common::ErrorCode::ValidationFailed
        ) {
            return;
        }
        self.record_failure_internal(key, code.as_code(), slow_source, now);
    }

    /// 记录一次成功：更新 EWMA 延迟，清零连续失败与慢源失败并恢复 Closed。
    pub fn record_success(&self, key: &str, latency: Duration) {
        self.record_success_metrics(key, latency, 0);
    }

    /// 记录一次成功并附带响应字节数：响应体足够大时同步更新吞吐 EWMA，
    /// 用于把低吞吐源排到更快的源之后。
    pub fn record_success_metrics(&self, key: &str, latency: Duration, bytes: u64) {
        self.record_success_metrics_at(key, latency, bytes, Instant::now());
    }

    fn record_success_metrics_at(&self, key: &str, latency: Duration, bytes: u64, now: Instant) {
        if !self.config.enabled {
            return;
        }
        let latency_ms = latency.as_secs_f64() * 1000.0;
        // 吞吐量只用于健康评分，字节数与耗时转 f64 允许统计精度损失。
        let throughput_sample = (bytes >= THROUGHPUT_SAMPLE_MIN_BYTES)
            .then(|| bytes as f64 / latency.as_secs_f64().max(0.001));
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let health = entries
            .entry(key.to_owned())
            .or_insert_with(EndpointHealth::closed);
        let alpha = self.config.ewma_alpha.clamp(0.0, 1.0);
        health.ewma_latency_ms = Some(match health.ewma_latency_ms {
            Some(previous) => previous + alpha * (latency_ms - previous),
            None => latency_ms,
        });
        if let Some(sample) = throughput_sample {
            health.ewma_throughput_bps = Some(match health.ewma_throughput_bps {
                Some(previous) => previous + alpha * (sample - previous),
                None => sample,
            });
        }
        health.consecutive_failures = 0;
        health.slow_source_failures = 0;
        health.last_success_at = Some(now);
        health.state = CircuitState::Closed;
        health.open_until = None;
        health.current_cooldown_ms = 0;
        // 探测位只能由持有对应序号的 AdmissionGuard 在 Drop 时释放。
    }

    /// 记录一次失败：累加连续失败，达到阈值或 HalfOpen 探测失败时熔断。
    pub fn record_failure(&self, key: &str, category: u16) {
        self.record_failure_at(key, category, Instant::now());
    }

    fn record_failure_at(&self, key: &str, category: u16, now: Instant) {
        self.record_failure_internal(key, category, false, now);
    }

    fn record_failure_internal(&self, key: &str, category: u16, slow_source: bool, now: Instant) {
        if !self.config.enabled {
            return;
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let health = entries
            .entry(key.to_owned())
            .or_insert_with(EndpointHealth::closed);
        health.consecutive_failures = health.consecutive_failures.saturating_add(1);
        if slow_source {
            health.slow_source_failures = health.slow_source_failures.saturating_add(1);
        }
        health.last_failure_at = Some(now);
        health.last_failure_category = Some(category);
        match health.state {
            CircuitState::HalfOpen => {
                // 探测失败：重新 Open，并延长冷却（封顶 MAX_COOLDOWN_MULTIPLIER 倍）。
                let base = self.config.cooldown_ms.max(1);
                let next = health
                    .current_cooldown_ms
                    .saturating_mul(2)
                    .min(base.saturating_mul(u64::from(MAX_COOLDOWN_MULTIPLIER)))
                    .max(base);
                health.current_cooldown_ms = next;
                health.state = CircuitState::Open;
                health.open_until = Some(now + Duration::from_millis(next));
            }
            CircuitState::Closed => {
                if health.consecutive_failures >= self.config.failure_threshold {
                    let cooldown = self.config.cooldown_ms.max(1);
                    health.current_cooldown_ms = cooldown;
                    health.state = CircuitState::Open;
                    health.open_until = Some(now + Duration::from_millis(cooldown));
                }
            }
            CircuitState::Open => {
                // Open 期间只记录失败，不重置冷却。
            }
        }
    }

    /// 读取某端点的熔断状态；未知端点视为 Closed。
    pub fn state(&self, key: &str) -> CircuitState {
        self.state_at(key, Instant::now())
    }

    fn state_at(&self, key: &str, now: Instant) -> CircuitState {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(health) = entries.get(key) else {
            return CircuitState::Closed;
        };
        if health.state == CircuitState::Open && health.open_until.is_some_and(|until| now >= until)
        {
            // 仅展示用：冷却已到期视为 HalfOpen，不改变内部探测占用。
            CircuitState::HalfOpen
        } else {
            health.state
        }
    }

    /// 读取某端点的健康快照。
    pub fn view(&self, key: &str) -> Option<EndpointHealthView> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.get(key).map(|health| EndpointHealthView {
            ewma_latency_ms: health.ewma_latency_ms,
            consecutive_failures: health.consecutive_failures,
            last_failure_category: health.last_failure_category,
            state: health.state,
        })
    }
}

fn not_found_key(key: &str, upstream_path: &str) -> String {
    format!("{key}{NOT_FOUND_KEY_SEPARATOR}{upstream_path}")
}

fn next_probe_sequence(health: &mut EndpointHealth) -> u64 {
    health.probe_sequence = health.probe_sequence.wrapping_add(1);
    health.probe_in_flight = true;
    health.probe_sequence
}

fn score_of(health: Option<&EndpointHealth>, now: Instant) -> (bool, f64) {
    let Some(health) = health else {
        return (false, 0.0);
    };
    let unhealthy = match health.state {
        CircuitState::Closed => false,
        CircuitState::Open => health.open_until.is_none_or(|until| now < until),
        CircuitState::HalfOpen => true,
    };
    let throughput_penalty_ms = health
        .ewma_throughput_bps
        .map(|rate| {
            if rate <= 0.0 {
                THROUGHPUT_PENALTY_MAX_MS
            } else {
                (THROUGHPUT_PENALTY_REFERENCE_BYTES * 1000.0 / rate).min(THROUGHPUT_PENALTY_MAX_MS)
            }
        })
        .unwrap_or(0.0);
    // 失败计数与延迟转 f64 仅用于评分排序，不做持久化或精确计数。
    let score = health.consecutive_failures as f64 * FAILURE_PENALTY_MS
        + health.slow_source_failures as f64 * SLOW_SOURCE_FAILURE_PENALTY_MS
        + health.ewma_latency_ms.unwrap_or(0.0)
        + throughput_penalty_ms;
    (unhealthy, score)
}

#[cfg(test)]
mod tests {
    use cratestack_config::ProxyHealthConfig;

    use super::*;
    use crate::proxy::endpoint::EffectiveProxyEndpoint;
    use crate::proxy::model::ProxyEndpointKind;

    fn endpoint(id: i64, priority: i32, root: &str) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            proxy_repository_id: Some(id),
            proxy_code: Some(format!("proxy-{id}")),
            endpoint_kind: ProxyEndpointKind::CargoCrates.code(),
            upstream_root: Some(root.to_owned()),
            binding_priority: Some(priority),
            ..Default::default()
        }
    }

    fn config() -> ProxyHealthConfig {
        ProxyHealthConfig {
            failure_threshold: 2,
            cooldown_ms: 60_000,
            probe_interval_ms: 1_000,
            ..Default::default()
        }
    }

    #[test]
    fn failure_threshold_opens_circuit() {
        let registry = ProxyHealthRegistry::from_config(&config());
        let key = "id:1";
        registry.record_failure(key, 50203);
        assert_eq!(registry.state(key), CircuitState::Closed);
        registry.record_failure(key, 50203);
        assert_eq!(registry.state(key), CircuitState::Open);
        assert!(registry.admit(key).is_none(), "冷却期内必须跳过");
        assert_eq!(
            registry.view(key).map(|view| view.consecutive_failures),
            Some(2)
        );
    }

    #[test]
    fn circuit_isolated_by_endpoint_kind_and_root() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 60_000,
            ..Default::default()
        });
        let index = EffectiveProxyEndpoint {
            endpoint_kind: ProxyEndpointKind::CargoIndex.code(),
            ..endpoint(1, 1, "https://mirror.example")
        };
        let crates = endpoint(1, 1, "https://mirror.example");
        let other_root = endpoint(1, 1, "https://other.example");
        registry.record_failure(&health_key(&index), 50203);
        assert_eq!(registry.state(&health_key(&index)), CircuitState::Open);
        assert_eq!(registry.state(&health_key(&crates)), CircuitState::Closed);
        assert_eq!(
            registry.state(&health_key(&other_root)),
            CircuitState::Closed
        );
    }

    #[test]
    fn success_closes_circuit_and_updates_ewma() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig::default());
        let key = "id:1";
        registry.record_success(key, Duration::from_millis(100));
        registry.record_success(key, Duration::from_millis(300));
        let view = registry.view(key).expect("health view");
        assert_eq!(view.state, CircuitState::Closed);
        assert_eq!(view.consecutive_failures, 0);
        assert!(view.ewma_latency_ms.expect("latency") > 100.0);
    }

    #[test]
    fn throughput_metrics_rank_faster_source_before_slower_source() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig::default());
        let first = endpoint(1, 1, "https://slow.example");
        let second = endpoint(2, 2, "https://fast.example");
        // 相同延迟下，首个端点响应体更小、吞吐更低，应被排到后面。
        registry.record_success_metrics(&health_key(&first), Duration::from_secs(1), 128 * 1024);
        registry.record_success_metrics(
            &health_key(&second),
            Duration::from_secs(1),
            2 * 1024 * 1024,
        );
        let mut endpoints = vec![first, second.clone()];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(
            health_key(&endpoints[0]),
            health_key(&second),
            "低吞吐端点排后"
        );
    }

    #[test]
    fn small_responses_do_not_affect_throughput_scoring() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig::default());
        let key = "id:1";
        registry.record_success_metrics(key, Duration::from_millis(50), 1024);
        let entries = registry.entries.lock().expect("health entries");
        assert!(entries[key].ewma_throughput_bps.is_none());
        assert!(entries[key].ewma_latency_ms.is_some());
    }

    #[test]
    fn slow_source_failure_penalizes_endpoint_ranking() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig::default());
        let first = endpoint(1, 1, "https://slow.example");
        let second = endpoint(2, 2, "https://fast.example");
        let key_first = health_key(&first);
        registry.record_success(&key_first, Duration::from_millis(100));
        registry.record_success(&health_key(&second), Duration::from_millis(100));
        registry.record_failure_with_slow_source(
            &key_first,
            cratestack_common::ErrorCode::ProxyUpstreamError,
            true,
        );
        let mut endpoints = vec![first, second.clone()];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(
            health_key(&endpoints[0]),
            health_key(&second),
            "慢源失败端点排后"
        );

        registry.record_success(&key_first, Duration::from_millis(100));
        let mut endpoints = vec![
            endpoint(1, 1, "https://slow.example"),
            endpoint(2, 2, "https://fast.example"),
        ];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(health_key(&endpoints[0]), key_first, "成功清零慢源失败惩罚");
    }

    #[test]
    fn open_transitions_to_half_open_after_cooldown() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 1,
            probe_interval_ms: 0,
            ..Default::default()
        });
        let key = "id:1";
        let start = Instant::now();
        registry.record_failure_at(key, 50203, start);
        assert_eq!(registry.state_at(key, start), CircuitState::Open);
        let after_cooldown = start + Duration::from_millis(2);
        let probe = registry
            .admit_at(key, after_cooldown)
            .expect("冷却到期后允许一次探测");
        assert!(
            registry.admit_at(key, after_cooldown).is_none(),
            "探测进行中不得并发放行"
        );
        drop(probe);
        assert!(
            registry.admit_at(key, after_cooldown).is_some(),
            "守卫 Drop 后释放探测位，允许下一次探测"
        );
    }

    #[test]
    fn half_open_failure_reopens_with_longer_cooldown() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 1,
            probe_interval_ms: 1,
            ..Default::default()
        });
        let key = "id:1";
        let start = Instant::now();
        registry.record_failure_at(key, 50203, start);
        let after_cooldown = start + Duration::from_millis(2);
        let probe = registry
            .admit_at(key, after_cooldown)
            .expect("冷却到期后允许探测");
        registry.record_failure_at(key, 50203, after_cooldown);
        assert_eq!(registry.state_at(key, after_cooldown), CircuitState::Open);
        assert!(
            registry.admit_at(key, after_cooldown).is_none(),
            "探测失败后重新进入冷却"
        );
        drop(probe);
    }

    #[test]
    fn sorting_puts_open_last_and_respects_hysteresis() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig::default());
        let first = endpoint(1, 1, "https://a.example");
        let second = endpoint(2, 2, "https://b.example");
        let key_first = health_key(&first);
        registry.record_success(&key_first, Duration::from_millis(100));
        registry.record_success(&health_key(&second), Duration::from_millis(350));
        let mut endpoints = vec![first.clone(), second.clone()];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(
            health_key(&endpoints[0]),
            key_first,
            "延迟差在迟滞阈值内保持原顺序"
        );

        registry.record_success(&health_key(&second), Duration::from_millis(2_000));
        let mut endpoints = vec![first.clone(), second.clone()];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(health_key(&endpoints[0]), key_first, "慢端点排后");

        registry.record_failure(&key_first, 50203);
        registry.record_failure(&key_first, 50203);
        registry.record_failure(&key_first, 50203);
        let mut endpoints = vec![first.clone(), second.clone()];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(
            health_key(&endpoints[0]),
            health_key(&second),
            "Open 端点排到最后"
        );
    }

    #[test]
    fn local_validation_errors_do_not_open_circuit() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            ..Default::default()
        });
        let key = "id:1";
        registry.record_failure_for_error(key, cratestack_common::ErrorCode::ArtifactFileNotFound);
        assert_eq!(registry.state(key), CircuitState::Closed);
        registry.record_failure_for_error(
            key,
            cratestack_common::ErrorCode::CargoRepositoryZipMissingEntry,
        );
        assert_eq!(registry.state(key), CircuitState::Closed);
        registry.record_failure_for_error(
            key,
            cratestack_common::ErrorCode::CargoExportFileNameInvalid,
        );
        assert_eq!(registry.state(key), CircuitState::Closed);
        registry.record_failure_for_error(key, cratestack_common::ErrorCode::ProxyUpstreamError);
        assert_eq!(registry.state(key), CircuitState::Open);
    }

    #[test]
    fn disabled_registry_keeps_order_and_allows_all() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            enabled: false,
            ..Default::default()
        });
        let first = endpoint(1, 1, "https://a.example");
        let second = endpoint(2, 2, "https://b.example");
        let mut endpoints = vec![first, second];
        registry.sort_endpoints(&mut endpoints);
        assert_eq!(
            health_key(&endpoints[0]),
            "id:1|kind=2|root=https://a.example"
        );
        assert!(registry.admit(&health_key(&endpoints[0])).is_some());
    }

    #[test]
    fn not_found_error_releases_half_open_probe_position() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 1,
            probe_interval_ms: 0,
            ..Default::default()
        });
        let key = "id:1";
        let start = Instant::now();
        registry.record_failure_at(key, 50203, start);
        let after_cooldown = start + Duration::from_millis(2);
        let probe = registry
            .admit_at(key, after_cooldown)
            .expect("冷却到期后允许探测");
        registry.record_failure_for_error_at(
            key,
            cratestack_common::ErrorCode::ArtifactFileNotFound,
            after_cooldown,
        );
        assert_eq!(
            registry.state_at(key, after_cooldown),
            CircuitState::HalfOpen,
            "404 表示端点可达，不重新熔断"
        );
        assert!(
            registry.admit_at(key, after_cooldown).is_none(),
            "404 结果被忽略时探测位仍由当前守卫占用"
        );
        drop(probe);
        assert!(
            registry.admit_at(key, after_cooldown).is_some(),
            "404 完成后守卫 Drop 必须释放探测位"
        );
    }

    #[test]
    fn stale_completion_does_not_clear_newer_probe_slot() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 1,
            probe_interval_ms: 0,
            ..Default::default()
        });
        let key = "id:1";
        let start = Instant::now();
        registry.record_failure_at(key, 50203, start);
        let first_at = start + Duration::from_millis(2);
        let stale_probe = registry.admit_at(key, first_at).expect("第一次探测");
        registry.record_failure_at(key, 50203, first_at);
        let second_at = first_at + Duration::from_millis(2);
        let new_probe = registry.admit_at(key, second_at).expect("第二次探测");
        registry.record_success_metrics_at(key, Duration::from_millis(5), 0, second_at);
        let entries = registry.entries.lock().expect("health entries");
        assert!(entries[key].probe_in_flight, "旧请求成功不得清除新探测位");
        assert_eq!(entries[key].probe_sequence, 2);
        drop(entries);
        drop(stale_probe);
        let entries = registry.entries.lock().expect("health entries");
        assert!(entries[key].probe_in_flight, "旧守卫 Drop 不得清理新探测位");
        assert_eq!(entries[key].probe_sequence, 2);
        drop(entries);
        drop(new_probe);
        let entries = registry.entries.lock().expect("health entries");
        assert!(
            !entries[key].probe_in_flight,
            "持有新序号的守卫 Drop 后释放探测位"
        );
    }

    #[test]
    fn stale_probe_guard_does_not_release_new_probe() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            failure_threshold: 1,
            cooldown_ms: 1,
            probe_interval_ms: 0,
            ..Default::default()
        });
        let key = "id:1";
        let start = Instant::now();
        registry.record_failure_at(key, 50203, start);
        let first_probe_at = start + Duration::from_millis(2);
        let stale_probe = registry.admit_at(key, first_probe_at).expect("第一次探测");
        registry.record_failure_at(key, 50203, first_probe_at);
        let second_probe_at = first_probe_at + Duration::from_millis(2);
        let new_probe = registry
            .admit_at(key, second_probe_at)
            .expect("冷却到期后的第二次探测");
        drop(stale_probe);
        assert!(
            registry.admit_at(key, second_probe_at).is_none(),
            "旧守卫不得清理新请求已占用的探测位"
        );
        drop(new_probe);
    }

    #[test]
    fn not_found_cache_is_scoped_by_endpoint_and_path() {
        let registry = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            not_found_ttl_ms: 60_000,
            ..Default::default()
        });
        registry.record_not_found("id:1", "dist/old.tar.xz");
        assert!(registry.is_not_found("id:1", "dist/old.tar.xz"));
        assert!(
            !registry.is_not_found("id:2", "dist/old.tar.xz"),
            "不同代理互不影响"
        );
        assert!(
            !registry.is_not_found("id:1", "dist/new.tar.xz"),
            "不同路径互不影响"
        );
        registry.clear_not_found("id:1", "dist/old.tar.xz");
        assert!(!registry.is_not_found("id:1", "dist/old.tar.xz"));

        registry.record_not_found("id:1", "dist/old.tar.xz");
        registry.record_not_found("id:2", "dist/old.tar.xz");
        registry.record_not_found("id:1", "dist/keep.tar.xz");
        registry.clear_not_found_for_paths(&["dist/old.tar.xz".to_owned()]);
        assert!(!registry.is_not_found("id:1", "dist/old.tar.xz"));
        assert!(!registry.is_not_found("id:2", "dist/old.tar.xz"));
        assert!(
            registry.is_not_found("id:1", "dist/keep.tar.xz"),
            "手动重试只清除失败文件路径，不影响其他路径"
        );
    }

    #[test]
    fn not_found_cache_expires_and_can_be_disabled() {
        let expiring = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            not_found_ttl_ms: 1,
            ..Default::default()
        });
        let start = Instant::now();
        expiring.record_not_found_at("id:1", "dist/old.tar.xz", start);
        assert!(expiring.is_not_found_at("id:1", "dist/old.tar.xz", start));
        assert!(
            !expiring.is_not_found_at("id:1", "dist/old.tar.xz", start + Duration::from_millis(2)),
            "过期后应重新回源"
        );
        let disabled = ProxyHealthRegistry::from_config(&ProxyHealthConfig {
            not_found_ttl_ms: 0,
            ..Default::default()
        });
        disabled.record_not_found("id:1", "dist/old.tar.xz");
        assert!(!disabled.is_not_found("id:1", "dist/old.tar.xz"));
    }
}
