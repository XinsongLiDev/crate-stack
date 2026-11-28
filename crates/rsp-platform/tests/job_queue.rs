//! 任务队列执行器单元测试。
//!
//! 覆盖处理器注册、投递、并发执行与未注册类型拒绝；不需要数据库。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rsp_config::JobQueueConfig;
use rsp_platform::job::{JobQueue, JobTask, JobType};
use tokio::sync::mpsc;

/// 构造开启单个 worker 的队列配置。
fn config() -> JobQueueConfig {
    JobQueueConfig {
        enabled: true,
        worker_count: 2,
        queue_capacity: 8,
        retry_count: 0,
        retry_backoff_ms: 1,
        recover_pending_on_startup: false,
        recover_lookback_ms: 60_000,
    }
}

#[tokio::test]
async fn submit_without_handler_is_rejected() {
    let queue = JobQueue::new(&config());
    let error = queue
        .submit(JobTask::new(1, JobType::RustupSync))
        .expect_err("未注册处理器时应拒绝投递");
    assert_eq!(error.code().as_str(), "JOB_QUEUE_UNAVAILABLE");
    assert_eq!(queue.stats().handlers, 0);
    queue.shutdown();
}

#[tokio::test]
async fn registered_handler_receives_task() {
    let queue = JobQueue::new(&config());
    let (sender, mut receiver) = mpsc::unbounded_channel();
    queue.register(JobType::CargoExport, move |task: JobTask| {
        let sender = sender.clone();
        tokio::spawn(async move {
            let _ = sender.send((task.job_id, task.job_type));
        })
    });
    assert!(queue.supports(JobType::CargoExport));
    queue
        .submit(JobTask::new(42, JobType::CargoExport))
        .expect("投递应成功");
    let received = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .expect("等待处理器执行超时")
        .expect("处理器未收到任务");
    assert_eq!(received, (42, JobType::CargoExport.code()));
    queue.shutdown();
}

#[tokio::test]
async fn payload_is_forwarded_to_handler() {
    let queue = JobQueue::new(&config());
    let (sender, mut receiver) = mpsc::unbounded_channel();
    queue.register(JobType::RustupSync, move |task: JobTask| {
        let sender = sender.clone();
        tokio::spawn(async move {
            let _ = sender.send(task.payload.clone());
        })
    });
    queue
        .submit(JobTask::new(7, JobType::RustupSync).with_payload(Some("run-token".to_owned())))
        .expect("投递应成功");
    let payload = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .expect("等待处理器执行超时")
        .expect("处理器未收到任务");
    assert_eq!(payload.as_deref(), Some("run-token"));
    queue.shutdown();
}

#[tokio::test]
async fn handler_is_retried_when_it_panics() {
    let queue = JobQueue::new(&JobQueueConfig {
        retry_count: 2,
        retry_backoff_ms: 1,
        ..config()
    });
    let attempts = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&attempts);
    queue.register(JobType::Import, move |_task: JobTask| {
        let counter = Arc::clone(&counter);
        tokio::spawn(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            panic!("模拟处理器崩溃");
        })
    });
    queue
        .submit(JobTask::new(1, JobType::Import))
        .expect("投递应成功");
    let mut observed = 0;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        observed = attempts.load(Ordering::SeqCst);
        if observed >= 3 {
            break;
        }
    }
    assert_eq!(observed, 3, "处理器应执行 1 次并重试 2 次");
    queue.shutdown();
}
