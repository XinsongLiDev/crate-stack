//! 任务队列优雅停机、租约持有者与 panic 清理集成测试。
//!
//! 与 job_lifecycle 测试相同：需要数据库，数据库不可用时跳过。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::DateTime;
use cratestack_common::time::Clock;
use cratestack_config::JobQueueConfig;
use cratestack_infra::entity::job;
use cratestack_platform::job::{
    JobLifecycle, JobQueue, JobStatus, JobTask, JobType, current_lease_owner,
};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn prepare() -> Option<DatabaseConnection> {
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match cratestack_infra::testing::connect_test_database("cratestack_job_shutdown_it", seq, 5)
        .await
    {
        Ok(database) => Some(database),
        Err(error) => {
            cratestack_infra::testing::skip(format!("跳过任务停机测试：数据库准备失败（{error}）"))
        }
    }
}

fn config(retry_count: u32, lease_ttl_ms: u64) -> JobQueueConfig {
    JobQueueConfig {
        enabled: true,
        worker_count: 1,
        queue_capacity: 8,
        retry_count,
        retry_backoff_ms: 1,
        lease_ttl_ms,
        recover_pending_on_startup: false,
        recover_lookback_ms: 60_000,
    }
}

async fn job_row(database: &DatabaseConnection, job_id: i64) -> job::Model {
    job::Entity::find_by_id(job_id)
        .one(database)
        .await
        .expect("查询任务失败")
        .expect("任务应存在")
}

async fn wait_for_status(
    database: &DatabaseConnection,
    job_id: i64,
    expected: JobStatus,
) -> job::Model {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let row = job_row(database, job_id).await;
        if row.status == expected.code() {
            return row;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("等待任务状态 {} 超时，当前 {}", expected.code(), row.status);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn graceful_shutdown_requeues_running_job_and_restart_recovers() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let created = lifecycle
        .create(JobType::MetadataRebuild, "停机测试", None)
        .await
        .expect("创建任务失败");
    let queue = JobQueue::new(&config(0, 300_000), Some(database.clone()));
    let started = Arc::new(AtomicBool::new(false));
    let started_flag = started.clone();
    let handler_lifecycle = JobLifecycle::new(database.clone());
    queue.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = handler_lifecycle.clone();
        let started = started_flag.clone();
        Box::pin(async move {
            let claimed = lifecycle
                .claim(task.job_id, 5, Some(Duration::from_secs(300)))
                .await?;
            if claimed.is_none() {
                return Ok(());
            }
            started.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
            Ok(())
        })
    });
    queue
        .submit(JobTask::new(created.id, JobType::MetadataRebuild))
        .expect("投递应成功");
    wait_for_status(&database, created.id, JobStatus::Running).await;
    let started_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !started.load(Ordering::SeqCst) {
        assert!(
            tokio::time::Instant::now() < started_deadline,
            "等待处理器开始执行超时"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    queue.shutdown_gracefully(Duration::from_millis(100)).await;
    let row = job_row(&database, created.id).await;
    assert_eq!(row.status, JobStatus::Pending.code());
    assert_eq!(row.lease_expires_at, None);
    assert_eq!(row.lease_owner, None);
    assert_eq!(row.attempts, 0, "停机中断不应消耗重试预算");

    // 立即重启：新队列启动恢复把待执行任务重新投递并成功完成。
    let restarted = JobQueue::new(&config(0, 300_000), Some(database.clone()));
    let restart_lifecycle = JobLifecycle::new(database.clone());
    restarted.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = restart_lifecycle.clone();
        Box::pin(async move {
            if lifecycle
                .claim(task.job_id, 5, Some(Duration::from_secs(300)))
                .await?
                .is_some()
            {
                lifecycle.mark_success(task.job_id, None).await?;
            }
            Ok(())
        })
    });
    let submitted = restarted
        .recover_pending(&database, 60_000)
        .await
        .expect("恢复待执行任务失败");
    assert_eq!(submitted, 1);
    let finished = wait_for_status(&database, created.id, JobStatus::Success).await;
    assert_eq!(finished.lease_expires_at, None);
    assert_eq!(finished.lease_owner, None);
    restarted.shutdown();
}

#[tokio::test]
async fn panic_without_retry_marks_failed_and_clears_lease() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let created = lifecycle
        .create(JobType::MetadataRebuild, "panic 测试", None)
        .await
        .expect("创建任务失败");
    let queue = JobQueue::new(&config(0, 300_000), Some(database.clone()));
    let panic_lifecycle = JobLifecycle::new(database.clone());
    queue.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = panic_lifecycle.clone();
        Box::pin(async move {
            lifecycle
                .claim(task.job_id, 5, Some(Duration::from_secs(300)))
                .await?;
            panic!("测试处理器崩溃");
            // panic! 之后的代码用于满足处理器返回 Result 的类型要求，运行时不可达。
            #[allow(unreachable_code)]
            Ok(())
        })
    });
    queue
        .submit(JobTask::new(created.id, JobType::MetadataRebuild))
        .expect("投递应成功");
    let failed = wait_for_status(&database, created.id, JobStatus::Failed).await;
    assert_eq!(failed.lease_expires_at, None);
    assert_eq!(failed.lease_owner, None);
    assert!(
        failed
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("重试次数已用尽")),
        "错误信息应说明重试预算用尽：{:?}",
        failed.error_message
    );
    queue.shutdown();
}

#[tokio::test]
async fn running_job_renews_lease_with_owner() {
    let Some(database) = prepare().await else {
        return;
    };
    let base = DateTime::from_timestamp_millis(1_700_000_000_000).expect("固定时间戳必须可转换");
    let now = Arc::new(std::sync::Mutex::new(base));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || *now.lock().expect("测试时钟锁不可用")
    });
    let lifecycle = JobLifecycle::new(database.clone()).with_clock(clock.clone());
    let created = lifecycle
        .create(JobType::MetadataRebuild, "续租测试", None)
        .await
        .expect("创建任务失败");
    let release = Arc::new(tokio::sync::Notify::new());
    let handler_release = Arc::clone(&release);
    let queue = JobQueue::new_with_clock(&config(0, 300), Some(database.clone()), clock.clone());
    let heartbeat_lifecycle = JobLifecycle::new(database.clone()).with_clock(clock);
    queue.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = heartbeat_lifecycle.clone();
        let release = Arc::clone(&handler_release);
        Box::pin(async move {
            // 模拟处理器初始化耗时：心跳已启动但处理器尚未 claim，
            // 续租查询会看到 Pending，不能因此永久退出心跳。
            tokio::time::sleep(Duration::from_millis(250)).await;
            if lifecycle
                .claim(task.job_id, 5, Some(Duration::from_millis(300)))
                .await?
                .is_some()
            {
                release.notified().await;
                lifecycle.mark_success(task.job_id, None).await?;
            }
            Ok(())
        })
    });
    queue
        .submit(JobTask::new(created.id, JobType::MetadataRebuild))
        .expect("投递应成功");
    let running = wait_for_status(&database, created.id, JobStatus::Running).await;
    let initial_expiry = running.lease_expires_at.expect("运行任务应有租约");
    assert_eq!(running.lease_owner.as_deref(), Some(current_lease_owner()));

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::milliseconds(200);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let renewed = loop {
        let row = job_row(&database, created.id).await;
        let expiry = row.lease_expires_at.expect("运行任务应有租约");
        if expiry > initial_expiry {
            break row;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "等待心跳续租超时：{initial_expiry} -> {expiry}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(renewed.status, JobStatus::Running.code());
    let renewed_expiry = renewed.lease_expires_at.expect("续租后应有租约");
    assert!(
        renewed_expiry > initial_expiry,
        "心跳应延长租约：{initial_expiry} -> {renewed_expiry}"
    );
    release.notify_one();
    wait_for_status(&database, created.id, JobStatus::Success).await;
    queue.shutdown();
}

#[tokio::test]
async fn requeue_and_renew_only_touch_current_owner() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let created = lifecycle
        .create(JobType::MetadataRebuild, "租约持有者测试", None)
        .await
        .expect("创建任务失败");
    let attempts = lifecycle
        .claim(created.id, 0, Some(Duration::from_secs(300)))
        .await
        .expect("领取应成功")
        .expect("待执行任务应可领取");
    assert_eq!(attempts, 1);
    let claimed = job_row(&database, created.id).await;
    assert_eq!(claimed.lease_owner.as_deref(), Some(current_lease_owner()));
    assert!(
        lifecycle
            .renew_lease_owned(
                created.id,
                JobType::MetadataRebuild,
                Duration::from_secs(300)
            )
            .await
            .expect("续租查询失败")
    );

    // 模拟租约由其他进程持有：本进程的续租与退回都必须跳过。
    job::Entity::update_many()
        .col_expr(job::Column::LeaseOwner, Expr::value(Some("other-process")))
        .filter(job::Column::Id.eq(created.id))
        .exec(&database)
        .await
        .expect("更新租约持有者失败");
    assert!(
        !lifecycle
            .renew_lease_owned(
                created.id,
                JobType::MetadataRebuild,
                Duration::from_secs(300)
            )
            .await
            .expect("续租查询失败")
    );
    assert!(
        !lifecycle
            .requeue_owned_running(created.id, JobType::MetadataRebuild, "不应生效")
            .await
            .expect("退回查询失败")
    );
    let untouched = job_row(&database, created.id).await;
    assert_eq!(untouched.status, JobStatus::Running.code());
    assert_eq!(untouched.lease_owner.as_deref(), Some("other-process"));
}

#[tokio::test]
async fn recover_pending_uses_queue_injected_clock() {
    let Some(database) = prepare().await else {
        return;
    };
    let fixed = DateTime::from_timestamp_millis(1_700_000_000_000).expect("固定时间戳必须可转换");
    let now = Arc::new(std::sync::Mutex::new(fixed));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || *now.lock().expect("测试时钟锁不可用")
    });
    let lifecycle = JobLifecycle::new(database.clone()).with_clock(clock.clone());
    let created = lifecycle
        .create(JobType::MetadataRebuild, "注入时钟恢复", None)
        .await
        .expect("创建任务失败");
    assert!(
        lifecycle
            .claim(created.id, 0, Some(Duration::from_secs(60)))
            .await
            .expect("领取任务失败")
            .is_some()
    );
    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::seconds(61);

    let queue = JobQueue::new_with_clock(&config(1, 60_000), Some(database.clone()), clock.clone());
    let handler_lifecycle = JobLifecycle::new(database.clone()).with_clock(clock);
    queue.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = handler_lifecycle.clone();
        Box::pin(async move {
            if lifecycle
                .claim(task.job_id, 5, Some(Duration::from_secs(60)))
                .await?
                .is_some()
            {
                lifecycle.mark_success(task.job_id, None).await?;
            }
            Ok(())
        })
    });
    let submitted = queue
        .recover_pending(&database, 3_600_000)
        .await
        .expect("恢复待执行任务失败");
    assert_eq!(submitted, 1, "恢复窗口应使用队列注入时钟计算");
    wait_for_status(&database, created.id, JobStatus::Success).await;
    queue.shutdown();
}

#[tokio::test]
async fn recover_pending_recovers_all_pages_under_queue_backpressure() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let total = 510_usize;
    for index in 0..total {
        lifecycle
            .create(
                JobType::MetadataRebuild,
                &format!("批量恢复测试-{index}"),
                None,
            )
            .await
            .expect("创建批量恢复任务失败");
    }
    let queue = JobQueue::new(&config(0, 300_000), Some(database.clone()));
    let handler_lifecycle = JobLifecycle::new(database.clone());
    queue.register(JobType::MetadataRebuild, move |task: JobTask| {
        let lifecycle = handler_lifecycle.clone();
        Box::pin(async move {
            if lifecycle
                .claim(task.job_id, 5, Some(Duration::from_secs(300)))
                .await?
                .is_some()
            {
                lifecycle.mark_success(task.job_id, None).await?;
            }
            Ok(())
        })
    });
    let submitted = queue
        .recover_pending(&database, 60_000)
        .await
        .expect("恢复批量待执行任务失败");
    assert_eq!(submitted, total, "恢复不应在 500 条批次或队列容量处截断");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let success = job::Entity::find()
            .filter(job::Column::Status.eq(JobStatus::Success.code()))
            .count(&database)
            .await
            .expect("统计成功任务失败");
        if success == u64::try_from(total).expect("任务总数必须可转换") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "等待批量恢复任务完成超时，当前成功 {success}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    queue.shutdown();
}

#[tokio::test]
async fn recover_pending_reports_out_of_window_and_rustup_mirror_rows() {
    let Some(database) = prepare().await else {
        return;
    };
    let old_ms = 1_700_000_000_000_i64;
    let now_ms = old_ms + 120_000;
    let old_lifecycle = JobLifecycle::new(database.clone()).with_clock(Clock::new(move || {
        DateTime::from_timestamp_millis(old_ms).expect("固定时间戳必须可转换")
    }));
    let old_job = old_lifecycle
        .create(JobType::MetadataRebuild, "窗口外任务", None)
        .await
        .expect("创建窗口外任务失败");
    let now_clock =
        Clock::new(move || DateTime::from_timestamp_millis(now_ms).expect("固定时间戳必须可转换"));
    let now_lifecycle = JobLifecycle::new(database.clone()).with_clock(now_clock.clone());
    let mirror_job = now_lifecycle
        .create(JobType::RustupSync, "rustup 镜像任务", None)
        .await
        .expect("创建 rustup 镜像任务失败");
    let queue = JobQueue::new_with_clock(&config(0, 300_000), Some(database.clone()), now_clock);
    let submitted = queue
        .recover_pending(&database, 60_000)
        .await
        .expect("执行恢复扫描失败");
    assert_eq!(submitted, 0);
    let stats = queue.stats();
    assert_eq!(stats.recovery_out_of_window, 1);
    assert_eq!(stats.recovery_rustup_mirror, 1);
    assert_eq!(stats.recovery_exhausted, 0);
    assert_eq!(
        job_row(&database, old_job.id).await.status,
        JobStatus::Pending.code()
    );
    assert_eq!(
        job_row(&database, mirror_job.id).await.status,
        JobStatus::Pending.code()
    );
    queue.shutdown();
}
