//! 网络环境探测结果缓存与 single-flight 单元测试。
//!
//! 用例只使用无需联网的部署模式，避免测试依赖外网可达性。

use std::sync::Arc;
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use cratestack_common::time::Clock;
use cratestack_config::{Config, DeploymentMode};
use cratestack_platform::environment::{EnvironmentService, ProbeCache};

/// 构造使用独立探测缓存的服务，避免用例之间通过进程级缓存互相干扰。
fn service(config: Config) -> EnvironmentService {
    EnvironmentService::new(config).with_probe_cache(Arc::new(ProbeCache::new()))
}

/// 关闭探测的 auto 模式配置：结果确定为 unknown，便于观察缓存行为。
fn offline_probe_config(ttl_ms: u64) -> Config {
    let mut config = Config::default();
    config.deployment.mode = DeploymentMode::Auto;
    config.deployment.network_probe_enabled = false;
    config.deployment.probe_cache_ttl_ms = ttl_ms;
    config
}

/// 构造可手动推进的测试时钟，避免用例依赖真实等待。
fn test_clock() -> (Clock, Arc<Mutex<DateTime<Utc>>>) {
    let now = Arc::new(Mutex::new(Utc::now()));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || now.lock().expect("测试时钟锁不可用").to_owned()
    });
    (clock, now)
}

fn advance_clock(now: &Arc<Mutex<DateTime<Utc>>>, millis: i64) {
    let mut guard = now.lock().expect("测试时钟锁不可用");
    *guard += chrono::Duration::milliseconds(millis);
}

#[tokio::test]
async fn probe_result_is_cached_within_ttl() {
    let (clock, now) = test_clock();
    let service = service(offline_probe_config(300_000)).with_clock(clock);
    let first = service.current_environment().await;
    advance_clock(&now, 1);
    let second = service.current_environment().await;
    assert_eq!(
        first.detected_at, second.detected_at,
        "TTL 内应复用缓存结果"
    );
    assert_eq!(first.environment, 0, "auto 模式未启用探测时应为 unknown");
    assert_eq!(first.reasons.len(), second.reasons.len());
}

#[tokio::test]
async fn probe_cache_is_bypassed_when_ttl_is_zero() {
    let (clock, now) = test_clock();
    let service = service(offline_probe_config(0)).with_clock(clock);
    let first = service.current_environment().await;
    advance_clock(&now, 1);
    let second = service.current_environment().await;
    assert!(
        second.detected_at > first.detected_at,
        "TTL 为 0 时每次都要重新判定"
    );
}

#[tokio::test]
async fn probe_cache_key_separates_deployment_modes() {
    let mut intranet = offline_probe_config(300_000);
    intranet.deployment.mode = DeploymentMode::Intranet;
    let service = service(intranet);
    let view = service.current_environment().await;
    assert_eq!(view.environment, 1, "intranet 模式应直接返回内网环境");
    assert!(!view.online_rustup_allowed, "内网模式禁止在线能力");
}

#[tokio::test]
async fn expired_cache_returns_stale_result_then_refreshes() {
    let (clock, now) = test_clock();
    let service = service(offline_probe_config(20)).with_clock(clock);
    let first = service.current_environment().await;
    advance_clock(&now, 40);
    let second = service.current_environment().await;
    assert_eq!(
        second.detected_at, first.detected_at,
        "缓存过期后应先返回上一轮结果，不阻塞读路径"
    );
    let mut refreshed = false;
    for _ in 0..100 {
        tokio::task::yield_now().await;
        if service.current_environment().await.detected_at > first.detected_at {
            refreshed = true;
            break;
        }
    }
    assert!(refreshed, "后台刷新应在有限时间内写回新的判定时间");
}

#[tokio::test]
async fn warm_up_writes_cache_before_first_read() {
    let service = service(offline_probe_config(300_000));
    let warmed = service.warm_up().await;
    let read = service.current_environment().await;
    assert_eq!(
        warmed.detected_at, read.detected_at,
        "预热后首次读取应直接命中缓存"
    );
}

#[tokio::test]
async fn invalidating_probe_cache_forces_fresh_detection() {
    let (clock, now) = test_clock();
    let cache = Arc::new(ProbeCache::new());
    let service = EnvironmentService::new(offline_probe_config(300_000))
        .with_probe_cache(Arc::clone(&cache))
        .with_clock(clock);
    let first = service.current_environment().await;
    advance_clock(&now, 1);
    let cached = service.current_environment().await;
    assert_eq!(cached.detected_at, first.detected_at, "TTL 内应命中缓存");
    cache.invalidate();
    assert_eq!(cache.generation(), 1, "失效应推进代数");
    let refreshed = service.current_environment().await;
    assert!(
        refreshed.detected_at > first.detected_at,
        "失效后应重新探测"
    );
}

#[tokio::test]
async fn probe_cache_key_separates_official_release_url() {
    let (clock, now) = test_clock();
    let cache = Arc::new(ProbeCache::new());
    let mut first_config = offline_probe_config(300_000);
    first_config.rustup_release_sync.official_releases_url =
        "https://releases.example.invalid/one/".to_owned();
    let mut second_config = first_config.clone();
    second_config.rustup_release_sync.official_releases_url =
        "https://releases.example.invalid/two/".to_owned();
    let first_service = EnvironmentService::new(first_config)
        .with_probe_cache(Arc::clone(&cache))
        .with_clock(clock.clone());
    let first = first_service.current_environment().await;
    advance_clock(&now, 1);
    let second_service = EnvironmentService::new(second_config)
        .with_probe_cache(Arc::clone(&cache))
        .with_clock(clock);
    let second = second_service.current_environment().await;
    assert!(
        second.detected_at > first.detected_at,
        "官方发布目录不同应使用不同的缓存键"
    );
}

#[tokio::test]
async fn concurrent_probes_share_single_flight() {
    let service = service(offline_probe_config(300_000));
    let (a, b) = tokio::join!(service.current_environment(), service.current_environment());
    assert_eq!(a.detected_at, b.detected_at, "并发调用应共享同一份探测结果");
}
