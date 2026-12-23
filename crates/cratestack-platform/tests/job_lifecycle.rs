//! 任务生命周期集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use cratestack_common::ErrorCode;
use cratestack_common::time::Clock;
use cratestack_infra::entity::job;
use cratestack_platform::job::{JobLifecycle, JobStatus, JobType};
use sea_orm::{DatabaseConnection, EntityTrait};

/// 测试库序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 准备独立数据库连接（PostgreSQL 独立 schema / SQLite 独立临时库）并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match cratestack_infra::testing::connect_test_database("cratestack_job_lifecycle_it", seq, 5)
        .await
    {
        Ok(database) => Some(database),
        Err(error) => cratestack_infra::testing::skip(format!(
            "跳过任务生命周期测试：数据库准备失败（{error}）"
        )),
    }
}

/// 读取任务当前状态与进度。
async fn status_of(database: &DatabaseConnection, job_id: i64) -> (i32, i32) {
    let model = job::Entity::find_by_id(job_id)
        .one(database)
        .await
        .expect("查询任务失败")
        .expect("任务应存在");
    (model.status, model.progress)
}

#[tokio::test]
async fn create_inserts_pending_job_with_zero_progress() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let model = lifecycle
        .create(
            JobType::RustupSync,
            "rustup 同步",
            Some("{\"channel\":\"stable\"}"),
        )
        .await
        .expect("创建任务失败");
    assert_eq!(model.job_type, JobType::RustupSync.code());
    assert_eq!(model.status, JobStatus::Pending.code());
    assert_eq!(model.progress, 0);
    assert_eq!(model.result_json, None);
    assert_eq!(model.error_message, None);
    assert_eq!(
        model.request_json.as_deref(),
        Some("{\"channel\":\"stable\"}")
    );
}

#[tokio::test]
async fn require_job_reports_missing_job() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database);
    let error = lifecycle
        .require_job(404)
        .await
        .expect_err("应返回任务不存在");
    assert_eq!(error.code(), ErrorCode::ArtifactFileNotFound);
}

#[tokio::test]
async fn custom_lease_owner_is_used_for_claim_and_renewal() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::with_lease_owner(database.clone(), "worker-a");
    let model = lifecycle
        .create(JobType::MetadataRebuild, "租约持有者注入", None)
        .await
        .expect("创建任务失败");
    assert!(
        lifecycle
            .claim(model.id, 0, Some(std::time::Duration::from_secs(60)))
            .await
            .expect("领取应成功")
            .is_some()
    );
    let claimed = job::Entity::find_by_id(model.id)
        .one(&database)
        .await
        .expect("查询任务失败")
        .expect("任务应存在");
    assert_eq!(claimed.lease_owner.as_deref(), Some("worker-a"));
    assert!(
        lifecycle
            .renew_lease_owned(
                model.id,
                JobType::MetadataRebuild,
                std::time::Duration::from_secs(120),
            )
            .await
            .expect("续租失败")
    );
    assert!(
        !JobLifecycle::with_lease_owner(database.clone(), "worker-b")
            .renew_lease_owned(
                model.id,
                JobType::MetadataRebuild,
                std::time::Duration::from_secs(120),
            )
            .await
            .expect("查询续租失败")
    );
}

#[tokio::test]
async fn running_progress_is_clamped_and_terminal_transitions_stop() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let model = lifecycle
        .create(JobType::Import, "仓库导入", None)
        .await
        .expect("创建任务失败");

    assert!(
        lifecycle
            .claim(model.id, 0, None)
            .await
            .expect("标记运行失败")
            .is_some()
    );
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Running.code(), 1)
    );

    lifecycle
        .update_progress(model.id, 250)
        .await
        .expect("更新进度失败");
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Running.code(), 100)
    );

    assert!(
        lifecycle
            .mark_success(model.id, None)
            .await
            .expect("标记成功失败")
    );
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Success.code(), 100)
    );

    assert!(
        lifecycle
            .claim(model.id, 10, None)
            .await
            .expect("重复标记运行失败")
            .is_none()
    );
    assert!(
        !lifecycle
            .mark_failed(model.id, "重复回调", None)
            .await
            .expect("重复标记失败失败")
    );
    assert!(
        !lifecycle
            .mark_canceled(model.id)
            .await
            .expect("终态取消失败")
    );
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Success.code(), 100)
    );
}

#[tokio::test]
async fn cancel_only_applies_to_pending_or_running() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let model = lifecycle
        .create(JobType::CargoExport, "Cargo 仓库导出", None)
        .await
        .expect("创建任务失败");

    assert!(lifecycle.mark_canceled(model.id).await.expect("取消失败"));
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Canceled.code(), 0)
    );
    assert!(
        !lifecycle
            .mark_canceled(model.id)
            .await
            .expect("重复取消失败")
    );
}

#[tokio::test]
async fn pending_failure_only_applies_to_pending_jobs() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let model = lifecycle
        .create(JobType::MetadataRebuild, "元数据重建", None)
        .await
        .expect("创建任务失败");

    assert!(
        lifecycle
            .mark_pending_failed(model.id, "调度提交失败")
            .await
            .expect("标记等待中失败失败")
    );
    let stored = job::Entity::find_by_id(model.id)
        .one(&database)
        .await
        .expect("查询任务失败")
        .expect("任务应存在");
    assert_eq!(stored.status, JobStatus::Failed.code());
    assert_eq!(stored.progress, 100);
    assert_eq!(stored.error_message.as_deref(), Some("调度提交失败"));
    assert!(
        !lifecycle
            .mark_pending_failed(model.id, "重复")
            .await
            .expect("重复失败")
    );
}

#[tokio::test]
async fn snapshot_updates_only_matching_job_type() {
    let Some(database) = prepare().await else {
        return;
    };
    let lifecycle = JobLifecycle::new(database.clone());
    let model = lifecycle
        .create(JobType::RustupSync, "rustup 同步", None)
        .await
        .expect("创建任务失败");

    lifecycle
        .apply_snapshot(
            model.id,
            JobType::RustupSync,
            JobStatus::Running,
            40,
            Some("{\"done\":4}"),
            None,
        )
        .await
        .expect("应用快照失败");
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Running.code(), 40)
    );

    lifecycle
        .apply_snapshot(
            model.id,
            JobType::Import,
            JobStatus::Failed,
            100,
            None,
            Some("类型不匹配"),
        )
        .await
        .expect("应用快照失败");
    assert_eq!(
        status_of(&database, model.id).await,
        (JobStatus::Running.code(), 40)
    );
}

#[tokio::test]
async fn expired_lease_is_requeued_using_injected_clock() {
    let Some(database) = prepare().await else {
        return;
    };
    let now = Arc::new(Mutex::new(Utc::now()));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || now.lock().expect("测试时钟锁不可用").to_owned()
    });
    let lifecycle = JobLifecycle::new(database.clone()).with_clock(clock);
    let model = lifecycle
        .create(JobType::MetadataRebuild, "租约回收", None)
        .await
        .expect("创建任务失败");
    assert!(
        lifecycle
            .claim(model.id, 0, Some(Duration::from_secs(60)))
            .await
            .expect("领取任务失败")
            .is_some()
    );

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::seconds(30);
    assert_eq!(
        lifecycle
            .requeue_expired_running(None)
            .await
            .expect("回收租约失败"),
        0,
        "租约未到期时不应回收"
    );

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::seconds(31);
    assert_eq!(
        lifecycle
            .requeue_expired_running(None)
            .await
            .expect("回收租约失败"),
        1,
        "租约到期后应回收运行中任务"
    );
    let requeued = job::Entity::find_by_id(model.id)
        .one(&database)
        .await
        .expect("查询任务失败")
        .expect("任务应存在");
    assert_eq!(requeued.status, JobStatus::Pending.code());
    assert_eq!(requeued.progress, 0);
    assert_eq!(requeued.lease_expires_at, None);
    assert_eq!(requeued.lease_owner, None);
    assert_eq!(requeued.attempts, 1);
}
