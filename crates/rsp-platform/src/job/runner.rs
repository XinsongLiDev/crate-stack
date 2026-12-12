//! 进程内任务队列执行器。
//!
//! 数据库中的 `job` 表是唯一事实来源：队列只负责把投递请求派发给按任务类型注册的
//! 处理器，并保证并发上限、失败重试与启动恢复。处理器自身负责状态迁移
//! （`Pending` → `Running` → 终态），因此重复投递是幂等的。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rsp_common::{AppError, ErrorCode};
use rsp_config::JobQueueConfig;
use rsp_infra::entity::job;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;

use super::model::{JobStatus, JobType};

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

/// 任务处理器：返回一次执行的可等待句柄。
pub type JobHandler = Arc<dyn Fn(JobTask) -> JoinHandle<()> + Send + Sync>;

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
/// 队列本身不写数据库；任务状态由处理器通过 `JobLifecycle` 维护，
/// 因此进程重启后可调用 [`JobQueue::recover_pending`] 重新投递未完成任务。
pub struct JobQueue {
    sender: mpsc::Sender<JobTask>,
    handlers: Arc<Mutex<HashMap<i32, JobHandler>>>,
    state: Arc<Mutex<QueueState>>,
    retry_count: u32,
    retry_backoff: Duration,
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
            retry_count: config.retry_count,
            retry_backoff: Duration::from_millis(config.retry_backoff_ms),
            workers: Mutex::new(Vec::new()),
        });
        queue.start_workers(receiver, workers);
        queue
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
            let retry_count = self.retry_count;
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
                                retry_count,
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
        F: Fn(JobTask) -> JoinHandle<()> + Send + Sync + 'static,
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
    /// 任务类型没有注册处理器、或队列已满时返回 `JOB_QUEUE_UNAVAILABLE`，
    /// 调用方可据此回退为直接提交，避免任务被静默丢弃。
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
    /// 只处理 `Pending` 状态、创建时间在 `lookback_ms` 窗口内、且已注册处理器的任务。
    /// `Running` 状态说明上一进程执行到一半，交由运维通过任务详情判定，不做自动重放。
    pub async fn recover_pending(
        &self,
        database: &DatabaseConnection,
        lookback_ms: u64,
    ) -> Result<usize, AppError> {
        let lookback = i64::try_from(lookback_ms).unwrap_or(i64::MAX);
        let threshold =
            chrono::Utc::now().fixed_offset() - chrono::Duration::milliseconds(lookback);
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
        for row in rows {
            let Ok(job_type) = JobType::from_code(row.job_type) else {
                continue;
            };
            if !self.supports(job_type) {
                continue;
            }
            if self.submit(JobTask::new(row.id, job_type)).is_ok() {
                submitted += 1;
            }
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

async fn run_with_retry(
    handler: JobHandler,
    task: JobTask,
    retry_count: u32,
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
        let outcome = handler(task.clone()).await;
        {
            let mut guard = lock_state(state);
            guard.running = guard.running.saturating_sub(1);
        }
        drop(permit);
        match outcome {
            Ok(()) => return,
            Err(error) if error.is_cancelled() => return,
            Err(error) => {
                if attempt >= retry_count {
                    tracing::error!(
                        job_id = task.job_id,
                        job_type = task.job_type,
                        attempt,
                        %error,
                        "任务处理器异常退出，重试次数已用尽"
                    );
                    return;
                }
                attempt += 1;
                let wait = backoff.saturating_mul(attempt);
                tracing::warn!(
                    job_id = task.job_id,
                    job_type = task.job_type,
                    attempt,
                    wait_ms = wait.as_millis(),
                    "任务处理器异常退出，稍后重试"
                );
                tokio::time::sleep(wait).await;
            }
        }
    }
}
