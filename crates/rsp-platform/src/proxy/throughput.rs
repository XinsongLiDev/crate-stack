//! 慢源吞吐保护：按时间窗口统计上游下载平均速率，低于阈值时中止当前端点。
//!
//! 该模块不持有锁，统计对象由各下载路径在流式读取循环中独立维护。

use std::time::{Duration, Instant};

use rsp_config::ProxyHealthConfig;

/// 慢源错误消息前缀，供各层把 IO 错误还原成可重试的上游错误。
pub const SLOW_SOURCE_MESSAGE_PREFIX: &str = "上游下载速率低于下限: ";

/// 慢源保护策略，由 `[proxy.health]` 配置转换而来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlowSourcePolicy {
    /// 最低平均吞吐（字节/秒）。
    min_bytes_per_second: u64,
    /// 统计窗口长度。
    window: Duration,
}

impl SlowSourcePolicy {
    /// 从代理健康配置生成慢源策略；吞吐阈值或窗口为 0 时禁用。
    pub fn from_health(config: &ProxyHealthConfig) -> Option<Self> {
        if config.slow_source_min_bytes_per_second == 0 || config.slow_source_window_ms == 0 {
            return None;
        }
        Some(Self {
            min_bytes_per_second: config.slow_source_min_bytes_per_second,
            window: Duration::from_millis(config.slow_source_window_ms),
        })
    }

    /// 为一次下载创建独立的吞吐统计对象。
    pub fn guard(&self) -> ThroughputGuard {
        ThroughputGuard::new(*self)
    }
}

/// 单次下载的吞吐统计；每收到一段数据调用一次 `observe`。
#[derive(Debug, Clone, Copy)]
pub struct ThroughputGuard {
    policy: SlowSourcePolicy,
    started: Instant,
    bytes: u64,
}

impl ThroughputGuard {
    /// 以当前时刻开始统计。
    pub fn new(policy: SlowSourcePolicy) -> Self {
        Self {
            policy,
            started: Instant::now(),
            bytes: 0,
        }
    }

    /// 记录本次读取的字节数；窗口结束时低于阈值返回可展示的慢源错误。
    pub fn observe(&mut self, bytes: usize) -> Result<(), String> {
        self.observe_at(bytes, Instant::now())
    }

    fn observe_at(&mut self, bytes: usize, now: Instant) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(bytes as u64);
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed < self.policy.window {
            return Ok(());
        }
        let elapsed_ms = elapsed.as_millis().max(1);
        let scaled = u128::from(self.bytes) * 1000;
        let expected = u128::from(self.policy.min_bytes_per_second) * elapsed_ms;
        if scaled < expected {
            let actual = scaled / elapsed_ms;
            return Err(format!(
                "{SLOW_SOURCE_MESSAGE_PREFIX}{actual} 字节/秒，阈值 {} 字节/秒",
                self.policy.min_bytes_per_second
            ));
        }
        self.started = now;
        self.bytes = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(min_bytes_per_second: u64, window_ms: u64) -> SlowSourcePolicy {
        SlowSourcePolicy {
            min_bytes_per_second,
            window: Duration::from_millis(window_ms),
        }
    }

    fn guard_at(policy: SlowSourcePolicy, started: Instant) -> ThroughputGuard {
        ThroughputGuard {
            policy,
            started,
            bytes: 0,
        }
    }

    #[test]
    fn disabled_policy_is_none() {
        let disabled_by_rate = ProxyHealthConfig {
            slow_source_min_bytes_per_second: 0,
            ..Default::default()
        };
        assert!(SlowSourcePolicy::from_health(&disabled_by_rate).is_none());
        let disabled_by_window = ProxyHealthConfig {
            slow_source_min_bytes_per_second: 1,
            slow_source_window_ms: 0,
            ..Default::default()
        };
        assert!(SlowSourcePolicy::from_health(&disabled_by_window).is_none());
    }

    #[test]
    fn slow_source_is_reported_after_window() {
        let policy = policy(32_768, 30_000);
        let start = Instant::now();
        let mut guard = guard_at(policy, start);
        let now = start + Duration::from_secs(30);
        let error = guard.observe_at(1024, now).expect_err("应判定为慢源");
        assert!(error.starts_with(SLOW_SOURCE_MESSAGE_PREFIX), "{error}");
    }

    #[test]
    fn fast_source_passes_and_resets_window() {
        let policy = policy(32_768, 30_000);
        let start = Instant::now();
        let mut guard = guard_at(policy, start);
        let first = start + Duration::from_secs(30);
        guard.observe_at(2_000_000, first).expect("高于阈值应通过");
        assert_eq!(guard.bytes, 0);
        assert_eq!(guard.started, first);
        let second = start + Duration::from_secs(60);
        guard
            .observe_at(2_000_000, second)
            .expect("第二个窗口同样应通过");
    }

    #[test]
    fn within_window_is_not_judged() {
        let policy = policy(32_768, 30_000);
        let start = Instant::now();
        let mut guard = guard_at(policy, start);
        guard
            .observe_at(1, start + Duration::from_secs(1))
            .expect("窗口内不判定");
        assert_eq!(guard.bytes, 1);
    }
}
