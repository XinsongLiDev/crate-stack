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
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};
use cratestack_config::JobQueueConfig;
use cratestack_infra::entity::job;
use futures_util::future::{BoxFuture, FutureExt};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::lifecycle::JobLifecycle;
use super::model::{JobStatus, JobType};

/// 单次任务执行结果：Ok 表示任务已进入终态或无需再执行，Err 表示可重试的失败。
pub type JobOutcome = BoxFuture<'static, Result<(), AppError>>;

/// 启动恢复单批扫描行数。
const RECOVERY_BATCH_SIZE: u64 = 500;

/// 任务处理器：每次调用返回一次执行结果，由队列负责退避与重投。
pub type JobHandler = Arc<dyn Fn(JobTask) -> JobOutcome + Send + Sync>;

/// 队列中断任务时的处理动作。
#[derive(Debug, Clone, Copy)]
pub enum JobInterruptAction {
    /// 把任务退回待执行并保留重试状态（panic 等失败路径，attempts 已计入）。
    Requeue {
        /// 写入任务记录的说明。
        message: &'static str,
    },
    /// 把因停机中断的任务退回待执行，不计作一次失败尝试（回退领取时自增的 attempts）。
    RequeueInterrupted {
        /// 写入任务记录的说明。
        message: &'static str,
    },
    /// 把任务写成失败终态。
    Fail {
        /// 写入任务记录的失败原因。
        message: &'static str,
    },
}

/// 任务中断钩子：用于 job 表之外维护真实状态的业务任务（例如 rustup 同步）。
pub type JobInterruptHook = Arc<
    dyn Fn(JobTask, JobInterruptAction) -> BoxFuture<'static, Result<bool, AppError>> + Send + Sync,
>;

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
    /// 最近一次启动恢复中重试次数用尽而标记失败的任务数。
    pub recovery_exhausted: u64,
    /// 最近一次启动恢复中超出恢复窗口、未自动重新投递的待执行任务数。
    pub recovery_out_of_window: u64,
    /// 最近一次启动恢复中任务类型 code 无法识别的行数。
    pub recovery_unknown_type: u64,
    /// 最近一次启动恢复中当前进程未注册处理器而跳过的行数。
    pub recovery_unsupported: u64,
    /// 最近一次启动恢复中跳过的 RustupSync 镜像行数。
    pub recovery_rustup_mirror: u64,
}

#[derive(Debug, Default)]
struct QueueState {
    queued: usize,
    running: usize,
    rejected: u64,
    shutting_down: bool,
    next_active_id: u64,
    active: HashMap<u64, JobTask>,
    recovery_exhausted: u64,
    recovery_out_of_window: u64,
    recovery_unknown_type: u64,
    recovery_unsupported: u64,
    recovery_rustup_mirror: u64,
}

/// 进程内任务队列。
///
/// 队列本身只在恢复与重投时接触数据库；任务状态由处理器通过 JobLifecycle 维护。
pub struct JobQueue {
    sender: mpsc::Sender<JobTask>,
    handlers: Arc<Mutex<HashMap<i32, JobHandler>>>,
    interrupt_hooks: Arc<Mutex<HashMap<i32, JobInterruptHook>>>,
    database: Option<DatabaseConnection>,
    state: Arc<Mutex<QueueState>>,
    max_attempts: u32,
    retry_backoff: Duration,
    lease_ttl: Duration,
    clock: Clock,
    cancel: CancellationToken,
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
            .field("recovery_out_of_window", &stats.recovery_out_of_window)
            .field("recovery_exhausted", &stats.recovery_exhausted)
            .field("max_attempts", &self.max_attempts)
            .finish()
    }
}

impl JobQueue {
    /// 按配置构造队列并启动 worker。
    ///
    /// database 为 None 时队列只执行内存中的处理器调用，不做租约续期与中断状态写回，
    /// 供不需要数据库的单元测试使用。
    pub fn new(config: &JobQueueConfig, database: Option<DatabaseConnection>) -> Arc<Self> {
        Self::new_with_clock(config, database, Clock::system())
    }

    /// 使用指定时钟构造队列并启动 worker。
    ///
    /// 时钟用于恢复扫描、租约心跳与停机写回；测试可注入受控时间避免真实等待。
    pub fn new_with_clock(
        config: &JobQueueConfig,
        database: Option<DatabaseConnection>,
        clock: Clock,
    ) -> Arc<Self> {
        let capacity = config.effective_queue_capacity();
        let workers = config.effective_worker_count();
        let (sender, receiver) = mpsc::channel(capacity);
        let queue = Arc::new(Self {
            sender,
            handlers: Arc::new(Mutex::new(HashMap::new())),
            interrupt_hooks: Arc::new(Mutex::new(HashMap::new())),
            database,
            state: Arc::new(Mutex::new(QueueState::default())),
            max_attempts: config.max_attempts(),
            retry_backoff: Duration::from_millis(config.retry_backoff_ms),
            lease_ttl: Duration::from_millis(config.effective_lease_ttl_ms()),
            clock,
            cancel: CancellationToken::new(),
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
        let cancel = self.cancel.clone();
        let lease_ttl = self.lease_ttl;
        let interrupt = InterruptContext {
            database: self.database.clone(),
            hooks: Arc::clone(&self.interrupt_hooks),
            clock: self.clock.clone(),
        };
        let mut handles = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let receiver = Arc::clone(&receiver);
            let handlers = Arc::clone(&self.handlers);
            let semaphore = Arc::clone(&semaphore);
            let state = Arc::clone(&self.state);
            let cancel = cancel.clone();
            let interrupt = interrupt.clone();
            let retry_budget = self.max_attempts.saturating_sub(1);
            let retry_backoff = self.retry_backoff;
            handles.push(tokio::spawn(async move {
                loop {
                    let task = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => None,
                        task = async { receiver.lock().await.recv().await } => task,
                    };
                    let Some(task) = task else {
                        break;
                    };
                    let active_id = {
                        let mut guard = lock_state(&state);
                        guard.queued = guard.queued.saturating_sub(1);
                        guard.next_active_id = guard.next_active_id.wrapping_add(1);
                        let id = guard.next_active_id;
                        guard.active.insert(id, task.clone());
                        id
                    };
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
                                lease_ttl,
                                &interrupt,
                                &cancel,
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
                    {
                        let mut guard = lock_state(&state);
                        guard.active.remove(&active_id);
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

    /// 注册某个任务类型的中断钩子；未注册时使用 job 表租约按默认语义写回。
    pub fn register_interrupt_hook<F>(&self, job_type: JobType, hook: F)
    where
        F: Fn(JobTask, JobInterruptAction) -> BoxFuture<'static, Result<bool, AppError>>
            + Send
            + Sync
            + 'static,
    {
        let mut guard = lock_interrupt_hooks(&self.interrupt_hooks);
        guard.insert(job_type.code(), Arc::new(hook));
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
            if guard.shutting_down {
                return Err(AppError::with_message(
                    ErrorCode::JobQueueUnavailable,
                    "任务队列正在关闭，请稍后重试",
                ));
            }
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
            recovery_exhausted: guard.recovery_exhausted,
            recovery_out_of_window: guard.recovery_out_of_window,
            recovery_unknown_type: guard.recovery_unknown_type,
            recovery_unsupported: guard.recovery_unsupported,
            recovery_rustup_mirror: guard.recovery_rustup_mirror,
        }
    }

    /// 启动恢复专用投递：队列满时等待容量释放，不丢弃待恢复任务。
    async fn submit_recovery(&self, task: JobTask) -> Result<(), AppError> {
        if !self.supports_type(task.job_type) {
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                format!("任务类型 {} 未注册处理器", task.job_type),
            ));
        }
        {
            let mut guard = lock_state(&self.state);
            if guard.shutting_down {
                return Err(AppError::with_message(
                    ErrorCode::JobQueueUnavailable,
                    "任务队列正在关闭，无法恢复待执行任务",
                ));
            }
            guard.queued += 1;
        }
        match self.sender.send(task).await {
            Ok(()) => Ok(()),
            Err(error) => {
                {
                    let mut guard = lock_state(&self.state);
                    guard.queued = guard.queued.saturating_sub(1);
                    guard.rejected += 1;
                }
                tracing::warn!(error = %error, "启动恢复投递任务失败");
                Err(AppError::with_message(
                    ErrorCode::JobQueueUnavailable,
                    "任务队列不可用，恢复待执行任务失败",
                ))
            }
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
        let lifecycle = JobLifecycle::new(database.clone()).with_clock(self.clock.clone());
        let requeued = lifecycle.requeue_expired_running(Some(lookback)).await?;
        if requeued > 0 {
            tracing::warn!(requeued, "启动恢复：租约过期的运行中任务已退回待执行");
        }
        let threshold = self.clock.now().fixed_offset()
            - chrono::Duration::from_std(lookback).unwrap_or_else(|_| chrono::Duration::days(1));
        let out_of_window = job::Entity::find()
            .filter(job::Column::Status.eq(JobStatus::Pending.code()))
            .filter(job::Column::CreatedAt.lt(threshold))
            .filter(job::Column::JobType.ne(JobType::RustupSync.code()))
            .count(database)
            .await
            .map_err(|error| {
                tracing::error!(%error, "统计超出恢复窗口的待执行任务失败");
                AppError::new(ErrorCode::InternalError).with_source(error)
            })?;
        let mut submitted = 0_usize;
        let mut exhausted = 0_usize;
        let mut unknown_type = 0_u64;
        let mut unsupported = 0_u64;
        let mut rustup_mirror = 0_u64;
        let mut cursor = i64::MIN;
        loop {
            let rows = job::Entity::find()
                .filter(job::Column::Status.eq(JobStatus::Pending.code()))
                .filter(job::Column::CreatedAt.gte(threshold))
                .filter(job::Column::Id.gt(cursor))
                .order_by_asc(job::Column::Id)
                .limit(RECOVERY_BATCH_SIZE)
                .all(database)
                .await
                .map_err(|error| {
                    tracing::error!(%error, "查询待恢复任务失败");
                    AppError::new(ErrorCode::InternalError).with_source(error)
                })?;
            let batch_len = rows.len();
            if batch_len == 0 {
                break;
            }
            for row in rows {
                cursor = row.id;
                let Ok(job_type) = JobType::from_code(row.job_type) else {
                    unknown_type = unknown_type.saturating_add(1);
                    continue;
                };
                // RustupSync 的 job 行只是同步任务镜像，其真实任务在 rustup_sync_task 表，
                // 由 RustupSyncTaskService 单独恢复并投递（job_id 为同步任务 ID）。
                if job_type == JobType::RustupSync {
                    rustup_mirror = rustup_mirror.saturating_add(1);
                    continue;
                }
                if !self.supports(job_type) {
                    unsupported = unsupported.saturating_add(1);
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
                self.submit_recovery(JobTask::new(row.id, job_type)).await?;
                submitted += 1;
            }
            if batch_len < RECOVERY_BATCH_SIZE as usize {
                break;
            }
        }
        {
            let mut guard = lock_state(&self.state);
            guard.recovery_exhausted = u64::try_from(exhausted).unwrap_or(u64::MAX);
            guard.recovery_out_of_window = out_of_window;
            guard.recovery_unknown_type = unknown_type;
            guard.recovery_unsupported = unsupported;
            guard.recovery_rustup_mirror = rustup_mirror;
        }
        if out_of_window > 0 {
            tracing::warn!(
                out_of_window,
                lookback_ms,
                "启动恢复：存在超出恢复窗口的待执行任务，未自动重新投递，请人工处理"
            );
        }
        if exhausted > 0 {
            tracing::warn!(exhausted, "启动恢复：重试次数已用尽的任务已标记失败");
        }
        if unknown_type > 0 || unsupported > 0 || rustup_mirror > 0 {
            tracing::warn!(
                unknown_type,
                unsupported,
                rustup_mirror,
                "启动恢复：存在跳过的任务"
            );
        }
        if submitted > 0 {
            tracing::info!(submitted, "启动恢复：重新投递未完成任务");
        }
        Ok(submitted)
    }

    /// 中止所有 worker，用于测试与进程退出前的兜底。
    pub fn shutdown(&self) {
        {
            let mut guard = lock_state(&self.state);
            guard.shutting_down = true;
        }
        self.cancel.cancel();
        let handles = {
            let mut guard = lock_workers(&self.workers);
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            handle.abort();
        }
    }

    /// 优雅停止队列：不再接收新任务，等待在途任务最多 timeout，超时后中止 worker，
    /// 并把仍未完成的运行中任务交回待执行，确保立即重启可以恢复。
    pub async fn shutdown_gracefully(&self, timeout: Duration) {
        {
            let mut guard = lock_state(&self.state);
            guard.shutting_down = true;
        }
        self.cancel.cancel();
        let mut handles = {
            let mut guard = lock_workers(&self.workers);
            std::mem::take(&mut *guard)
        };
        let drained = tokio::time::timeout(timeout, async {
            for handle in &mut handles {
                if let Err(error) = handle.await
                    && !error.is_cancelled()
                {
                    tracing::warn!(%error, "任务队列 worker 异常退出");
                }
            }
        })
        .await
        .is_ok();
        if !drained {
            for handle in &handles {
                handle.abort();
            }
            for handle in handles {
                if let Err(error) = handle.await
                    && !error.is_cancelled()
                {
                    tracing::warn!(%error, "任务队列 worker 中止后异常退出");
                }
            }
        } else {
            handles.clear();
        }
        let active: Vec<JobTask> = {
            let mut guard = lock_state(&self.state);
            guard.active.drain().map(|(_, task)| task).collect()
        };
        let interrupt = InterruptContext {
            database: self.database.clone(),
            hooks: Arc::clone(&self.interrupt_hooks),
            clock: self.clock.clone(),
        };
        let mut released = 0_usize;
        for task in active {
            match interrupt
                .handle(
                    &task,
                    JobInterruptAction::RequeueInterrupted {
                        message: "服务关闭，任务退回待执行",
                    },
                )
                .await
            {
                Ok(true) => released += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(
                        job_id = task.job_id,
                        job_type = task.job_type,
                        %error,
                        "服务关闭时退回任务失败"
                    );
                }
            }
        }
        if released > 0 {
            tracing::info!(released, "服务关闭：运行中任务已退回待执行");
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

/// 取中断钩子注册表锁；锁中毒时继续使用内部数据。
fn lock_interrupt_hooks(
    hooks: &Mutex<HashMap<i32, JobInterruptHook>>,
) -> std::sync::MutexGuard<'_, HashMap<i32, JobInterruptHook>> {
    hooks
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

/// 中断任务时的默认写回上下文。
#[derive(Clone)]
struct InterruptContext {
    database: Option<DatabaseConnection>,
    hooks: Arc<Mutex<HashMap<i32, JobInterruptHook>>>,
    clock: Clock,
}

impl InterruptContext {
    /// 执行注册的中断钩子，或按默认语义写回 job 表。
    async fn handle(&self, task: &JobTask, action: JobInterruptAction) -> Result<bool, AppError> {
        let hook = {
            let guard = lock_interrupt_hooks(&self.hooks);
            guard.get(&task.job_type).cloned()
        };
        if let Some(hook) = hook {
            return hook(task.clone(), action).await;
        }
        let Some(database) = &self.database else {
            return Ok(false);
        };
        let lifecycle = JobLifecycle::new(database.clone()).with_clock(self.clock.clone());
        let Ok(job_type) = JobType::from_code(task.job_type) else {
            return Ok(false);
        };
        match action {
            JobInterruptAction::Requeue { message } => {
                lifecycle
                    .requeue_owned_running(task.job_id, job_type, message)
                    .await
            }
            JobInterruptAction::RequeueInterrupted { message } => {
                lifecycle
                    .requeue_owned_running_rollback(task.job_id, job_type, message)
                    .await
            }
            JobInterruptAction::Fail { message } => {
                if lifecycle
                    .mark_failed_owned_running(task.job_id, job_type, message)
                    .await?
                {
                    Ok(true)
                } else {
                    lifecycle.mark_pending_failed(task.job_id, message).await
                }
            }
        }
    }
}

/// 运行中任务的租约心跳；正常结束时取消并等待退出，Drop 时兜底中止。
struct LeaseHeartbeat {
    cancel: CancellationToken,
    handle: Option<JoinHandle<()>>,
}

impl LeaseHeartbeat {
    fn start(
        database: Option<DatabaseConnection>,
        task: &JobTask,
        lease_ttl: Duration,
        clock: Clock,
    ) -> Option<Self> {
        if task.job_type == JobType::RustupSync.code() {
            return None;
        }
        let database = database?;
        let job_type = JobType::from_code(task.job_type).ok()?;
        let job_id = task.job_id;
        let interval = (lease_ttl / 3).max(Duration::from_millis(1));
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = token.cancelled() => break,
                    _ = tokio::time::sleep(interval) => {}
                }
                match JobLifecycle::new(database.clone())
                    .with_clock(clock.clone())
                    .renew_lease_owned(job_id, job_type, lease_ttl)
                    .await
                {
                    Ok(true) => {}
                    // 处理器可能在首次心跳之后才完成 claim 并写入租约；
                    // 此时续租返回 false 只代表尚未进入 Running，不能停止心跳。
                    // 心跳的生命周期由处理器完成或队列取消控制。
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(job_id, %error, "任务租约续期失败");
                    }
                }
            }
        });
        Some(Self {
            cancel,
            handle: Some(handle),
        })
    }

    async fn stop(mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.handle.take()
            && let Err(error) = handle.await
            && !error.is_cancelled()
        {
            tracing::warn!(%error, "租约心跳任务异常退出");
        }
    }
}

impl Drop for LeaseHeartbeat {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.as_str()
    } else {
        "未知 panic"
    }
}

/// 执行处理器，失败时按指数退避重投。
///
/// 处理器在重试用尽时必须自行写入终态并返回 Ok，因此这里的 retry_budget 只是
/// 兜底上限，正常情况下由处理器决定重试何时结束。
// 参数由 worker 一次性传入，拆分为结构体只会增加调用点噪音，因此在此逐条列出。
#[allow(clippy::too_many_arguments)]
async fn run_with_retry(
    handler: JobHandler,
    task: JobTask,
    retry_budget: u32,
    backoff: Duration,
    semaphore: &Arc<Semaphore>,
    state: &Mutex<QueueState>,
    lease_ttl: Duration,
    interrupt: &InterruptContext,
    cancel: &CancellationToken,
) {
    let mut attempt = 0_u32;
    loop {
        // 只在真正执行处理器时占用并发许可；退避等待期间许可归还给队列，
        // 其它任务不必因某个任务 sleep 而排队等待。
        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                tracing::info!(job_id = task.job_id, "任务队列正在关闭，放弃执行排队任务");
                return;
            }
            permit = Arc::clone(semaphore).acquire_owned() => permit,
        };
        let Ok(permit) = permit else {
            tracing::warn!(job_id = task.job_id, "任务队列信号量已关闭，放弃重试");
            return;
        };
        {
            let mut guard = lock_state(state);
            guard.running += 1;
        }
        // 处理器在当前 worker 内轮询，panic 被 catch_unwind 捕获，不会带走 worker；
        // 同时启动租约心跳，避免长任务超过 lease_ttl 后被误判为崩溃遗留。
        let heartbeat = LeaseHeartbeat::start(
            interrupt.database.clone(),
            &task,
            lease_ttl,
            interrupt.clock.clone(),
        );
        let outcome = match AssertUnwindSafe(handler(task.clone())).catch_unwind().await {
            Ok(result) => result,
            Err(payload) => {
                let message = panic_message(payload.as_ref());
                tracing::error!(
                    job_id = task.job_id,
                    job_type = task.job_type,
                    error = %message,
                    "任务处理器崩溃，清理任务状态后按重试预算处理"
                );
                let action = if attempt >= retry_budget {
                    JobInterruptAction::Fail {
                        message: "任务处理器异常退出，重试次数已用尽",
                    }
                } else {
                    JobInterruptAction::Requeue {
                        message: "任务处理器异常退出，等待重试",
                    }
                };
                match interrupt.handle(&task, action).await {
                    Ok(true) => {}
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(
                            job_id = task.job_id,
                            job_type = task.job_type,
                            %error,
                            "任务处理器崩溃后的状态清理失败"
                        );
                    }
                }
                Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "任务处理器异常退出",
                ))
            }
        };
        if let Some(heartbeat) = heartbeat {
            heartbeat.stop().await;
        }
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
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        tracing::info!(job_id = task.job_id, "任务队列正在关闭，取消退避重试");
                        return;
                    }
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        }
    }
}
