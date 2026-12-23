//! 管理端登录失败限流与渐进延迟。
//!
//! 键为“客户端 IP + 归一化用户名”，状态保存在进程内内存中：多实例部署重启即清零，
//! 需要跨实例限流时应在反向代理或网关层实现。限流器只做同步状态检查与记录，不等待
//! 异步操作；调用方根据返回值在锁外执行延迟。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 失败计数的滚动时间窗口：超过窗口未再失败即清零。
pub const LOGIN_FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
/// 同一 IP + 用户名连续失败达到该次数后锁定。
pub const LOGIN_LOCK_THRESHOLD: u32 = 5;
/// 渐进延迟的起始值：第 1 次失败后的下一次尝试等待该时长。
pub const LOGIN_BASE_DELAY: Duration = Duration::from_millis(100);
/// 渐进延迟的上限。
pub const LOGIN_MAX_DELAY: Duration = Duration::from_secs(2);
/// 达到失败阈值后的锁定时长。
pub const LOGIN_LOCK_DURATION: Duration = Duration::from_secs(5 * 60);
/// 进程内最多跟踪的键数，避免随机用户名请求耗尽内存。
pub const MAX_TRACKED_LOGIN_KEYS: usize = 4096;

/// 限流策略参数，默认值取模块常量；测试可注入更短的时间窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginThrottlePolicy {
    pub failure_window: Duration,
    pub lock_threshold: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub lock_duration: Duration,
}

impl Default for LoginThrottlePolicy {
    fn default() -> Self {
        Self {
            failure_window: LOGIN_FAILURE_WINDOW,
            lock_threshold: LOGIN_LOCK_THRESHOLD,
            base_delay: LOGIN_BASE_DELAY,
            max_delay: LOGIN_MAX_DELAY,
            lock_duration: LOGIN_LOCK_DURATION,
        }
    }
}

/// 登录尝试检查结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginThrottleDecision {
    /// 允许继续认证；delay 为本次尝试前的渐进等待时长。
    Allowed { delay: Duration },
    /// 当前键处于锁定状态，retry_after 为剩余锁定时间。
    Locked { retry_after: Duration },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LoginAttemptKey {
    client_ip: String,
    username: String,
}

impl LoginAttemptKey {
    fn new(client_ip: &str, username: &str) -> Self {
        Self {
            client_ip: client_ip.trim().to_owned(),
            username: username.trim().to_ascii_lowercase(),
        }
    }
}

#[derive(Debug)]
struct LoginAttemptState {
    failures: u32,
    last_failure: Instant,
    locked_until: Option<Instant>,
}

/// 管理端登录限流器。
#[derive(Debug)]
pub struct AdminLoginLimiter {
    policy: LoginThrottlePolicy,
    attempts: Mutex<HashMap<LoginAttemptKey, LoginAttemptState>>,
}

impl Default for AdminLoginLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl AdminLoginLimiter {
    /// 使用默认策略构造。
    pub fn new() -> Self {
        Self::with_policy(LoginThrottlePolicy::default())
    }

    /// 使用指定策略构造。
    pub fn with_policy(policy: LoginThrottlePolicy) -> Self {
        Self {
            policy,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    /// 检查本次登录尝试是否允许及是否需要渐进延迟。
    ///
    /// 返回的守卫已释放，调用方可以安全地跨 .await 等待延迟。
    pub fn check(&self, client_ip: &str, username: &str, now: Instant) -> LoginThrottleDecision {
        let key = LoginAttemptKey::new(client_ip, username);
        let mut attempts = self.lock_attempts();
        let Some(state) = attempts.get_mut(&key) else {
            return LoginThrottleDecision::Allowed {
                delay: Duration::ZERO,
            };
        };
        if let Some(until) = state.locked_until {
            if until > now {
                return LoginThrottleDecision::Locked {
                    retry_after: until.saturating_duration_since(now),
                };
            }
            attempts.remove(&key);
            return LoginThrottleDecision::Allowed {
                delay: Duration::ZERO,
            };
        }
        if now.saturating_duration_since(state.last_failure) >= self.policy.failure_window {
            attempts.remove(&key);
            return LoginThrottleDecision::Allowed {
                delay: Duration::ZERO,
            };
        }
        LoginThrottleDecision::Allowed {
            delay: self.progressive_delay(state.failures),
        }
    }

    /// 记录一次认证失败；达到阈值时立即进入锁定。
    pub fn record_failure(&self, client_ip: &str, username: &str, now: Instant) {
        let key = LoginAttemptKey::new(client_ip, username);
        let mut attempts = self.lock_attempts();
        if !attempts.contains_key(&key) && attempts.len() >= MAX_TRACKED_LOGIN_KEYS {
            self.prune_locked(&mut attempts, now, Some(&key));
        }
        let state = attempts.entry(key).or_insert_with(|| LoginAttemptState {
            failures: 0,
            last_failure: now,
            locked_until: None,
        });
        if state.locked_until.is_some_and(|until| until <= now)
            || now.saturating_duration_since(state.last_failure) >= self.policy.failure_window
        {
            state.failures = 0;
            state.locked_until = None;
        }
        state.failures = state.failures.saturating_add(1);
        state.last_failure = now;
        if state.failures >= self.policy.lock_threshold {
            state.locked_until = Some(now + self.policy.lock_duration);
        }
    }

    /// 登录成功后清除该键的全部失败记录。
    pub fn record_success(&self, client_ip: &str, username: &str) {
        let key = LoginAttemptKey::new(client_ip, username);
        self.lock_attempts().remove(&key);
    }

    fn progressive_delay(&self, failures: u32) -> Duration {
        if failures == 0 {
            return Duration::ZERO;
        }
        let exponent = failures.saturating_sub(1).min(10);
        let multiplier = 1u32 << exponent;
        self.policy
            .base_delay
            .saturating_mul(multiplier)
            .min(self.policy.max_delay)
    }

    fn prune_locked(
        &self,
        attempts: &mut HashMap<LoginAttemptKey, LoginAttemptState>,
        now: Instant,
        keep: Option<&LoginAttemptKey>,
    ) {
        let window = self.policy.failure_window;
        attempts.retain(|key, state| {
            if Some(key) == keep {
                return true;
            }
            let locked = state.locked_until.is_some_and(|until| until > now);
            locked || now.saturating_duration_since(state.last_failure) < window
        });
        if attempts.len() < MAX_TRACKED_LOGIN_KEYS {
            return;
        }
        let oldest = attempts
            .iter()
            .filter(|(_, state)| state.locked_until.is_none())
            .min_by_key(|(_, state)| state.last_failure)
            .or_else(|| attempts.iter().min_by_key(|(_, state)| state.last_failure))
            .map(|(key, _)| key.clone());
        if let Some(oldest) = oldest {
            attempts.remove(&oldest);
        }
    }

    fn lock_attempts(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<LoginAttemptKey, LoginAttemptState>> {
        match self.attempts.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short_policy() -> LoginThrottlePolicy {
        LoginThrottlePolicy {
            failure_window: Duration::from_secs(5),
            lock_threshold: 3,
            base_delay: Duration::from_millis(10),
            max_delay: Duration::from_millis(20),
            lock_duration: Duration::from_millis(80),
        }
    }

    #[test]
    fn progressive_delay_grows_then_locks_and_recovers() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let start = Instant::now();
        assert_eq!(
            limiter.check("192.0.2.10", "alice", start),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );
        limiter.record_failure("192.0.2.10", "alice", start);
        assert_eq!(
            limiter.check("192.0.2.10", "alice", start),
            LoginThrottleDecision::Allowed {
                delay: Duration::from_millis(10)
            }
        );
        limiter.record_failure("192.0.2.10", "alice", start);
        assert_eq!(
            limiter.check("192.0.2.10", "alice", start),
            LoginThrottleDecision::Allowed {
                delay: Duration::from_millis(20)
            }
        );
        limiter.record_failure("192.0.2.10", "alice", start);
        match limiter.check("192.0.2.10", "alice", start) {
            LoginThrottleDecision::Locked { retry_after } => {
                assert!(retry_after > Duration::ZERO);
                assert!(retry_after <= Duration::from_millis(80));
            }
            other => panic!("应处于锁定状态，实际为 {other:?}"),
        }
        let after_lock = start + Duration::from_millis(81);
        assert_eq!(
            limiter.check("192.0.2.10", "alice", after_lock),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );
    }

    #[test]
    fn success_and_window_expiry_reset_failures() {
        let policy = LoginThrottlePolicy {
            failure_window: Duration::from_millis(40),
            ..short_policy()
        };
        let limiter = AdminLoginLimiter::with_policy(policy);
        let start = Instant::now();
        limiter.record_failure("192.0.2.11", "bob", start);
        limiter.record_failure("192.0.2.11", "bob", start);
        assert!(matches!(
            limiter.check("192.0.2.11", "bob", start),
            LoginThrottleDecision::Allowed { delay } if delay > Duration::ZERO
        ));
        limiter.record_success("192.0.2.11", "bob");
        assert_eq!(
            limiter.check("192.0.2.11", "bob", start),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );

        limiter.record_failure("192.0.2.11", "bob", start);
        let after_window = start + Duration::from_millis(41);
        assert_eq!(
            limiter.check("192.0.2.11", "bob", after_window),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );
    }

    #[test]
    fn keys_are_scoped_by_ip_and_normalized_username() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let now = Instant::now();
        for _ in 0..3 {
            limiter.record_failure("192.0.2.20", "ALICE", now);
        }
        assert!(matches!(
            limiter.check("192.0.2.20", " alice ", now),
            LoginThrottleDecision::Locked { .. }
        ));
        assert_eq!(
            limiter.check("192.0.2.21", "alice", now),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );
        assert_eq!(
            limiter.check("192.0.2.20", "bob", now),
            LoginThrottleDecision::Allowed {
                delay: Duration::ZERO
            }
        );
    }

    #[test]
    fn tracked_keys_are_bounded() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let now = Instant::now();
        for index in 0..(MAX_TRACKED_LOGIN_KEYS + 50) {
            limiter.record_failure("192.0.2.30", &format!("user-{index}"), now);
        }
        assert!(limiter.lock_attempts().len() <= MAX_TRACKED_LOGIN_KEYS);
    }
}
