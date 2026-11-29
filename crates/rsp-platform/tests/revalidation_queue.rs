//! 代理缓存后台重新验证有界执行器测试。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rsp_config::ProxyCacheConfig;
use rsp_platform::proxy::{ProxyRevalidationQueue, RevalidationAdmission};
use tokio::sync::Notify;

fn cache_config(concurrency: u32, capacity: u32) -> ProxyCacheConfig {
    ProxyCacheConfig {
        swr_max_concurrency: concurrency,
        swr_queue_capacity: capacity,
        ..Default::default()
    }
}

#[tokio::test]
async fn accepted_task_runs_and_releases_slot() {
    let queue = ProxyRevalidationQueue::new(&cache_config(2, 2));
    let done = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&done);
    let admission = queue.submit("cargo-index|a".to_owned(), async move {
        flag.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(admission, RevalidationAdmission::Accepted);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(done.load(Ordering::SeqCst), 1, "任务应被执行一次");
    assert_eq!(queue.admitted(), 0, "任务结束后应归还准入名额");
    assert_eq!(queue.inflight_len(), 0, "任务结束后应清空在飞键");
}

#[tokio::test]
async fn duplicate_key_is_skipped() {
    let queue = ProxyRevalidationQueue::new(&cache_config(4, 4));
    let gate = Arc::new(Notify::new());
    let first_gate = Arc::clone(&gate);
    assert_eq!(
        queue.submit("cargo-crate|b".to_owned(), async move {
            first_gate.notified().await;
        }),
        RevalidationAdmission::Accepted
    );
    let second = queue.submit("cargo-crate|b".to_owned(), async {});
    assert_eq!(
        second,
        RevalidationAdmission::Inflight,
        "同键任务不应重复提交"
    );
    gate.notify_waiters();
}

#[tokio::test]
async fn queue_rejects_when_capacity_exhausted() {
    let queue = ProxyRevalidationQueue::new(&cache_config(1, 1));
    let gate = Arc::new(Notify::new());
    for key in ["k1", "k2"] {
        let wait = Arc::clone(&gate);
        assert_eq!(
            queue.submit(key.to_owned(), async move {
                wait.notified().await;
            }),
            RevalidationAdmission::Accepted
        );
    }
    let rejected = queue.submit("k3".to_owned(), async {});
    assert_eq!(
        rejected,
        RevalidationAdmission::Rejected,
        "并发数加排队容量用尽后应拒绝并保留旧内容"
    );
    assert_eq!(queue.admitted(), 2);
    assert_eq!(queue.inflight_len(), 2);
    gate.notify_waiters();
}

#[tokio::test]
async fn concurrency_is_clamped_to_at_least_one() {
    let queue = ProxyRevalidationQueue::new(&cache_config(0, 0));
    assert_eq!(queue.concurrency(), 1);
    assert_eq!(queue.capacity(), 1);
}
