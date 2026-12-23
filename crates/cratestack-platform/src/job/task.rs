//! 通用任务骨架：任务型编排的公共流程。
//!
//! Cargo 与 rustup 两域的任务服务（散装 crate 导入、仓库包打包、仓库导出、
//! 本地扫描、分片上传收尾等）此前各自复制了同一套流程：读取任务并校验类型、
//! 条件迁移到运行中、执行、写回结果、失败时清理暂存文件。任何一处改动
//! （例如调整初始进度、补一条日志）都要在多份拷贝里同步。
//!
//! 这里把流程收敛成 JobTaskHandler 契约 + 一组自由函数，业务侧只描述
//! 「这个任务叫什么、执行什么、失败时要清理哪些暂存文件」，状态迁移仍由
//! JobLifecycle 统一执行，保持「数据库是唯一事实来源、重复投递幂等」的既有语义。

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::job::{self, Entity as JobEntity};
use cratestack_infra::storage::LocalStorage;

use super::lifecycle::JobLifecycle;
use super::model::{JobStatus, JobType, JobView};
use super::runner::{JobQueue, JobTask};

/// 任务进入运行中时的初始进度。
///
/// 具体百分比由业务侧在 execute 内通过 JobLifecycle::update_progress 推进；
/// 骨架只负责把任务从 Pending 迁移到 Running。
const RUNNING_PROGRESS: i32 = 5;

/// 任务执行结果：序列化后写入 job.result_json。
pub type TaskFuture<'a> = Pin<Box<dyn Future<Output = Result<String, AppError>> + Send + 'a>>;

/// 任务处理器契约。
///
/// 实现方只提供任务身份、资源引用与业务执行体，通用流程由本模块的自由函数完成。
pub trait JobTaskHandler: Clone + Send + Sync + 'static {
    /// 数据库连接。
    fn db(&self) -> &DatabaseConnection;
    /// 本地存储。
    fn storage(&self) -> &LocalStorage;
    /// 任务队列；未绑定时由骨架退化为进程内后台任务。
    fn queue(&self) -> Option<&Arc<JobQueue>>;
    /// 本服务承载的任务类型。
    fn job_type(&self) -> JobType;
    /// 日志与提示语里的任务名称，例如「Cargo 仓库包打包」。
    fn task_label(&self) -> &'static str;
    /// 错误消息为空时的兜底说明前缀。
    fn fallback_message(&self) -> &'static str;
    /// 任务不存在时返回的错误码。
    fn not_found_error(&self) -> ErrorCode;
    /// 任务类型不符时返回的错误码。
    fn type_invalid_error(&self) -> ErrorCode;
    /// 从任务记录解析需要清理的暂存相对路径；解析失败时返回空列表。
    fn staged_paths(&self, job: &job::Model) -> Vec<String>;
    /// 执行业务逻辑，返回已序列化的结果体。
    fn execute<'a>(&'a self, job: &'a job::Model) -> TaskFuture<'a>;
}

/// 创建任务记录并提交后台执行。
///
/// 提交失败时任务被标记为失败并返回错误，调用方可据此提示稍后重试。
pub async fn create_task<S: JobTaskHandler>(
    service: &S,
    title: &str,
    request_json: &str,
) -> Result<JobView, AppError> {
    let job = lifecycle(service)
        .create(service.job_type(), title, Some(request_json))
        .await?;
    enqueue(service, job.id).await?;
    Ok(JobView::from_model(&job))
}

/// 查询任务视图，任务不存在或类型不符时报错。
pub async fn task_view<S: JobTaskHandler>(service: &S, job_id: i64) -> Result<JobView, AppError> {
    let job = require_job(service, job_id).await?;
    Ok(JobView::from_model(&job))
}

/// 读取任务并校验类型。
pub async fn require_job<S: JobTaskHandler>(
    service: &S,
    job_id: i64,
) -> Result<job::Model, AppError> {
    let job = JobEntity::find_by_id(job_id)
        .one(service.db())
        .await
        .map_err(db_error)?
        .ok_or_else(|| AppError::new(service.not_found_error()))?;
    if job.job_type != service.job_type().code() {
        return Err(AppError::new(service.type_invalid_error()));
    }
    Ok(job)
}

/// 执行一次任务，返回值决定队列是否重投。
///
/// - 任务已被领取或已进入终态时返回 Ok(())，重复投递因此幂等；
/// - 业务失败且仍有重试预算时把任务退回待执行并返回 Err，由队列退避后重投；
/// - 重试预算用尽时写入 Failed 终态并返回 Ok(())，队列不再重投。
pub async fn run_task<S: JobTaskHandler>(service: &S, job_id: i64) -> Result<(), AppError> {
    let label = service.task_label();
    let job = match require_job(service, job_id).await {
        Ok(job) => job,
        Err(error) => {
            tracing::warn!(job_id, task = label, error = %error, "任务无法启动");
            return Err(error);
        }
    };
    let lifecycle = lifecycle(service);
    let (lease, max_attempts) = match service.queue() {
        Some(queue) => (Some(queue.lease_ttl()), queue.max_attempts()),
        None => (None, 1),
    };
    let attempts = match lifecycle.claim(job_id, RUNNING_PROGRESS, lease).await? {
        Some(attempts) => attempts,
        None => return Ok(()),
    };
    if attempts > max_attempts {
        let message = format!("{label}任务重试次数已用尽");
        fail(service, job_id, &job, &message).await;
        return Ok(());
    }
    match service.execute(&job).await {
        Ok(result_json) => {
            if let Err(error) = lifecycle.mark_success(job_id, Some(&result_json)).await {
                tracing::warn!(job_id, task = label, error = %error, "任务结果写入失败");
            }
            tracing::info!(job_id, task = label, attempts, "任务完成");
            Ok(())
        }
        Err(error) => {
            let message = safe_message(&error, service.fallback_message());
            if attempts >= max_attempts {
                fail(service, job_id, &job, &message).await;
                return Ok(());
            }
            tracing::warn!(
                job_id,
                task = label,
                attempts,
                max_attempts,
                error = %message,
                "任务失败，等待重试"
            );
            if let Err(failure) = lifecycle.mark_pending_retry(job_id, &message).await {
                tracing::warn!(job_id, task = label, error = %failure, "任务重试状态写入失败");
                fail(service, job_id, &job, &message).await;
            }
            Err(error)
        }
    }
}

/// 提交到任务队列。
///
/// 队列未启用、队列已满或处理器缺失时把任务标记为失败并返回错误：
/// 不允许绕过队列的并发上限直接 spawn，否则配置的 worker 数与重试全部失效。
pub async fn enqueue<S: JobTaskHandler>(service: &S, job_id: i64) -> Result<(), AppError> {
    let label = service.task_label();
    let Some(queue) = service.queue() else {
        let message = format!("提交{label}后台任务失败：任务队列未启用，请重试");
        mark_submit_failed(service, job_id, &message).await;
        return Err(AppError::with_message(
            ErrorCode::JobQueueUnavailable,
            message,
        ));
    };
    match queue.submit(JobTask::new(job_id, service.job_type())) {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = format!("提交{label}后台任务失败，请重试");
            mark_submit_failed(service, job_id, &message).await;
            Err(AppError::with_message(ErrorCode::JobQueueUnavailable, message).with_source(error))
        }
    }
}

/// 提交失败时把任务写成失败终态，失败只记日志。
async fn mark_submit_failed<S: JobTaskHandler>(service: &S, job_id: i64, message: &str) {
    tracing::error!(
        job_id,
        task = service.task_label(),
        message,
        "提交后台任务失败"
    );
    if let Err(error) = lifecycle(service)
        .mark_pending_failed(job_id, message)
        .await
    {
        tracing::warn!(
            job_id,
            task = service.task_label(),
            error = %error,
            "任务失败状态写入失败"
        );
    }
}

/// 标记任务失败，清理尚未消费的暂存文件并写入终态。
async fn fail<S: JobTaskHandler>(service: &S, job_id: i64, job: &job::Model, message: &str) {
    let label = service.task_label();
    let staged = service.staged_paths(job);
    remove_staged(service.storage(), &staged).await;
    if let Err(failure) = lifecycle(service).mark_failed(job_id, message, None).await {
        tracing::warn!(job_id, task = label, error = %failure, "任务失败状态写入失败");
    }
    tracing::warn!(job_id, task = label, error = %message, "任务失败");
}

/// 删除暂存文件；失败只记日志。
async fn remove_staged(storage: &LocalStorage, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let storage = storage.clone();
    let paths = paths.to_vec();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        for path in paths {
            if let Err(error) = storage.remove(Path::new(&path)) {
                tracing::warn!(path, error = %error, "清理任务暂存文件失败");
            }
        }
    })
    .await
    {
        tracing::warn!(%error, "清理任务暂存文件任务失败");
    }
}

/// 解析任务请求体。
pub fn parse_request<T: serde::de::DeserializeOwned>(
    job: &job::Model,
    label: &str,
) -> Result<T, AppError> {
    let raw = job.request_json.as_deref().ok_or_else(|| {
        AppError::with_message(ErrorCode::InternalError, format!("{label}任务缺少请求参数"))
    })?;
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(ErrorCode::InternalError, format!("{label}任务请求无法解析"))
            .with_source(error)
    })
}

/// 序列化任务结果体。
pub fn serialize_result<T: serde::Serialize>(value: &T, label: &str) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("{label}任务结果无法序列化"),
        )
        .with_source(error)
    })
}

/// 序列化任务请求体。
pub fn serialize_request<T: serde::Serialize>(value: &T, label: &str) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("{label}任务请求无法序列化"),
        )
        .with_source(error)
    })
}

/// 判断任务是否已成功完成。
pub fn ensure_success(job: &job::Model, not_ready: ErrorCode) -> Result<(), AppError> {
    if job.status == JobStatus::Success.code() {
        Ok(())
    } else {
        Err(AppError::new(not_ready))
    }
}

/// 失败原因兜底：错误消息为空时补上可追溯的时间戳。
pub fn safe_message(error: &AppError, fallback: &str) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        format!(
            "{fallback}，发生时间 {} ms",
            cratestack_common::time::now().timestamp_millis()
        )
    } else {
        message.to_owned()
    }
}

/// 数据库错误统一映射，避免把驱动细节透给客户端。
pub fn db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "任务状态读写失败");
    AppError::with_message(ErrorCode::InternalError, "数据库操作失败").with_source(error)
}

/// 任务生命周期操作入口。
fn lifecycle<S: JobTaskHandler>(service: &S) -> JobLifecycle {
    JobLifecycle::new(service.db().clone())
}
