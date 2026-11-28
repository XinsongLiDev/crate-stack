//! 任务生命周期集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use rsp_common::ErrorCode;
use rsp_infra::entity::job;
use rsp_platform::job::{JobLifecycle, JobStatus, JobType};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait};

/// 测试 schema 序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 读取测试数据库地址。
fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<DatabaseConnection> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过任务生命周期测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let schema = format!(
        "rsp_job_lifecycle_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过任务生命周期测试：准备 schema 失败");
        return None;
    }
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(5)
        .min_connections(1)
        .sqlx_logging(false)
        .set_schema_search_path(schema);
    let database = match Database::connect(options).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过任务生命周期测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过任务生命周期测试：迁移失败");
        return None;
    }
    Some(database)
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
    assert_eq!(error.code(), ErrorCode::JobNotFound);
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
            .mark_running(model.id, 0)
            .await
            .expect("标记运行失败")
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
        !lifecycle
            .mark_running(model.id, 10)
            .await
            .expect("重复标记运行失败")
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
