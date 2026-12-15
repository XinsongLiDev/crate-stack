//! 进程内任务队列执行器。
//!
//! 数据库中的 job 表是唯一事实来源：队列只负责把投递请求派发给按任务类型注册的
//! 处理器，并保证并发上限、失败重试与崩溃恢复。处理器自身负责状态迁移
//! （Pending → Running → 终态），因此重复投递是幂等的。
//!
//! 重试与租约的分工：
//!
//! - 处理器领取任务时把 attempts 加一，并写入租约到期时间（见 JobLifecycle::claim）；
//! - 处理器返回 Err 表示本次执行失败，队列按指数退避重新投递，重投前由处理器
//!   把任务退回 Pending，因此下一次投递能重新领取；
//! - 尝试次数用尽后处理器直接把任务写成 Failed 并返回 Ok，队列不再重投；
//! - 进程崩溃留下的 Running 任务由 recover_pending 依据租约过期时间回收并重投。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use rsp_common::{AppError, ErrorCode};
use rsp_config::JobQueueConfig;
use rsp_infra::entity::job;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;

use super::lifecycle::JobLifecycle;
use super::model::{JobStatus, JobType};

/// 单次任务执行结果：Ok 表示任务已进入终态或无需再执行，Err 表示可重试的失败。
pub type JobOutcome = BoxFuture<'static, Result<(), AppError>>;

/// 任务处理器：每次调用返回一次执行结果，由队列负责退避与重投。
pub type JobHandler = Arc<dyn Fn(JobTask) -> JobOutcome + Send + Sync>;

/// 队列投递请求。
///
/// 对绝大多数任务类型，job_id 是 job 表主键；RustupSync 例外：它的处理器需要
/// rustup_sync_task.id，因此该字段承载同步任务 ID，payload 承载本次运行的 run_token。
#[derive(Debug, Clone)]
pub struct JobTask {
    /// 任务主键（RustupSync 时为同步任务 ID）。
    pub job_id: i64,
    /// 任务类型 code。
    pub job_type: i32,
    /// 携带的业务参数；由投递方解释，队列不感知。
    pub payload: Option<String>,
}

impl JobTask {
    /// 构造只带任务 ID 的投递请求。
    pub fn new(job_id: i64, job_type: JobType) -> Self {
        Self {
            job_id,
            job_type: job_type.code(),
            payload: None,
        }
    }

    /// 附加业务参数。
    pub fn with_payload(mut self, payload: Option<String>) -> Self {
        self.payload = payload;
        self
    }
}

/// 队列统计快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobQueueStats {
    /// 已提交但尚未开始执行的任务数。
    pub queued: usize,
    /// 正在执行的任务数。
    pub running: usize,
    /// 已注册的处理器数量。
    pub handlers: usize,
    /// 已丢弃的投递数量（队列已满）。
    pub rejected: u64,
}

#[derive(Debug, Default)]
struct QueueState {
    queued: usize,
    running: usize,
    rejected: u64,
}

/// 进程内任务队列。
///
/// 队列本身只在恢复与重投时接触数据库；任务状态由处理器通过 JobLifecycle 维护。
pub struct JobQueue {
    sender: mpsc::Sender<JobTask>,
    handlers: Arc<Mutex<HashMap<i32, JobHandler>>>,
    state: Arc<Mutex<QueueState>>,
    max_attempts: u32,
    retry_backoff: Duration,
    lease_ttl: Duration,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl std::fmt::Debug for JobQueue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stats = self.stats();
        formatter
            .debug_struct("JobQueue")
            .field("queued", &stats.queued)
            .field("running", &stats.running)
            .field("handlers", &stats.handlers)
            .field("rejected", &stats.rejected)
            .field("max_attempts", &self.max_attempts)
            .finish()
    }
}

impl JobQueue {
    /// 按配置构造队列并启动 worker。
    pub fn new(config: &JobQueueConfig) -> Arc<Self> {
        let capacity = config.effective_queue_capacity();
        let workers = config.effective_worker_count();
        let (sender, receiver) = mpsc::channel(capacity);
        let queue = Arc::new(Self {
            sender,
            handlers: Arc::new(Mutex::new(HashMap::new())),
            state: Arc::new(Mutex::new(QueueState::default())),
            max_attempts: config.max_attempts(),
            retry_backoff: Duration::from_millis(config.retry_backoff_ms),
            lease_ttl: Duration::from_millis(config.effective_lease_ttl_ms()),
            workers: Mutex::new(Vec::new()),
        });
        queue.start_workers(receiver, workers);
        queue
    }

    /// 单个任务允许的执行次数（首次执行加重试次数）。
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// 重试退避基数。
    pub fn retry_backoff(&self) -> Duration {
        self.retry_backoff
    }

    /// 任务租约时长，用于崩溃恢复判定。
    pub fn lease_ttl(&self) -> Duration {
        self.lease_ttl
    }

    fn start_workers(&self, receiver: mpsc::Receiver<JobTask>, worker_count: usize) {
        let receiver = Arc::new(tokio::sync::Mutex::new(receiver));
        let semaphore = Arc::new(Semaphore::new(worker_count));
        let mut handles = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let receiver = Arc::clone(&receiver);
            let handlers = Arc::clone(&self.handlers);
            let semaphore = Arc::clone(&semaphore);
            let state = Arc::clone(&self.state);
            let retry_budget = self.max_attempts.saturating_sub(1);
            let retry_backoff = self.retry_backoff;
            handles.push(tokio::spawn(async move {
                loop {
                    let task = {
                        let mut guard = receiver.lock().await;
                        guard.recv().await
                    };
                    let Some(task) = task else {
                        break;
                    };
                    {
                        let mut guard = lock_state(&state);
                        guard.queued = guard.queued.saturating_sub(1);
                    }
                    let handler = {
                        let guard = lock_handlers(&handlers);
                        guard.get(&task.job_type).cloned()
                    };
                    match handler {
                        Some(handler) => {
                            run_with_retry(
                                handler,
                                task,
                                retry_budget,
                                retry_backoff,
                                &semaphore,
                                &state,
                            )
                            .await;
                        }
                        None => {
                            tracing::warn!(
                                worker = index,
                                job_id = task.job_id,
                                job_type = task.job_type,
                                "任务类型没有注册处理器，投递被丢弃"
                            );
                        }
                    }
                }
            }));
        }
        let mut guard = lock_workers(&self.workers);
        *guard = handles;
    }

    /// 注册某个任务类型的处理器；同一类型重复注册以最后一次为准。
    pub fn register<F>(&self, job_type: JobType, handler: F)
    where
        F: Fn(JobTask) -> JobOutcome + Send + Sync + 'static,
    {
        let mut guard = lock_handlers(&self.handlers);
        guard.insert(job_type.code(), Arc::new(handler));
    }

    /// 是否已注册某个任务类型的处理器。
    pub fn supports(&self, job_type: JobType) -> bool {
        self.supports_type(job_type.code())
    }

    /// 按类型 code 判断是否已注册处理器。
    fn supports_type(&self, job_type: i32) -> bool {
        lock_handlers(&self.handlers).contains_key(&job_type)
    }

    /// 提交任务。
    ///
    /// 任务类型没有注册处理器、或队列已满时返回 JOB_QUEUE_UNAVAILABLE，
    /// 调用方应把任务标记为失败并提示稍后重试，不得绕过队列无上限地直接执行。
    pub fn submit(&self, task: JobTask) -> Result<(), AppError> {
        if !self.supports_type(task.job_type) {
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                format!("任务类型 {} 未注册处理器", task.job_type),
            ));
        }
        {
            let mut guard = lock_state(&self.state);
            guard.queued += 1;
        }
        match self.sender.try_send(task) {
            Ok(()) => Ok(()),
            Err(error) => {
                {
                    let mut guard = lock_state(&self.state);
                    guard.queued = guard.queued.saturating_sub(1);
                    guard.rejected += 1;
                }
                tracing::warn!(error = %error, "任务队列投递失败");
                Err(AppError::with_message(
                    ErrorCode::JobQueueUnavailable,
                    "任务队列不可用，请稍后重试",
                ))
            }
        }
    }

    /// 队列统计快照。
    pub fn stats(&self) -> JobQueueStats {
        let guard = lock_state(&self.state);
        let handlers = lock_handlers(&self.handlers).len();
        JobQueueStats {
            queued: guard.queued,
            running: guard.running,
            handlers,
            rejected: guard.rejected,
        }
    }

    /// 扫描数据库中未完成的任务并重新投递，返回投递成功数量。
    ///
    /// 分两步：
    ///
    /// 1. 把租约已过期的 Running 任务退回 Pending（进程崩溃遗留），attempts 保留；
    /// 2. 把窗口内的 Pending 任务重新投递，尝试次数已用尽的直接写成 Failed。
    pub async fn recover_pending(
        &self,
        database: &DatabaseConnection,
        lookback_ms: u64,
    ) -> Result<usize, AppError> {
        let lookback = Duration::from_millis(lookback_ms);
        let lifecycle = JobLifecycle::new(database.clone());
        let requeued = lifecycle.requeue_expired_running(Some(lookback)).await?;
        if requeued > 0 {
            tracing::warn!(requeued, "启动恢复：租约过期的运行中任务已退回待执行");
        }
        let threshold = chrono::Utc::now().fixed_offset()
            - chrono::Duration::from_std(lookback).unwrap_or_else(|_| chrono::Duration::days(1));
        let rows = job::Entity::find()
            .filter(job::Column::Status.eq(JobStatus::Pending.code()))
            .filter(job::Column::CreatedAt.gte(threshold))
            .order_by_asc(job::Column::Id)
            .limit(10_000)
            .all(database)
            .await
            .map_err(|error| {
                tracing::error!(%error, "查询待恢复任务失败");
                AppError::new(ErrorCode::InternalError).with_source(error)
            })?;
        let mut submitted = 0_usize;
        let mut exhausted = 0_usize;
        for row in rows {
            let Ok(job_type) = JobType::from_code(row.job_type) else {
                continue;
            };
            if !self.supports(job_type) {
                continue;
            }
            let attempts = u32::try_from(row.attempts).unwrap_or(u32::MAX);
            if attempts >= self.max_attempts {
                lifecycle
                    .mark_pending_failed(row.id, "任务重试次数已用尽，请重新提交（启动恢复）")
                    .await?;
                exhausted += 1;
                continue;
            }
            if self.submit(JobTask::new(row.id, job_type)).is_ok() {
                submitted += 1;
            }
        }
        if exhausted > 0 {
            tracing::warn!(exhausted, "启动恢复：重试次数已用尽的任务已标记失败");
        }
        if submitted > 0 {
            tracing::info!(submitted, "启动恢复：重新投递未完成任务");
        }
        Ok(submitted)
    }

    /// 中止所有 worker，用于测试与进程退出前的兜底。
    pub fn shutdown(&self) {
        let handles = {
            let mut guard = lock_workers(&self.workers);
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            handle.abort();
        }
    }
}

/// 取队列状态锁；锁中毒时继续使用内部数据，避免单个 panic 使队列永久不可用。
fn lock_state(state: &Mutex<QueueState>) -> std::sync::MutexGuard<'_, QueueState> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 取处理器注册表锁；锁中毒时继续使用内部数据。
fn lock_handlers(
    handlers: &Mutex<HashMap<i32, JobHandler>>,
) -> std::sync::MutexGuard<'_, HashMap<i32, JobHandler>> {
    handlers
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 取 worker 注册表锁；锁中毒时继续使用内部数据。
fn lock_workers(
    workers: &Mutex<Vec<JoinHandle<()>>>,
) -> std::sync::MutexGuard<'_, Vec<JoinHandle<()>>> {
    workers
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 执行处理器，失败时按指数退避重投。
///
/// 处理器在重试用尽时必须自行写入终态并返回 Ok，因此这里的 retry_budget 只是
/// 兜底上限，正常情况下由处理器决定重试何时结束。
async fn run_with_retry(
    handler: JobHandler,
    task: JobTask,
    retry_budget: u32,
    backoff: Duration,
    semaphore: &Arc<Semaphore>,
    state: &Mutex<QueueState>,
) {
    let mut attempt = 0_u32;
    loop {
        // 只在真正执行处理器时占用并发许可；退避等待期间许可归还给队列，
        // 其它任务不必因某个任务 sleep 而排队等待。
        let Ok(permit) = Arc::clone(semaphore).acquire_owned().await else {
            tracing::warn!(job_id = task.job_id, "任务队列信号量已关闭，放弃重试");
            return;
        };
        {
            let mut guard = lock_state(state);
            guard.running += 1;
        }
        // 处理器放在独立任务里轮询：业务 future 里的 panic 会被 join 捕获，
        // 不会带走 worker 本身，队列因此保持可用。
        let outcome = match tokio::spawn(handler(task.clone())).await {
            Ok(result) => result,
            Err(join_error) => {
                if join_error.is_cancelled() {
                    tracing::warn!(job_id = task.job_id, "任务处理器被取消");
                    return;
                }
                tracing::error!(
                    job_id = task.job_id,
                    job_type = task.job_type,
                    error = %join_error,
                    "任务处理器崩溃，任务停留在运行中，租约过期后由启动恢复回收"
                );
                Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "任务处理器异常退出",
                ))
            }
        };
        {
            let mut guard = lock_state(state);
            guard.running = guard.running.saturating_sub(1);
        }
        drop(permit);
        match outcome {
            Ok(()) => return,
            Err(error) => {
                if attempt >= retry_budget {
                    tracing::error!(
                        job_id = task.job_id,
                        job_type = task.job_type,
                        attempt,
                        %error,
                        "任务失败且重试预算已用尽，不再重投"
                    );
                    return;
                }
                attempt += 1;
                let wait = backoff.saturating_mul(1_u32 << attempt.min(6));
                tracing::warn!(
                    job_id = task.job_id,
                    job_type = task.job_type,
                    attempt,
                    wait_ms = wait.as_millis(),
                    %error,
                    "任务执行失败，退避后重试"
                );
                tokio::time::sleep(wait).await;
            }
        }
    }
}
