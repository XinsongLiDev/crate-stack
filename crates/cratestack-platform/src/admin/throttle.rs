//! 管理端登录失败限流与渐进延迟。
//!
//! 键为“客户端 IP + 归一化用户名”与单独的客户端 IP；状态保存在进程内内存中：
//! 多实例部署重启即清零，需要跨实例限流时应在反向代理或网关层实现。
//! 检查与预占在同一次锁内完成，进行中的尝试会计入当前计数，避免并发请求同时绕过阈值。
//! 限流器只做同步状态操作，不等待异步操作；调用方根据返回值在锁外执行延迟。

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 失败计数的滚动时间窗口：超过窗口未再失败即清零。
pub const LOGIN_FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
/// 同一 IP + 用户名连续失败达到该次数后锁定。
pub const LOGIN_LOCK_THRESHOLD: u32 = 5;
/// 同一 IP 跨用户名累计失败达到该次数后锁定，防止轮换用户名绕过限流。
pub const LOGIN_IP_LOCK_THRESHOLD: u32 = 20;
/// 渐进延迟的起始值：第 1 次失败后的下一次尝试等待该时长。
pub const LOGIN_BASE_DELAY: Duration = Duration::from_millis(100);
/// 渐进延迟的上限。
pub const LOGIN_MAX_DELAY: Duration = Duration::from_secs(2);
/// 达到失败阈值后的锁定时长。
pub const LOGIN_LOCK_DURATION: Duration = Duration::from_secs(5 * 60);
/// 进程内最多跟踪的 IP + 用户名键数，避免随机用户名请求耗尽内存。
pub const MAX_TRACKED_LOGIN_KEYS: usize = 4096;
/// 进程内最多跟踪的 IP 键数。
pub const MAX_TRACKED_LOGIN_IPS: usize = 1024;

/// 限流策略参数，默认值取模块常量；测试可注入更短的时间窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginThrottlePolicy {
    pub failure_window: Duration,
    pub lock_threshold: u32,
    pub ip_lock_threshold: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub lock_duration: Duration,
}

impl Default for LoginThrottlePolicy {
    fn default() -> Self {
        Self {
            failure_window: LOGIN_FAILURE_WINDOW,
            lock_threshold: LOGIN_LOCK_THRESHOLD,
            ip_lock_threshold: LOGIN_IP_LOCK_THRESHOLD,
            base_delay: LOGIN_BASE_DELAY,
            max_delay: LOGIN_MAX_DELAY,
            lock_duration: LOGIN_LOCK_DURATION,
        }
    }
}

/// 一次登录尝试的检查与预占结果。
#[derive(Debug)]
pub enum LoginAttemptStart<'a> {
    /// 允许继续认证；`delay` 为本次尝试前的渐进等待时长，成功或失败后必须结算 `attempt`。
    Allowed {
        attempt: LoginAttempt<'a>,
        delay: Duration,
    },
    /// 当前键或来源 IP 处于锁定/并发满额状态，`retry_after` 为建议等待时长。
    Locked { retry_after: Duration },
}

/// 对一次已预占登录尝试的守卫。
///
/// 必须调用 `record_failure` 或 `record_success` 结算；直接丢弃会释放预占且不记失败，
/// 用于请求被取消或遇到内部错误的场景。
#[derive(Debug)]
pub struct LoginAttempt<'a> {
    limiter: &'a AdminLoginLimiter,
    key: LoginAttemptKey,
    ip: String,
    completed: bool,
}

impl LoginAttempt<'_> {
    /// 记录一次凭据失败；达到阈值时立即进入锁定。
    pub fn record_failure(mut self, now: Instant) {
        self.completed = true;
        self.limiter.finish_failure(&self.key, &self.ip, now);
    }

    /// 记录一次成功登录；清除该 IP + 用户名的失败与锁定状态。
    pub fn record_success(mut self) {
        self.completed = true;
        self.limiter.finish_success(&self.key, &self.ip);
    }
}

impl Drop for LoginAttempt<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.limiter.release(&self.key, &self.ip);
        }
    }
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

#[derive(Debug, Clone, Copy)]
struct LoginBucket {
    failures: u32,
    in_flight: u32,
    last_failure: Instant,
    locked_until: Option<Instant>,
}

impl LoginBucket {
    fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            in_flight: 0,
            last_failure: now,
            locked_until: None,
        }
    }

    fn normalize(&mut self, now: Instant, window: Duration) {
        if self.locked_until.is_some_and(|until| until <= now) {
            self.locked_until = None;
            self.failures = 0;
        }
        if self.locked_until.is_none()
            && self.in_flight == 0
            && now.saturating_duration_since(self.last_failure) >= window
        {
            self.failures = 0;
        }
    }

    fn active_lock(&self, now: Instant) -> Option<Duration> {
        self.locked_until
            .filter(|until| *until > now)
            .map(|until| until.saturating_duration_since(now))
    }

    fn effective(&self) -> u32 {
        self.failures.saturating_add(self.in_flight)
    }
}

#[derive(Debug, Default)]
struct LimiterState {
    keys: HashMap<LoginAttemptKey, LoginBucket>,
    ips: HashMap<String, LoginBucket>,
}

/// 管理端登录限流器。
#[derive(Debug)]
pub struct AdminLoginLimiter {
    policy: LoginThrottlePolicy,
    state: Mutex<LimiterState>,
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
            state: Mutex::new(LimiterState::default()),
        }
    }

    /// 检查并预占一次登录尝试。
    ///
    /// 同一 IP + 用户名与来源 IP 两个维度同时检查；进行中的并发尝试计入当前额度，
    /// 因此并发请求不能同时绕过失败阈值。返回的 `LoginAttempt` 必须结算或丢弃。
    pub fn begin<'a>(
        &'a self,
        client_ip: &str,
        username: &str,
        now: Instant,
    ) -> LoginAttemptStart<'a> {
        let key = LoginAttemptKey::new(client_ip, username);
        let ip = key.client_ip.clone();
        let mut state = self.lock_state();

        let key_effective =
            match inspect_bucket(state.keys.get_mut(&key), now, self.policy.failure_window) {
                Ok(value) => value,
                Err(retry_after) => return LoginAttemptStart::Locked { retry_after },
            };
        let ip_effective =
            match inspect_bucket(state.ips.get_mut(&ip), now, self.policy.failure_window) {
                Ok(value) => value,
                Err(retry_after) => return LoginAttemptStart::Locked { retry_after },
            };
        if key_effective >= self.policy.lock_threshold
            || ip_effective >= self.policy.ip_lock_threshold
        {
            let retry_after = self.policy.max_delay.max(Duration::from_secs(1));
            return LoginAttemptStart::Locked { retry_after };
        }
        let delay = self.progressive_delay(key_effective);

        if !state.keys.contains_key(&key) && state.keys.len() >= MAX_TRACKED_LOGIN_KEYS {
            Self::prune_map(
                &mut state.keys,
                now,
                self.policy.failure_window,
                MAX_TRACKED_LOGIN_KEYS,
                &key,
            );
        }
        let key_bucket = state
            .keys
            .entry(key.clone())
            .or_insert_with(|| LoginBucket::new(now));
        key_bucket.in_flight = key_bucket.in_flight.saturating_add(1);

        if !state.ips.contains_key(&ip) && state.ips.len() >= MAX_TRACKED_LOGIN_IPS {
            Self::prune_map(
                &mut state.ips,
                now,
                self.policy.failure_window,
                MAX_TRACKED_LOGIN_IPS,
                &ip,
            );
        }
        let ip_bucket = state
            .ips
            .entry(ip.clone())
            .or_insert_with(|| LoginBucket::new(now));
        ip_bucket.in_flight = ip_bucket.in_flight.saturating_add(1);

        LoginAttemptStart::Allowed {
            attempt: LoginAttempt {
                limiter: self,
                key,
                ip,
                completed: false,
            },
            delay,
        }
    }

    fn finish_failure(&self, key: &LoginAttemptKey, ip: &str, now: Instant) {
        let mut state = self.lock_state();
        apply_failure(
            state
                .keys
                .entry(key.clone())
                .or_insert_with(|| LoginBucket::new(now)),
            now,
            self.policy.failure_window,
            self.policy.lock_threshold,
            self.policy.lock_duration,
        );
        apply_failure(
            state
                .ips
                .entry(ip.to_owned())
                .or_insert_with(|| LoginBucket::new(now)),
            now,
            self.policy.failure_window,
            self.policy.ip_lock_threshold,
            self.policy.lock_duration,
        );
    }

    fn finish_success(&self, key: &LoginAttemptKey, ip: &str) {
        let mut state = self.lock_state();
        let mut remove_key = false;
        if let Some(bucket) = state.keys.get_mut(key) {
            bucket.in_flight = bucket.in_flight.saturating_sub(1);
            bucket.failures = 0;
            bucket.locked_until = None;
            remove_key = bucket.in_flight == 0;
        }
        if remove_key {
            state.keys.remove(key);
        }
        let mut remove_ip = false;
        if let Some(bucket) = state.ips.get_mut(ip) {
            bucket.in_flight = bucket.in_flight.saturating_sub(1);
            remove_ip =
                bucket.failures == 0 && bucket.in_flight == 0 && bucket.locked_until.is_none();
        }
        if remove_ip {
            state.ips.remove(ip);
        }
    }

    fn release(&self, key: &LoginAttemptKey, ip: &str) {
        let mut state = self.lock_state();
        let mut remove_key = false;
        if let Some(bucket) = state.keys.get_mut(key) {
            bucket.in_flight = bucket.in_flight.saturating_sub(1);
            remove_key =
                bucket.in_flight == 0 && bucket.failures == 0 && bucket.locked_until.is_none();
        }
        if remove_key {
            state.keys.remove(key);
        }
        let mut remove_ip = false;
        if let Some(bucket) = state.ips.get_mut(ip) {
            bucket.in_flight = bucket.in_flight.saturating_sub(1);
            remove_ip =
                bucket.failures == 0 && bucket.in_flight == 0 && bucket.locked_until.is_none();
        }
        if remove_ip {
            state.ips.remove(ip);
        }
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

    fn prune_map<K>(
        buckets: &mut HashMap<K, LoginBucket>,
        now: Instant,
        window: Duration,
        limit: usize,
        keep: &K,
    ) where
        K: Eq + Hash + Clone,
    {
        buckets.retain(|key, bucket| {
            if key == keep {
                return true;
            }
            if bucket.in_flight > 0 {
                return true;
            }
            if bucket.locked_until.is_some_and(|until| until > now) {
                return true;
            }
            now.saturating_duration_since(bucket.last_failure) < window
        });
        if buckets.len() < limit {
            return;
        }
        let oldest = buckets
            .iter()
            .filter_map(|(key, bucket)| {
                if key == keep || bucket.in_flight > 0 || bucket.locked_until.is_some() {
                    return None;
                }
                Some((key, bucket.last_failure))
            })
            .min_by_key(|(_, last_failure)| *last_failure)
            .map(|(key, _)| key.clone())
            .or_else(|| {
                buckets
                    .iter()
                    .filter(|(key, bucket)| *key != keep && bucket.in_flight == 0)
                    .min_by_key(|(_, bucket)| bucket.last_failure)
                    .map(|(key, _)| key.clone())
            });
        if let Some(oldest) = oldest {
            buckets.remove(&oldest);
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, LimiterState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

fn inspect_bucket(
    bucket: Option<&mut LoginBucket>,
    now: Instant,
    window: Duration,
) -> Result<u32, Duration> {
    let Some(bucket) = bucket else {
        return Ok(0);
    };
    bucket.normalize(now, window);
    if let Some(retry_after) = bucket.active_lock(now) {
        return Err(retry_after);
    }
    Ok(bucket.effective())
}

fn apply_failure(
    bucket: &mut LoginBucket,
    now: Instant,
    window: Duration,
    threshold: u32,
    lock_duration: Duration,
) {
    bucket.in_flight = bucket.in_flight.saturating_sub(1);
    if bucket.locked_until.is_some_and(|until| until <= now) {
        bucket.locked_until = None;
        bucket.failures = 0;
    } else if bucket.in_flight == 0 && now.saturating_duration_since(bucket.last_failure) >= window
    {
        bucket.failures = 0;
    }
    bucket.failures = bucket.failures.saturating_add(1);
    bucket.last_failure = now;
    if bucket.failures >= threshold && !bucket.locked_until.is_some_and(|until| until > now) {
        bucket.locked_until = Some(now + lock_duration);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short_policy() -> LoginThrottlePolicy {
        LoginThrottlePolicy {
            failure_window: Duration::from_secs(5),
            lock_threshold: 3,
            ip_lock_threshold: 10,
            base_delay: Duration::from_millis(10),
            max_delay: Duration::from_millis(20),
            lock_duration: Duration::from_millis(80),
        }
    }

    fn begin_allowed<'a>(
        limiter: &'a AdminLoginLimiter,
        ip: &str,
        username: &str,
        now: Instant,
    ) -> (LoginAttempt<'a>, Duration) {
        match limiter.begin(ip, username, now) {
            LoginAttemptStart::Allowed { attempt, delay } => (attempt, delay),
            LoginAttemptStart::Locked { retry_after } => {
                panic!("应允许登录尝试，实际被锁定 {retry_after:?}")
            }
        }
    }

    fn assert_locked(
        limiter: &AdminLoginLimiter,
        ip: &str,
        username: &str,
        now: Instant,
    ) -> Duration {
        match limiter.begin(ip, username, now) {
            LoginAttemptStart::Locked { retry_after } => retry_after,
            LoginAttemptStart::Allowed { .. } => panic!("应处于锁定状态"),
        }
    }

    #[test]
    fn progressive_delay_grows_then_locks_and_recovers() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let start = Instant::now();
        let (attempt, delay) = begin_allowed(&limiter, "192.0.2.10", "alice", start);
        assert_eq!(delay, Duration::ZERO);
        attempt.record_failure(start);
        let (attempt, delay) = begin_allowed(&limiter, "192.0.2.10", "alice", start);
        assert_eq!(delay, Duration::from_millis(10));
        attempt.record_failure(start);
        let (attempt, delay) = begin_allowed(&limiter, "192.0.2.10", "alice", start);
        assert_eq!(delay, Duration::from_millis(20));
        attempt.record_failure(start);
        let retry_after = assert_locked(&limiter, "192.0.2.10", "alice", start);
        assert!(retry_after > Duration::ZERO);
        assert!(retry_after <= Duration::from_millis(80));
        let after_lock = start + Duration::from_millis(81);
        let (attempt, delay) = begin_allowed(&limiter, "192.0.2.10", "alice", after_lock);
        assert_eq!(delay, Duration::ZERO);
        drop(attempt);
    }

    #[test]
    fn success_resets_key_failures() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let start = Instant::now();
        for _ in 0..2 {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.11", "bob", start);
            attempt.record_failure(start);
        }
        let (attempt, _) = begin_allowed(&limiter, "192.0.2.11", "bob", start);
        attempt.record_success();
        for _ in 0..2 {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.11", "bob", start);
            attempt.record_failure(start);
        }
        let (attempt, _) = begin_allowed(&limiter, "192.0.2.11", "bob", start);
        drop(attempt);
    }

    #[test]
    fn window_expiry_resets_failures() {
        let policy = LoginThrottlePolicy {
            failure_window: Duration::from_millis(40),
            ..short_policy()
        };
        let limiter = AdminLoginLimiter::with_policy(policy);
        let start = Instant::now();
        for _ in 0..2 {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.12", "carol", start);
            attempt.record_failure(start);
        }
        let after_window = start + Duration::from_millis(41);
        let (attempt, delay) = begin_allowed(&limiter, "192.0.2.12", "carol", after_window);
        assert_eq!(delay, Duration::ZERO);
        drop(attempt);
    }

    #[test]
    fn keys_are_scoped_by_ip_and_normalized_username() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let now = Instant::now();
        for _ in 0..3 {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.20", "ALICE", now);
            attempt.record_failure(now);
        }
        assert_locked(&limiter, "192.0.2.20", " alice ", now);
        let (attempt, _) = begin_allowed(&limiter, "192.0.2.21", "alice", now);
        drop(attempt);
        let (attempt, _) = begin_allowed(&limiter, "192.0.2.20", "bob", now);
        drop(attempt);
    }

    #[test]
    fn ip_backstop_locks_rotating_usernames() {
        let policy = LoginThrottlePolicy {
            ip_lock_threshold: 4,
            ..short_policy()
        };
        let limiter = AdminLoginLimiter::with_policy(policy);
        let now = Instant::now();
        for username in ["u1", "u2", "u3", "u4"] {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.30", username, now);
            attempt.record_failure(now);
        }
        assert_locked(&limiter, "192.0.2.30", "u5", now);
        let (attempt, _) = begin_allowed(&limiter, "192.0.2.31", "u5", now);
        drop(attempt);
    }

    #[test]
    fn concurrent_attempts_are_reserved() {
        let limiter = AdminLoginLimiter::with_policy(short_policy());
        let now = Instant::now();
        let (first, first_delay) = begin_allowed(&limiter, "192.0.2.40", "dave", now);
        assert_eq!(first_delay, Duration::ZERO);
        let (second, second_delay) = begin_allowed(&limiter, "192.0.2.40", "dave", now);
        assert_eq!(second_delay, Duration::from_millis(10));
        let (third, third_delay) = begin_allowed(&limiter, "192.0.2.40", "dave", now);
        assert_eq!(third_delay, Duration::from_millis(20));
        assert_locked(&limiter, "192.0.2.40", "dave", now);
        drop(second);
        let (replacement, replacement_delay) = begin_allowed(&limiter, "192.0.2.40", "dave", now);
        assert_eq!(replacement_delay, Duration::from_millis(20));
        drop(first);
        drop(third);
        drop(replacement);
    }

    #[test]
    fn tracked_keys_are_bounded() {
        let policy = LoginThrottlePolicy {
            ip_lock_threshold: u32::MAX,
            ..short_policy()
        };
        let limiter = AdminLoginLimiter::with_policy(policy);
        let now = Instant::now();
        for index in 0..(MAX_TRACKED_LOGIN_KEYS + 50) {
            let (attempt, _) = begin_allowed(&limiter, "192.0.2.50", &format!("user-{index}"), now);
            attempt.record_failure(now);
        }
        assert!(limiter.lock_state().keys.len() <= MAX_TRACKED_LOGIN_KEYS);
    }
}
