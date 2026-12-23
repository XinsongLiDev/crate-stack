//! 任务队列执行器单元测试。
//!
//! 覆盖处理器注册、投递、并发执行、业务失败重试与处理器 panic 重试；不需要数据库。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::JobQueueConfig;
use cratestack_platform::job::{JobQueue, JobTask, JobType};
use tokio::sync::mpsc;

/// 构造默认队列配置：2 个 worker、不重试。
fn config() -> JobQueueConfig {
    JobQueueConfig {
        enabled: true,
        worker_count: 2,
        queue_capacity: 8,
        retry_count: 0,
        retry_backoff_ms: 1,
        lease_ttl_ms: 300_000,
        recover_pending_on_startup: false,
        recover_lookback_ms: 60_000,
    }
}

#[tokio::test(start_paused = true)]
async fn submit_without_handler_is_rejected() {
    let queue = JobQueue::new(&config(), None);
    let error = queue
        .submit(JobTask::new(1, JobType::RustupSync))
        .expect_err("未注册处理器时应拒绝投递");
    assert_eq!(error.code().as_code(), 50301);
    assert_eq!(queue.stats().handlers, 0);
    queue.shutdown();
}

#[tokio::test(start_paused = true)]
async fn registered_handler_receives_task() {
    let queue = JobQueue::new(&config(), None);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    queue.register(JobType::CargoExport, move |task: JobTask| {
        let sender = sender.clone();
        Box::pin(async move {
            let _ = sender.send((task.job_id, task.job_type));
            Ok(())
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

#[tokio::test(start_paused = true)]
async fn payload_is_forwarded_to_handler() {
    let queue = JobQueue::new(&config(), None);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    queue.register(JobType::RustupSync, move |task: JobTask| {
        let sender = sender.clone();
        Box::pin(async move {
            let _ = sender.send(task.payload.clone());
            Ok(())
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

/// 业务返回 Err 时队列应按 retry_count 重投。
#[tokio::test(start_paused = true)]
async fn handler_is_retried_when_it_returns_error() {
    let queue = JobQueue::new(
        &JobQueueConfig {
            retry_count: 2,
            retry_backoff_ms: 1,
            ..config()
        },
        None,
    );
    let attempts = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&attempts);
    queue.register(JobType::Import, move |_task: JobTask| {
        let counter = Arc::clone(&counter);
        Box::pin(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(AppError::with_message(
                ErrorCode::InternalError,
                "模拟业务失败",
            ))
        })
    });
    queue
        .submit(JobTask::new(1, JobType::Import))
        .expect("投递应成功");
    let observed = wait_for_count(&attempts, 3).await;
    assert_eq!(observed, 3, "处理器应执行 1 次并重试 2 次");
    queue.shutdown();
}

/// 重试预算用尽后不再重投。
#[tokio::test(start_paused = true)]
async fn handler_stops_retrying_when_budget_exhausted() {
    let queue = JobQueue::new(
        &JobQueueConfig {
            retry_count: 1,
            retry_backoff_ms: 1,
            ..config()
        },
        None,
    );
    let attempts = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&attempts);
    queue.register(JobType::Export, move |_task: JobTask| {
        let counter = Arc::clone(&counter);
        Box::pin(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(AppError::with_message(ErrorCode::InternalError, "持续失败"))
        })
    });
    queue
        .submit(JobTask::new(2, JobType::Export))
        .expect("投递应成功");
    let observed = wait_for_count(&attempts, 2).await;
    // 虚拟时钟推进过原本的退避窗口，确认不会出现第三次执行。
    tokio::time::advance(Duration::from_millis(200)).await;
    tokio::task::yield_now().await;
    assert_eq!(observed, 2, "处理器应执行 1 次并只重试 1 次");
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "重试预算用尽后不应再执行"
    );
    queue.shutdown();
}

/// 处理器 panic 不能带走 worker，并且按重试预算重投。
#[tokio::test(start_paused = true)]
async fn handler_is_retried_when_it_panics() {
    let queue = JobQueue::new(
        &JobQueueConfig {
            retry_count: 2,
            retry_backoff_ms: 1,
            ..config()
        },
        None,
    );
    let attempts = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&attempts);
    queue.register(JobType::CargoCrateImport, move |_task: JobTask| {
        let counter = Arc::clone(&counter);
        Box::pin(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            panic!("模拟处理器崩溃");
        })
    });
    queue
        .submit(JobTask::new(3, JobType::CargoCrateImport))
        .expect("投递应成功");
    let observed = wait_for_count(&attempts, 3).await;
    assert_eq!(observed, 3, "处理器应执行 1 次并重试 2 次");
    // 队列在处理器 panic 之后仍然可用。
    assert!(queue.supports(JobType::CargoCrateImport));
    queue.shutdown();
}

/// 轮询等待计数达到目标值，最多 5 秒；返回观察到的最终计数。
async fn wait_for_count(counter: &Arc<AtomicU64>, target: u64) -> u64 {
    let mut observed = 0;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        observed = counter.load(Ordering::SeqCst);
        if observed >= target {
            return observed;
        }
    }
    observed
}
