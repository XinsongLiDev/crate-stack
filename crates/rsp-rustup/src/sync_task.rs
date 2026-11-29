//! rustup 同步任务：创建、控制、文件规划与下载编排。
//!
//! 对应 Java 版 `RustupSyncTaskServiceImpl`、`RustupSyncTaskLifecycleSupport` 与
//! `RustupSyncFileDownloadExecutor`。所有状态迁移都使用条件更新，避免并发任务互相覆盖。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use futures_util::StreamExt;
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_config::Config;
use rsp_infra::db::with_row_lock;
use rsp_infra::entity::{
    rustup_package_file, rustup_sync_task, rustup_sync_task_file, rustup_sync_task_proxy,
};
use rsp_infra::storage::{LocalStorage, StoredObject};
use rsp_platform::environment::EnvironmentService;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType};
use rsp_platform::proxy::support::build_upstream_uri;
use rsp_platform::proxy::{
    EffectiveProxyEndpoint, ProxyEndpointKind, ProxyProtocolType, ProxyService,
};
use rsp_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::path::{DIST_CACHE_ROOT, dist_cache_path, dist_request_path, normalize_version};
use crate::registry::{
    ARTIFACT_SOURCE_SYNC, PACKAGE_FILE_STATUS_DOWNLOADED, PACKAGE_FILE_STATUS_FAILED,
    RustupArtifactRegistryService, slash_path,
};
use crate::snapshot_sync::{
    RustupSnapshotOnlineSyncService, RustupSnapshotSyncRequest, SNAPSHOT_MODE_METADATA,
    normalize_hash, resolve_mode,
};

/// 任务状态：待运行。
pub const TASK_STATUS_PENDING: i32 = 1;
/// 任务状态：运行中。
pub const TASK_STATUS_RUNNING: i32 = 2;
/// 任务状态：已暂停。
pub const TASK_STATUS_PAUSED: i32 = 3;
/// 任务状态：停止中。
pub const TASK_STATUS_STOPPING: i32 = 4;
/// 任务状态：已停止。
pub const TASK_STATUS_STOPPED: i32 = 5;
/// 任务状态：成功。
pub const TASK_STATUS_SUCCESS: i32 = 6;
/// 任务状态：部分失败。
pub const TASK_STATUS_PARTIAL_FAILED: i32 = 7;
/// 任务状态：失败。
pub const TASK_STATUS_FAILED: i32 = 8;
/// 任务状态：已取消。
pub const TASK_STATUS_CANCELED: i32 = 9;
/// 任务状态：取消中。
pub const TASK_STATUS_CANCELING: i32 = 10;

/// 任务阶段：解析元数据。
pub const TASK_PHASE_METADATA: i32 = 1;
/// 任务阶段：规划文件。
pub const TASK_PHASE_PLANNING: i32 = 2;
/// 任务阶段：下载文件。
pub const TASK_PHASE_DOWNLOADING: i32 = 3;
/// 任务阶段：已完成。
pub const TASK_PHASE_COMPLETED: i32 = 5;

/// 文件状态：待下载。
pub const FILE_STATUS_PENDING: i32 = 1;
/// 文件状态：已排队。
pub const FILE_STATUS_QUEUED: i32 = 2;
/// 文件状态：下载中。
pub const FILE_STATUS_RUNNING: i32 = 3;
/// 文件状态：已暂停。
pub const FILE_STATUS_PAUSED: i32 = 4;
/// 文件状态：已下载。
pub const FILE_STATUS_DOWNLOADED: i32 = 5;
/// 文件状态：失败。
pub const FILE_STATUS_FAILED: i32 = 6;
/// 文件状态：跳过。
pub const FILE_STATUS_SKIPPED: i32 = 7;

/// 控制动作：暂停。
pub const ACTION_PAUSE: i32 = 1;
/// 控制动作：继续。
pub const ACTION_RESUME: i32 = 2;
/// 控制动作：停止。
pub const ACTION_STOP: i32 = 3;
/// 控制动作：取消。
pub const ACTION_CANCEL: i32 = 4;
/// 控制动作：重跑失败文件。
pub const ACTION_RETRY_FAILED: i32 = 5;
/// 控制动作：删除。
pub const ACTION_DELETE: i32 = 6;

/// 代理选择模式：自动。
pub const PROXY_SELECTION_AUTO: i32 = 1;
/// 代理选择模式：指定。
pub const PROXY_SELECTION_INCLUDE: i32 = 2;

/// 任务列表默认每页数量。
pub const TASK_DEFAULT_PAGE_SIZE: u64 = 20;
/// 任务文件列表默认每页数量。
pub const TASK_FILE_DEFAULT_PAGE_SIZE: u64 = 50;
/// 实时视图文件默认每页数量。
pub const TASK_LIVE_FILE_PAGE_SIZE: u64 = 100;
/// 指定代理时起始优先级。
const INCLUDE_PRIORITY_START: i32 = 10;
/// 指定代理时优先级步长。
const INCLUDE_PRIORITY_STEP: i32 = 10;
/// 错误摘要最大长度。
const ERROR_MESSAGE_MAX_LEN: usize = 1_000;
/// 下载临时目录。
const DOWNLOAD_TMP_ROOT: &str = "tmp/rustup-download";
/// 进度落库间隔字节数，8 MiB。
const PROGRESS_UPDATE_BYTES: u64 = 8 * 1024 * 1024;
/// 进度落库间隔时间。
const PROGRESS_UPDATE_INTERVAL: Duration = Duration::from_secs(1);

/// 进程内下载并发信号量。
static DOWNLOAD_SEMAPHORE: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();

/// 创建 rustup 同步任务请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRustupSyncTaskRequest {
    /// channel 名称，与 version 二选一。
    pub channel: Option<String>,
    /// 单个 target triple。
    pub target: Option<String>,
    /// 目标版本。
    pub version: Option<String>,
    /// 同步模式 code。
    pub mode: Option<i32>,
    /// 是否同步 rustup update-root 资源。
    pub include_rustup: Option<bool>,
    /// host triple 过滤条件。
    #[serde(default)]
    pub host_triples: Vec<String>,
    /// target triple 过滤条件。
    #[serde(default)]
    pub target_triples: Vec<String>,
    /// 组件过滤条件。
    #[serde(default)]
    pub components: Vec<String>,
    /// 代理选择模式 code。
    pub proxy_selection_mode: Option<i32>,
    /// 指定代理仓库 ID。
    #[serde(default)]
    pub proxy_repository_ids: Vec<i64>,
}

/// 同步任务视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskView {
    /// 任务 ID。
    pub id: i64,
    /// 关联 job ID。
    pub job_id: Option<i64>,
    /// 关联快照 ID。
    pub snapshot_id: Option<i64>,
    /// 请求版本。
    pub requested_version: String,
    /// 解析后版本。
    pub resolved_version: Option<String>,
    /// 同步模式 code。
    pub sync_mode: i32,
    /// 是否同步 update-root。
    pub include_rustup: bool,
    /// 任务状态 code。
    pub status: i32,
    /// 任务阶段 code。
    pub phase: i32,
    /// 代理选择模式 code。
    pub proxy_selection_mode: i32,
    /// 文件总数。
    pub total_files: i64,
    /// 已完成文件数。
    pub finished_files: i64,
    /// 失败文件数。
    pub failed_files: i64,
    /// 跳过文件数。
    pub skipped_files: i64,
    /// 总字节数。
    pub total_bytes: i64,
    /// 已下载字节数。
    pub downloaded_bytes: i64,
    /// 是否请求暂停。
    pub pause_requested: bool,
    /// 是否请求停止。
    pub stop_requested: bool,
    /// 错误摘要。
    pub error_message: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<FixedOffset>,
    /// 更新时间。
    pub updated_at: DateTime<FixedOffset>,
}

impl RustupSyncTaskView {
    /// 由实体构造视图。
    pub fn from_model(model: &rustup_sync_task::Model) -> Self {
        Self {
            id: model.id,
            job_id: model.job_id,
            snapshot_id: model.snapshot_id,
            requested_version: model.requested_version.clone(),
            resolved_version: model.resolved_version.clone(),
            sync_mode: model.sync_mode,
            include_rustup: model.include_rustup,
            status: model.status,
            phase: model.phase,
            proxy_selection_mode: model.proxy_selection_mode,
            total_files: model.total_files,
            finished_files: model.finished_files,
            failed_files: model.failed_files,
            skipped_files: model.skipped_files,
            total_bytes: model.total_bytes,
            downloaded_bytes: model.downloaded_bytes,
            pause_requested: model.pause_requested,
            stop_requested: model.stop_requested,
            error_message: model.error_message.clone(),
            created_at: model.created_at,
            updated_at: model.updated_at,
        }
    }
}

/// 同步任务文件视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskFileView {
    /// 文件任务 ID。
    pub id: i64,
    /// 所属任务 ID。
    pub task_id: i64,
    /// 快照 ID。
    pub snapshot_id: i64,
    /// 包文件 ID。
    pub rustup_package_file_id: i64,
    /// 文件状态 code。
    pub status: i32,
    /// 上游地址。
    pub upstream_url: String,
    /// 缓存相对路径。
    pub cache_path: String,
    /// 临时文件相对路径。
    pub temp_path: Option<String>,
    /// 期望摘要。
    pub expected_sha256: Option<String>,
    /// 期望字节数。
    pub expected_size_bytes: i64,
    /// 已下载字节数。
    pub downloaded_bytes: i64,
    /// 重试次数。
    pub retry_count: i32,
    /// 最近使用的代理仓库 ID。
    pub last_proxy_repository_id: Option<i64>,
    /// 最近错误。
    pub last_error: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<FixedOffset>,
    /// 更新时间。
    pub updated_at: DateTime<FixedOffset>,
}

impl RustupSyncTaskFileView {
    /// 由实体构造视图。
    pub fn from_model(model: &rustup_sync_task_file::Model) -> Self {
        Self {
            id: model.id,
            task_id: model.task_id,
            snapshot_id: model.snapshot_id,
            rustup_package_file_id: model.rustup_package_file_id,
            status: model.status,
            upstream_url: model.upstream_url.clone(),
            cache_path: model.cache_path.clone(),
            temp_path: model.temp_path.clone(),
            expected_sha256: model.expected_sha256.clone(),
            expected_size_bytes: model.expected_size_bytes,
            downloaded_bytes: model.downloaded_bytes,
            retry_count: model.retry_count,
            last_proxy_repository_id: model.last_proxy_repository_id,
            last_error: model.last_error.clone(),
            created_at: model.created_at,
            updated_at: model.updated_at,
        }
    }
}

/// 文件状态计数。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskFileCountsView {
    /// 总数。
    pub total: i64,
    /// 待下载。
    pub pending: i64,
    /// 已排队。
    pub queued: i64,
    /// 下载中。
    pub running: i64,
    /// 已暂停。
    pub paused: i64,
    /// 已下载。
    pub downloaded: i64,
    /// 失败。
    pub failed: i64,
    /// 跳过。
    pub skipped: i64,
}

/// 同步任务实时视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskLiveView {
    /// 任务视图。
    pub task: RustupSyncTaskView,
    /// host triple 过滤条件。
    pub host_triples: Vec<String>,
    /// target triple 过滤条件。
    pub target_triples: Vec<String>,
    /// 组件过滤条件。
    pub components: Vec<String>,
    /// 代理仓库 ID 列表。
    pub proxy_repository_ids: Vec<i64>,
    /// 当前可用动作。
    pub available_actions: Vec<i32>,
    /// 文件状态计数。
    pub file_counts: RustupSyncTaskFileCountsView,
    /// 文件分页。
    pub files: PageResult<RustupSyncTaskFileView>,
    /// 进度百分比。
    pub progress_percent: i32,
    /// 服务端时间。
    pub server_time: DateTime<FixedOffset>,
}

/// 同步任务控制结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskControlView {
    /// 任务视图。
    pub task: RustupSyncTaskView,
    /// 操作提示。
    pub message: String,
}

/// 代理快照行。
#[derive(Debug, Clone)]
struct ProxySnapshot {
    proxy_repository_id: Option<i64>,
    proxy_code: Option<String>,
    priority: i32,
    rustup_dist_url: String,
    connect_timeout_ms: Option<i32>,
    read_timeout_ms: Option<i32>,
    response_timeout_ms: Option<i32>,
    download_idle_timeout_ms: Option<i32>,
    download_total_timeout_ms: Option<i32>,
    retry_count: Option<i32>,
    retry_backoff_ms: Option<i32>,
    max_redirects: Option<i32>,
    max_concurrent_downloads: Option<i32>,
    http_proxy_url: Option<String>,
    tls_verify: Option<bool>,
    user_agent: Option<String>,
}

impl ProxySnapshot {
    fn from_endpoint(endpoint: &EffectiveProxyEndpoint) -> Option<Self> {
        let root = endpoint.root()?.to_owned();
        Some(Self {
            proxy_repository_id: endpoint.proxy_repository_id,
            proxy_code: endpoint.proxy_code.clone(),
            priority: endpoint.binding_priority.unwrap_or(0),
            rustup_dist_url: root,
            connect_timeout_ms: endpoint.connect_timeout_ms,
            read_timeout_ms: endpoint.read_timeout_ms,
            response_timeout_ms: endpoint.response_timeout_ms,
            download_idle_timeout_ms: endpoint.download_idle_timeout_ms,
            download_total_timeout_ms: endpoint.download_total_timeout_ms,
            retry_count: endpoint.retry_count,
            retry_backoff_ms: endpoint.retry_backoff_ms,
            max_redirects: endpoint.max_redirects,
            max_concurrent_downloads: endpoint.max_concurrent_downloads,
            http_proxy_url: endpoint.http_proxy_url.clone(),
            tls_verify: endpoint.tls_verify,
            user_agent: endpoint.user_agent.clone(),
        })
    }

    fn to_endpoint(&self) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            repository_code: DEFAULT_RUSTUP_REPOSITORY_CODE.to_owned(),
            proxy_repository_id: self.proxy_repository_id,
            proxy_code: self.proxy_code.clone(),
            endpoint_kind: ProxyEndpointKind::RustupDist.code(),
            upstream_root: Some(self.rustup_dist_url.clone()),
            connect_timeout_ms: self.connect_timeout_ms,
            read_timeout_ms: self.read_timeout_ms,
            response_timeout_ms: self.response_timeout_ms,
            download_idle_timeout_ms: self.download_idle_timeout_ms,
            download_total_timeout_ms: self.download_total_timeout_ms,
            retry_count: self.retry_count,
            retry_backoff_ms: self.retry_backoff_ms,
            max_redirects: self.max_redirects,
            max_concurrent_downloads: self.max_concurrent_downloads,
            http_proxy_url: self.http_proxy_url.clone(),
            tls_verify: self.tls_verify,
            user_agent: self.user_agent.clone(),
            binding_priority: Some(self.priority),
        }
    }
}

/// rustup 同步任务服务。
#[derive(Debug, Clone)]
pub struct RustupSyncTaskService {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    queue: Option<std::sync::Arc<JobQueue>>,
}

impl RustupSyncTaskService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        Self {
            db,
            config,
            storage,
            queue: None,
        }
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    fn lifecycle(&self) -> JobLifecycle {
        JobLifecycle::new(self.db.clone())
    }

    fn registry(&self) -> RustupArtifactRegistryService {
        RustupArtifactRegistryService::new(self.db.clone(), self.storage.clone())
    }

    fn snapshot_sync(&self) -> RustupSnapshotOnlineSyncService {
        RustupSnapshotOnlineSyncService::new(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
        )
    }

    /// 创建同步任务。
    pub async fn create_task(
        &self,
        request: Option<CreateRustupSyncTaskRequest>,
    ) -> Result<RustupSyncTaskView, AppError> {
        let request = request.unwrap_or_default();
        let sync_mode = resolve_mode(request.mode)?;
        let proxy_mode = resolve_proxy_selection_mode(request.proxy_selection_mode)?;
        let raw_version = first_present(request.version.as_deref(), request.channel.as_deref());
        let requested_version = normalize_version(raw_version.unwrap_or_default())?;
        let host_triples = normalize_list(request.host_triples.iter().map(String::as_str));
        let mut target_triples = normalize_list(request.target_triples.iter().map(String::as_str));
        if target_triples.is_empty()
            && let Some(target) = request.target.as_deref()
        {
            target_triples = normalize_list(std::iter::once(target));
        }
        let components = normalize_list(request.components.iter().map(String::as_str));
        let proxies = self
            .resolve_proxy_snapshots(proxy_mode, &request.proxy_repository_ids)
            .await?;
        let request_json = serde_json::to_string(&request)
            .map_err(|error| AppError::new(ErrorCode::RustupSyncJsonInvalid).with_source(error))?;
        let job = self
            .lifecycle()
            .create(
                JobType::RustupSync,
                &format!("rustup 同步 {requested_version}"),
                Some(&request_json),
            )
            .await?;
        let run_token = Uuid::new_v4().to_string();
        let now = Utc::now().fixed_offset();
        let model = rustup_sync_task::ActiveModel {
            job_id: Set(Some(job.id)),
            jobrunr_job_id: Set(Some(run_token.clone())),
            requested_version: Set(requested_version),
            sync_mode: Set(sync_mode),
            include_rustup: Set(request.include_rustup.unwrap_or(false)),
            status: Set(TASK_STATUS_PENDING),
            phase: Set(TASK_PHASE_METADATA),
            proxy_selection_mode: Set(proxy_mode),
            host_triples_json: Set(Some(serde_json::to_string(&host_triples).map_err(
                |error| AppError::new(ErrorCode::RustupSyncJsonInvalid).with_source(error),
            )?)),
            target_triples_json: Set(Some(serde_json::to_string(&target_triples).map_err(
                |error| AppError::new(ErrorCode::RustupSyncJsonInvalid).with_source(error),
            )?)),
            components_json: Set(Some(serde_json::to_string(&components).map_err(
                |error| AppError::new(ErrorCode::RustupSyncJsonInvalid).with_source(error),
            )?)),
            total_files: Set(0),
            finished_files: Set(0),
            failed_files: Set(0),
            skipped_files: Set(0),
            total_bytes: Set(0),
            downloaded_bytes: Set(0),
            pause_requested: Set(false),
            stop_requested: Set(false),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let task_id = match self.insert_task(model, proxies).await {
            Ok(task_id) => task_id,
            Err(error) => {
                let message = describe_error(&error);
                let _ = self.lifecycle().mark_pending_failed(job.id, &message).await;
                return Err(error);
            }
        };
        self.spawn_run_task(task_id, run_token);
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskView::from_model(&task))
    }

    /// 分页查询任务。
    pub async fn list(
        &self,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskView>, AppError> {
        let page = normalize_page(page.unwrap_or(1));
        let size = normalize_size(size.unwrap_or(TASK_DEFAULT_PAGE_SIZE));
        let mut query = rustup_sync_task::Entity::find();
        if let Some(status) = status {
            query = query.filter(rustup_sync_task::Column::Status.eq(status));
        }
        let paginator = query
            .order_by_desc(rustup_sync_task::Column::CreatedAt)
            .order_by_desc(rustup_sync_task::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items = rows.iter().map(RustupSyncTaskView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询单个任务。
    pub async fn get(&self, task_id: i64) -> Result<RustupSyncTaskView, AppError> {
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskView::from_model(&task))
    }

    /// 分页查询任务文件。
    pub async fn list_files(
        &self,
        task_id: i64,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskFileView>, AppError> {
        self.require_task(task_id).await?;
        self.file_page(task_id, page, size, status).await
    }

    /// 实时视图。
    pub async fn live(
        &self,
        task_id: i64,
        file_page: Option<u64>,
        file_size: Option<u64>,
        file_status: Option<i32>,
    ) -> Result<RustupSyncTaskLiveView, AppError> {
        let task = self.require_task(task_id).await?;
        if let Some(status) = file_status {
            validate_file_status(status)?;
        }
        let counters = self.task_file_counters(task_id).await?;
        let proxy_repository_ids = self.task_proxy_ids(task_id).await?;
        let files = self
            .file_page(task_id, file_page, file_size, file_status)
            .await?;
        let host_triples = read_string_list(task.host_triples_json.as_deref())?;
        let target_triples = read_string_list(task.target_triples_json.as_deref())?;
        let components = read_string_list(task.components_json.as_deref())?;
        Ok(RustupSyncTaskLiveView {
            available_actions: available_actions(task.status),
            file_counts: counters.to_view(),
            progress_percent: progress_percent(&task, &counters),
            task: RustupSyncTaskView::from_model(&task),
            host_triples,
            target_triples,
            components,
            proxy_repository_ids,
            files,
            server_time: Utc::now().fixed_offset(),
        })
    }

    /// 暂停任务。
    pub async fn pause(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = Utc::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PAUSED),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskTerminal,
                "已结束任务不能暂停",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.sync_job(task_id, Some("任务已暂停")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "任务已暂停".to_owned(),
        })
    }

    /// 继续任务。
    pub async fn resume(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        if task.status == TASK_STATUS_SUCCESS {
            return Err(AppError::new(ErrorCode::RustupSyncTaskDone));
        }
        if !matches!(task.status, TASK_STATUS_PAUSED | TASK_STATUS_STOPPED) {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskNotResumable,
                "只有暂停或停止的任务可以继续",
            ));
        }
        let run_token = Uuid::new_v4().to_string();
        let now = Utc::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PENDING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(false))
            .col_expr(
                rustup_sync_task::Column::JobrunrJobId,
                Expr::value(Some(run_token.clone())),
            )
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(
                rustup_sync_task::Column::Status.is_in([TASK_STATUS_PAUSED, TASK_STATUS_STOPPED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskStatusInvalid,
                "任务状态已变化，请刷新后重试",
            ));
        }
        self.reset_active_files(task_id, &run_token).await?;
        self.spawn_run_task(task_id, run_token);
        self.sync_job(task_id, Some("任务已继续")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "任务已继续".to_owned(),
        })
    }

    /// 停止任务。
    pub async fn stop(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = Utc::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_STOPPING),
            )
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskTerminal,
                "已结束任务不能停止",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.refresh_task_counters(task_id).await?;
        let task = self.require_task(task_id).await?;
        let message = if task.status == TASK_STATUS_STOPPED {
            "任务已停止"
        } else {
            "任务正在停止"
        };
        self.sync_job(task_id, Some(message)).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: message.to_owned(),
        })
    }

    /// 取消任务。
    pub async fn cancel(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = Utc::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_CANCELING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskTerminal,
                "已结束任务不能取消",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.refresh_task_counters(task_id).await?;
        let task = self.require_task(task_id).await?;
        let message = if task.status == TASK_STATUS_CANCELED {
            "任务已取消"
        } else {
            "任务正在取消"
        };
        self.sync_job(task_id, Some(message)).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: message.to_owned(),
        })
    }

    /// 重跑失败文件。
    pub async fn retry_failed(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        if !matches!(task.status, TASK_STATUS_PARTIAL_FAILED | TASK_STATUS_FAILED) {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskNotRetryable,
                "只有失败终态任务可以重跑失败文件",
            ));
        }
        let run_token = Uuid::new_v4().to_string();
        let now = Utc::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PENDING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(false))
            .col_expr(
                rustup_sync_task::Column::JobrunrJobId,
                Expr::value(Some(run_token.clone())),
            )
            .col_expr(
                rustup_sync_task::Column::ErrorMessage,
                Expr::value(None::<String>),
            )
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(
                rustup_sync_task::Column::Status
                    .is_in([TASK_STATUS_PARTIAL_FAILED, TASK_STATUS_FAILED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncTaskStatusInvalid,
                "任务状态已变化，请刷新后重试",
            ));
        }
        self.reset_failed_files(task_id, &run_token).await?;
        self.spawn_run_task(task_id, run_token);
        self.sync_job(task_id, Some("失败文件已重新提交")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "失败文件已重新提交".to_owned(),
        })
    }

    /// 删除任务。
    pub async fn delete(&self, task_id: i64, force: bool) -> Result<(), AppError> {
        let task = self.require_task(task_id).await?;
        if !force
            && !matches!(
                task.status,
                TASK_STATUS_STOPPED
                    | TASK_STATUS_SUCCESS
                    | TASK_STATUS_PARTIAL_FAILED
                    | TASK_STATUS_FAILED
                    | TASK_STATUS_CANCELED
            )
        {
            return Err(AppError::new(ErrorCode::RustupSyncTaskNotDeletable));
        }
        let job_id = task.job_id;
        let txn = self.db.begin().await.map_err(map_db_error)?;
        rustup_sync_task_file::Entity::delete_many()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .exec(&txn)
            .await
            .map_err(map_db_error)?;
        rustup_sync_task_proxy::Entity::delete_many()
            .filter(rustup_sync_task_proxy::Column::TaskId.eq(task_id))
            .exec(&txn)
            .await
            .map_err(map_db_error)?;
        rustup_sync_task::Entity::delete_many()
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .exec(&txn)
            .await
            .map_err(map_db_error)?;
        if let Some(job_id) = job_id {
            rsp_infra::entity::job::Entity::delete_many()
                .filter(rsp_infra::entity::job::Column::Id.eq(job_id))
                .exec(&txn)
                .await
                .map_err(map_db_error)?;
        }
        txn.commit().await.map_err(map_db_error)?;
        Ok(())
    }

    async fn require_task(&self, task_id: i64) -> Result<rustup_sync_task::Model, AppError> {
        rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::RustupSyncTaskNotFound))
    }

    async fn insert_task(
        &self,
        model: rustup_sync_task::ActiveModel,
        proxies: Vec<ProxySnapshot>,
    ) -> Result<i64, AppError> {
        let txn = self.db.begin().await.map_err(map_db_error)?;
        let task = model.insert(&txn).await.map_err(map_db_error)?;
        let created_at = Utc::now().fixed_offset();
        for proxy in proxies {
            let row = rustup_sync_task_proxy::ActiveModel {
                task_id: Set(task.id),
                proxy_repository_id: Set(proxy.proxy_repository_id),
                proxy_code: Set(proxy.proxy_code),
                priority: Set(proxy.priority),
                rustup_dist_url: Set(proxy.rustup_dist_url),
                connect_timeout_ms: Set(proxy.connect_timeout_ms),
                read_timeout_ms: Set(proxy.read_timeout_ms),
                response_timeout_ms: Set(proxy.response_timeout_ms),
                download_idle_timeout_ms: Set(proxy.download_idle_timeout_ms),
                download_total_timeout_ms: Set(proxy.download_total_timeout_ms),
                retry_count: Set(proxy.retry_count),
                retry_backoff_ms: Set(proxy.retry_backoff_ms),
                max_redirects: Set(proxy.max_redirects),
                max_concurrent_downloads: Set(proxy.max_concurrent_downloads),
                http_proxy_url: Set(proxy.http_proxy_url),
                tls_verify: Set(proxy.tls_verify),
                user_agent: Set(proxy.user_agent),
                created_at: Set(created_at),
                ..Default::default()
            };
            row.insert(&txn).await.map_err(map_db_error)?;
        }
        txn.commit().await.map_err(map_db_error)?;
        Ok(task.id)
    }

    async fn resolve_proxy_snapshots(
        &self,
        mode: i32,
        proxy_repository_ids: &[i64],
    ) -> Result<Vec<ProxySnapshot>, AppError> {
        if mode == PROXY_SELECTION_INCLUDE {
            let mut ids: Vec<i64> = Vec::new();
            for id in proxy_repository_ids {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            if ids.is_empty() {
                return Err(AppError::new(ErrorCode::RustupSyncProxyRequired));
            }
            let mut snapshots = Vec::new();
            let mut priority = INCLUDE_PRIORITY_START;
            for id in ids {
                let repository = rsp_infra::entity::proxy_repository::Entity::find_by_id(id)
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)?;
                let Some(repository) = repository else {
                    return Err(AppError::with_message(
                        ErrorCode::RustupSyncProxyInvalid,
                        "选择的 rustup 代理不存在或未启用",
                    ));
                };
                if !repository.enabled {
                    return Err(AppError::with_message(
                        ErrorCode::RustupSyncProxyInvalid,
                        "选择的 rustup 代理不存在或未启用",
                    ));
                }
                if repository.protocol_type != ProxyProtocolType::Rustup.code() {
                    return Err(AppError::with_message(
                        ErrorCode::RustupSyncProxyInvalid,
                        "选择的代理不是可用 rustup dist 代理",
                    ));
                }
                let Some(root) = repository
                    .rustup_dist_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    return Err(AppError::with_message(
                        ErrorCode::RustupSyncProxyInvalid,
                        "选择的代理不是可用 rustup dist 代理",
                    ));
                };
                snapshots.push(ProxySnapshot {
                    proxy_repository_id: Some(repository.id),
                    proxy_code: Some(repository.code.clone()),
                    priority,
                    rustup_dist_url: root.to_owned(),
                    connect_timeout_ms: repository.connect_timeout_ms,
                    read_timeout_ms: repository.read_timeout_ms,
                    response_timeout_ms: repository.response_timeout_ms,
                    download_idle_timeout_ms: repository.download_idle_timeout_ms,
                    download_total_timeout_ms: repository.download_total_timeout_ms,
                    retry_count: repository.retry_count,
                    retry_backoff_ms: repository.retry_backoff_ms,
                    max_redirects: repository.max_redirects,
                    max_concurrent_downloads: repository.max_concurrent_downloads,
                    http_proxy_url: repository.http_proxy_url.clone(),
                    tls_verify: repository.tls_verify,
                    user_agent: repository.user_agent.clone(),
                });
                priority += INCLUDE_PRIORITY_STEP;
            }
            return Ok(snapshots);
        }
        let service = ProxyService::new(self.db.clone(), self.config.clone())?;
        let endpoints = service
            .effective_endpoints(
                DEFAULT_RUSTUP_REPOSITORY_CODE,
                ProxyEndpointKind::RustupDist,
            )
            .await?;
        let snapshots: Vec<ProxySnapshot> = endpoints
            .iter()
            .filter_map(ProxySnapshot::from_endpoint)
            .collect();
        if snapshots.is_empty() {
            return Err(AppError::new(ErrorCode::RustupSyncProxyMissing));
        }
        Ok(snapshots)
    }

    async fn task_proxies(
        &self,
        task_id: i64,
    ) -> Result<Vec<rustup_sync_task_proxy::Model>, AppError> {
        rustup_sync_task_proxy::Entity::find()
            .filter(rustup_sync_task_proxy::Column::TaskId.eq(task_id))
            .order_by_asc(rustup_sync_task_proxy::Column::Priority)
            .order_by_asc(rustup_sync_task_proxy::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)
    }

    async fn task_proxy_ids(&self, task_id: i64) -> Result<Vec<i64>, AppError> {
        let rows = self.task_proxies(task_id).await?;
        let mut ids = Vec::new();
        for row in rows {
            if let Some(id) = row.proxy_repository_id
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    async fn file_page(
        &self,
        task_id: i64,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskFileView>, AppError> {
        let page = normalize_page(page.unwrap_or(1));
        let size = normalize_size(size.unwrap_or(TASK_DEFAULT_PAGE_SIZE));
        let mut query = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id));
        if let Some(status) = status {
            query = query.filter(rustup_sync_task_file::Column::Status.eq(status));
        }
        let paginator = query
            .order_by_asc(rustup_sync_task_file::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items = rows
            .iter()
            .map(RustupSyncTaskFileView::from_model)
            .collect();
        Ok(PageResult::new(items, page, size, total))
    }

    async fn task_file_counters(&self, task_id: i64) -> Result<FileCounters, AppError> {
        let rows = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut counters = FileCounters::default();
        for row in &rows {
            counters.total += 1;
            counters.total_bytes += row.expected_size_bytes;
            counters.downloaded_bytes += row.downloaded_bytes;
            match row.status {
                FILE_STATUS_PENDING => counters.pending += 1,
                FILE_STATUS_QUEUED => counters.queued += 1,
                FILE_STATUS_RUNNING => counters.running += 1,
                FILE_STATUS_PAUSED => counters.paused += 1,
                FILE_STATUS_DOWNLOADED => counters.downloaded += 1,
                FILE_STATUS_FAILED => counters.failed += 1,
                FILE_STATUS_SKIPPED => counters.skipped += 1,
                _ => {}
            }
        }
        Ok(counters)
    }

    async fn mark_pending_files_paused(
        &self,
        task_id: i64,
        run_token: Option<&str>,
    ) -> Result<(), AppError> {
        let mut update = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PAUSED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_QUEUED]),
            );
        update = match run_token {
            Some(token) => update.filter(rustup_sync_task_file::Column::RunToken.eq(token)),
            None => update.filter(rustup_sync_task_file::Column::RunToken.is_null()),
        };
        update.exec(&self.db).await.map_err(map_db_error)?;
        Ok(())
    }

    async fn reset_active_files(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PENDING),
            )
            .col_expr(
                rustup_sync_task_file::Column::RunToken,
                Expr::value(Some(run_token.to_owned())),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::Status.is_in([
                FILE_STATUS_PENDING,
                FILE_STATUS_QUEUED,
                FILE_STATUS_RUNNING,
                FILE_STATUS_PAUSED,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn reset_failed_files(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PENDING),
            )
            .col_expr(
                rustup_sync_task_file::Column::RunToken,
                Expr::value(Some(run_token.to_owned())),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(None::<String>),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_FAILED))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn try_claim_pending_task(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_METADATA),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_PENDING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    async fn mark_running_phase(
        &self,
        task_id: i64,
        phase: i32,
        run_token: &str,
    ) -> Result<(), AppError> {
        rustup_sync_task::Entity::update_many()
            .col_expr(rustup_sync_task::Column::Phase, Expr::value(phase))
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn finish_task(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_SUCCESS),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_COMPLETED),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.eq(TASK_STATUS_RUNNING))
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 1 {
            self.sync_job(task_id, Some("任务已完成")).await?;
        }
        Ok(())
    }

    async fn fail_task(
        &self,
        task_id: i64,
        message: &str,
        run_token: &str,
    ) -> Result<(), AppError> {
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_FAILED),
            )
            .col_expr(
                rustup_sync_task::Column::Phase,
                Expr::value(TASK_PHASE_COMPLETED),
            )
            .col_expr(
                rustup_sync_task::Column::ErrorMessage,
                Expr::value(Some(truncate(message, ERROR_MESSAGE_MAX_LEN))),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(
                rustup_sync_task::Column::Status.is_in([TASK_STATUS_PENDING, TASK_STATUS_RUNNING]),
            )
            .filter(rustup_sync_task::Column::PauseRequested.eq(false))
            .filter(rustup_sync_task::Column::StopRequested.eq(false))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 1 {
            self.mark_pending_files_paused(task_id, Some(run_token))
                .await?;
            self.sync_job(task_id, Some(message)).await?;
        }
        Ok(())
    }

    async fn mark_stopped_or_paused(
        &self,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        let target = if task.status == TASK_STATUS_CANCELING {
            TASK_STATUS_CANCELED
        } else if task.stop_requested {
            TASK_STATUS_STOPPED
        } else {
            TASK_STATUS_PAUSED
        };
        let mut update = rustup_sync_task::Entity::update_many()
            .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task.id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
                TASK_STATUS_CANCELING,
            ]));
        update = if task.stop_requested {
            update
                .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
                .filter(rustup_sync_task::Column::StopRequested.eq(true))
        } else {
            update
                .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(true))
                .filter(rustup_sync_task::Column::PauseRequested.eq(true))
        };
        update.exec(&self.db).await.map_err(map_db_error)?;
        self.refresh_task_counters(task.id).await?;
        Ok(())
    }

    async fn pause_queued_file(&self, file_task_id: i64, run_token: &str) -> Result<(), AppError> {
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_PAUSED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_QUEUED))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn sync_job(&self, task_id: i64, message: Option<&str>) -> Result<(), AppError> {
        let task = match rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(task) => task,
            None => return Ok(()),
        };
        let Some(job_id) = task.job_id else {
            return Ok(());
        };
        let job = match rsp_infra::entity::job::Entity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(job) => job,
            None => return Ok(()),
        };
        if job.job_type != JobType::RustupSync.code() {
            return Ok(());
        }
        let counters = self.task_file_counters(task_id).await?;
        let result_json = serde_json::json!({
            "rustupSyncTaskId": task.id,
            "snapshotId": task.snapshot_id.map(|id| id.to_string()).unwrap_or_default(),
            "message": message.unwrap_or_default(),
        });
        self.lifecycle()
            .apply_snapshot(
                job_id,
                JobType::RustupSync,
                to_job_status(task.status),
                progress_percent(&task, &counters),
                Some(&result_json.to_string()),
                task.error_message
                    .as_deref()
                    .filter(|text| !text.is_empty()),
            )
            .await
    }

    async fn refresh_task_counters(&self, task_id: i64) -> Result<(), AppError> {
        let counters = self.task_file_counters(task_id).await?;
        let task = match rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        {
            Some(task) => task,
            None => return Ok(()),
        };
        rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::TotalFiles,
                Expr::value(counters.total),
            )
            .col_expr(
                rustup_sync_task::Column::FinishedFiles,
                Expr::value(counters.downloaded + counters.skipped),
            )
            .col_expr(
                rustup_sync_task::Column::FailedFiles,
                Expr::value(counters.failed),
            )
            .col_expr(
                rustup_sync_task::Column::SkippedFiles,
                Expr::value(counters.skipped),
            )
            .col_expr(
                rustup_sync_task::Column::TotalBytes,
                Expr::value(counters.total_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::DownloadedBytes,
                Expr::value(counters.downloaded_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        self.advance_terminal_status(&task, &counters).await?;
        if let Some(snapshot_id) = task.snapshot_id {
            let _ = self.registry().refresh_snapshot_counters(snapshot_id).await;
        }
        self.sync_job(task_id, None).await
    }

    async fn advance_terminal_status(
        &self,
        task: &rustup_sync_task::Model,
        counters: &FileCounters,
    ) -> Result<(), AppError> {
        if !is_mutable_status(task.status) {
            return Ok(());
        }
        let running = counters.queued + counters.running;
        let now = Utc::now().fixed_offset();
        if task.stop_requested && running == 0 {
            let target = if task.status == TASK_STATUS_CANCELING {
                TASK_STATUS_CANCELED
            } else {
                TASK_STATUS_STOPPED
            };
            rustup_sync_task::Entity::update_many()
                .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
                .col_expr(
                    rustup_sync_task::Column::Phase,
                    Expr::value(TASK_PHASE_COMPLETED),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(rustup_sync_task::Column::StopRequested.eq(true))
                .filter(rustup_sync_task::Column::Status.is_in([
                    TASK_STATUS_RUNNING,
                    TASK_STATUS_STOPPING,
                    TASK_STATUS_PAUSED,
                    TASK_STATUS_CANCELING,
                ]))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(());
        }
        if task.pause_requested && running == 0 {
            rustup_sync_task::Entity::update_many()
                .col_expr(
                    rustup_sync_task::Column::Status,
                    Expr::value(TASK_STATUS_PAUSED),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(rustup_sync_task::Column::PauseRequested.eq(true))
                .filter(rustup_sync_task::Column::Status.is_in([
                    TASK_STATUS_RUNNING,
                    TASK_STATUS_STOPPING,
                    TASK_STATUS_PAUSED,
                    TASK_STATUS_CANCELING,
                ]))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(());
        }
        if counters.total > 0
            && counters.downloaded + counters.skipped + counters.failed == counters.total
        {
            let (target, error) = if counters.failed == 0 {
                (TASK_STATUS_SUCCESS, None)
            } else {
                (
                    TASK_STATUS_PARTIAL_FAILED,
                    Some("存在下载失败文件，请查看文件任务明细"),
                )
            };
            rustup_sync_task::Entity::update_many()
                .col_expr(rustup_sync_task::Column::Status, Expr::value(target))
                .col_expr(
                    rustup_sync_task::Column::Phase,
                    Expr::value(TASK_PHASE_COMPLETED),
                )
                .col_expr(
                    rustup_sync_task::Column::ErrorMessage,
                    Expr::value(error.map(str::to_owned)),
                )
                .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_sync_task::Column::Id.eq(task.id))
                .filter(rustup_sync_task::Column::PauseRequested.eq(false))
                .filter(rustup_sync_task::Column::StopRequested.eq(false))
                .filter(
                    rustup_sync_task::Column::Status
                        .is_in([TASK_STATUS_PENDING, TASK_STATUS_RUNNING]),
                )
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
        }
        Ok(())
    }

    /// 队列入口：payload 携带 run_token。
    pub async fn run_queued_job(&self, task_id: i64, run_token: String) {
        self.run_task(task_id, run_token).await;
    }

    /// 后台执行同步任务。
    pub async fn run_task(&self, task_id: i64, run_token: String) {
        if run_token.is_empty() {
            return;
        }
        let Some(task) = self.find_task(task_id).await else {
            return;
        };
        if !is_current_run(&task, &run_token) {
            return;
        }
        if task.pause_requested || task.stop_requested {
            let _ = self.mark_stopped_or_paused(&task, &run_token).await;
            return;
        }
        match self.try_claim_pending_task(task_id, &run_token).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(task_id, error = %error, "rustup 同步任务领取失败");
                return;
            }
        }
        if let Err(error) = self.run_task_inner(task_id, &run_token).await {
            if error.code() == ErrorCode::RustupSyncTaskNotFound {
                tracing::info!(task_id, "rustup 同步任务在运行期间被删除，后台任务幂等退出");
                return;
            }
            let message = describe_error(&error);
            let _ = self.fail_task(task_id, &message, &run_token).await;
        }
    }

    async fn run_task_inner(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let task = self.require_task(task_id).await?;
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        self.ensure_metadata(&task, run_token).await?;
        let task = self.require_task(task_id).await?;
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            self.mark_stopped_or_paused(&task, run_token).await?;
            return Ok(());
        }
        if task.sync_mode == SNAPSHOT_MODE_METADATA {
            self.finish_task(task_id, run_token).await?;
            return Ok(());
        }
        self.mark_running_phase(task_id, TASK_PHASE_PLANNING, run_token)
            .await?;
        self.plan_files(task_id, run_token).await?;
        self.mark_running_phase(task_id, TASK_PHASE_DOWNLOADING, run_token)
            .await?;
        self.enqueue_pending_files(task_id, run_token).await?;
        self.refresh_task_counters(task_id).await?;
        Ok(())
    }

    async fn ensure_metadata(
        &self,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        let proxies = self.task_proxies(task.id).await?;
        let endpoints: Vec<EffectiveProxyEndpoint> = proxies
            .iter()
            .map(ProxySnapshot::from_model)
            .map(|snapshot| snapshot.to_endpoint())
            .collect();
        let request = RustupSnapshotSyncRequest {
            version: task.requested_version.clone(),
            mode: Some(SNAPSHOT_MODE_METADATA),
            include_rustup: task.include_rustup,
            host_triples: read_string_list(task.host_triples_json.as_deref())?,
            target_triples: read_string_list(task.target_triples_json.as_deref())?,
            components: read_string_list(task.components_json.as_deref())?,
        };
        let snapshot = self
            .snapshot_sync()
            .sync_snapshot(&request, &endpoints)
            .await?;
        rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::SnapshotId,
                Expr::value(Some(snapshot.id)),
            )
            .col_expr(
                rustup_sync_task::Column::ResolvedVersion,
                Expr::value(Some(snapshot.version.clone())),
            )
            .col_expr(
                rustup_sync_task::Column::TotalFiles,
                Expr::value(snapshot.total_files),
            )
            .col_expr(
                rustup_sync_task::Column::TotalBytes,
                Expr::value(snapshot.total_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task.id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn plan_files(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let txn = self.db.begin().await.map_err(map_db_error)?;
        let task = with_row_lock(
            rustup_sync_task::Entity::find_by_id(task_id),
            self.db.get_database_backend(),
        )
        .one(&txn)
        .await
        .map_err(map_db_error)?;
        let Some(task) = task else {
            txn.commit().await.map_err(map_db_error)?;
            return Err(AppError::new(ErrorCode::RustupSyncTaskNotFound));
        };
        if !is_current_run(&task, run_token)
            || task.status != TASK_STATUS_RUNNING
            || task.pause_requested
            || task.stop_requested
        {
            txn.commit().await.map_err(map_db_error)?;
            return Ok(());
        }
        let Some(snapshot_id) = task.snapshot_id else {
            txn.commit().await.map_err(map_db_error)?;
            return Ok(());
        };
        let hosts = read_string_list(task.host_triples_json.as_deref())?;
        let targets = read_string_list(task.target_triples_json.as_deref())?;
        let components = read_string_list(task.components_json.as_deref())?;
        if task.sync_mode != crate::snapshot_sync::SNAPSHOT_MODE_FULL
            && hosts.is_empty()
            && targets.is_empty()
            && components.is_empty()
        {
            txn.commit().await.map_err(map_db_error)?;
            return Err(AppError::new(ErrorCode::RustupSelectedFilterRequired));
        }
        let files = rustup_package_file::Entity::find()
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
            .filter(rustup_package_file::Column::Available.eq(true))
            .order_by_asc(rustup_package_file::Column::PackageName)
            .order_by_asc(rustup_package_file::Column::FileName)
            .all(&txn)
            .await
            .map_err(map_db_error)?;
        let selected: Vec<&rustup_package_file::Model> = files
            .iter()
            .filter(|file| matches_selection(file, &hosts, &targets, &components, task.sync_mode))
            .collect();
        if selected.is_empty() {
            txn.commit().await.map_err(map_db_error)?;
            return Err(AppError::new(ErrorCode::RustupSyncFilesEmpty));
        }
        let existing: Vec<i64> = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .all(&txn)
            .await
            .map_err(map_db_error)?
            .into_iter()
            .map(|row| row.rustup_package_file_id)
            .collect();
        let now = Utc::now().fixed_offset();
        for file in selected {
            if existing.contains(&file.id) {
                continue;
            }
            let cache_path = dist_cache_path(&dist_request_path(&file.upstream_url));
            let row = rustup_sync_task_file::ActiveModel {
                task_id: Set(task_id),
                snapshot_id: Set(snapshot_id),
                rustup_package_file_id: Set(file.id),
                run_token: Set(Some(run_token.to_owned())),
                status: Set(FILE_STATUS_PENDING),
                upstream_url: Set(file.upstream_url.clone()),
                cache_path: Set(cache_path),
                expected_sha256: Set(normalize_hash(file.sha256.as_deref())),
                expected_size_bytes: Set(file.size_bytes.max(0)),
                downloaded_bytes: Set(0),
                retry_count: Set(0),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            };
            row.insert(&txn).await.map_err(map_db_error)?;
        }
        txn.commit().await.map_err(map_db_error)?;
        self.refresh_task_counters(task_id).await
    }

    async fn enqueue_pending_files(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let files = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_PAUSED]),
            )
            .order_by_asc(rustup_sync_task_file::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if files.is_empty() {
            return Ok(());
        }
        let Some(task) = self.find_task(task_id).await else {
            return Ok(());
        };
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            self.mark_stopped_or_paused(&task, run_token).await?;
            return Ok(());
        }
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_QUEUED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_PAUSED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        for file in files {
            self.spawn_run_file_task(file.id, run_token.to_owned());
        }
        Ok(())
    }

    fn spawn_run_task(&self, task_id: i64, run_token: String) {
        if let Some(queue) = self.queue.as_ref()
            && queue
                .submit(
                    JobTask::new(task_id, JobType::RustupSync)
                        .with_payload(Some(run_token.clone())),
                )
                .is_ok()
        {
            return;
        }
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    service.run_task(task_id, run_token).await;
                });
            }
            Err(_) => {
                tracing::warn!(task_id, "缺少 tokio 运行时，rustup 同步任务未启动");
            }
        }
    }

    fn spawn_run_file_task(&self, file_task_id: i64, run_token: String) {
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    service.run_file_task(file_task_id, run_token).await;
                });
            }
            Err(_) => {
                tracing::warn!(file_task_id, "缺少 tokio 运行时，rustup 文件下载未启动");
            }
        }
    }

    /// 后台执行单个文件下载。
    pub async fn run_file_task(&self, file_task_id: i64, run_token: String) {
        if run_token.is_empty() {
            return;
        }
        let Some(file) = self.find_file_task(file_task_id).await else {
            return;
        };
        if file.status != FILE_STATUS_QUEUED || !is_current_file_run(&file, &run_token) {
            return;
        }
        let Some(task) = self.find_task(file.task_id).await else {
            let _ = rustup_sync_task_file::Entity::delete_many()
                .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
                .exec(&self.db)
                .await;
            return;
        };
        if !is_current_run(&task, &run_token) {
            return;
        }
        if is_terminal_status(task.status) {
            let _ = self.pause_queued_file(file_task_id, &run_token).await;
            return;
        }
        if task.pause_requested || task.stop_requested {
            let _ = self.pause_queued_file(file_task_id, &run_token).await;
            let _ = self.mark_stopped_or_paused(&task, &run_token).await;
            return;
        }
        match self.try_claim_queued_file(file_task_id, &run_token).await {
            Ok(true) => {}
            _ => return,
        }
        let limit = self
            .config
            .rustup_download
            .effective_max_concurrent_downloads();
        let semaphore = download_semaphore(limit);
        let permit = match semaphore.acquire().await {
            Ok(permit) => permit,
            Err(_) => return,
        };
        let outcome = self.execute_file_download(&file, &task, &run_token).await;
        drop(permit);
        if let Err(error) = outcome {
            let message = describe_error(&error);
            let _ = self
                .fail_file(file_task_id, None, &message, &run_token)
                .await;
        }
        // 对应 Java `finally { markTaskCountersDirty(taskId); }`：只登记脏标记，
        // 统计刷新交给 `spawn_rustup_sync_counter_refresh` 周期批处理。
        mark_task_counters_dirty(task.id);
    }

    /// 供周期任务调用的统计刷新入口。
    pub async fn flush_task_counters(&self, task_id: i64) -> Result<(), AppError> {
        self.refresh_task_counters(task_id).await
    }

    async fn execute_file_download(
        &self,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        let cache_relative = PathBuf::from(DIST_CACHE_ROOT).join(&file.cache_path);
        let target = self.storage.resolve(&cache_relative)?;
        if let Some(stored) = local_cached_object(
            &target,
            file.expected_size_bytes,
            file.expected_sha256.as_deref(),
        )
        .await?
        {
            return self
                .mark_file_success(file, task, stored, true, None, run_token)
                .await;
        }
        EnvironmentService::with_database(self.config.clone(), self.db.clone())
            .require_online_rustup_allowed()
            .await?;
        let temp_relative = PathBuf::from(DOWNLOAD_TMP_ROOT)
            .join(task.id.to_string())
            .join(format!("{}.part", file.id));
        let temp_path = self.storage.resolve(&temp_relative)?;
        if let Some(parent) = temp_path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        self.persist_running_file(file.id, &temp_relative, None, None, 0, run_token)
            .await?;
        let proxies = self.task_proxies(task.id).await?;
        if proxies.is_empty() {
            return Err(AppError::new(ErrorCode::RustupSyncProxyMissing));
        }
        let request_path = dist_request_path(&file.upstream_url);
        let mut last_error: Option<AppError> = None;
        let mut retry_count = 0;
        for proxy in &proxies {
            let endpoint = ProxySnapshot::from_model(proxy).to_endpoint();
            let attempts = endpoint.retry_attempts();
            for attempt in 1..=attempts {
                match self
                    .download_via_proxy(&endpoint, &request_path, file, task, &temp_path, run_token)
                    .await
                {
                    Ok(stored) => {
                        let sha = stored.sha256.clone();
                        let stored = self.promote_temp_file(&temp_path, &target, stored).await?;
                        return self
                            .mark_file_success(
                                file,
                                task,
                                stored,
                                false,
                                Some((endpoint.proxy_repository_id, sha)),
                                run_token,
                            )
                            .await;
                    }
                    Err(error) => {
                        let last_proxy_id = endpoint.proxy_repository_id;
                        let message = describe_error(&error);
                        retry_count += 1;
                        self.persist_running_file(
                            file.id,
                            &temp_relative,
                            last_proxy_id,
                            Some(&message),
                            retry_count,
                            run_token,
                        )
                        .await?;
                        last_error = Some(error);
                        if attempt < attempts {
                            sleep_before_retry(&endpoint, attempt, attempts).await;
                        }
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| AppError::new(ErrorCode::RustupSyncDownloadFailed)))
    }

    async fn download_via_proxy(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        request_path: &str,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        temp_path: &Path,
        run_token: &str,
    ) -> Result<StoredObject, AppError> {
        let root = endpoint
            .root()
            .ok_or_else(|| AppError::new(ErrorCode::RustupSyncProxyMissing))?;
        let upstream_path = crate::path::dist_upstream_path(root, request_path);
        let url = build_upstream_uri(root, &upstream_path)?;
        let client = build_client(endpoint)?;
        let existing = tokio::fs::metadata(temp_path)
            .await
            .map(|meta| meta.len())
            .unwrap_or(0);
        let resume = existing > 0 && file.accept_ranges.unwrap_or(false);
        let mut request = client.get(&url);
        if resume {
            request = request.header("Range", format!("bytes={existing}-"));
            if let Some(validator) = file.etag.as_deref().or(file.last_modified.as_deref()) {
                request = request.header("If-Range", validator);
            }
        }
        let response = request.send().await.map_err(|error| {
            AppError::with_message(
                ErrorCode::RustupSyncUpstreamError,
                format!("rustup 上游请求失败: {error}"),
            )
        })?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(AppError::new(ErrorCode::RustupSyncUpstreamNotFound));
        }
        if !status.is_success() {
            return Err(AppError::with_message(
                ErrorCode::RustupSyncUpstreamError,
                format!("rustup 上游返回状态码 {status}"),
            ));
        }
        let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        if partial && !resume {
            return Err(AppError::new(ErrorCode::RustupSyncInvalidContentRange));
        }
        let append = partial && resume;
        self.update_range_metadata(file.id, &response, run_token)
            .await?;
        let mut hasher = Sha256::new();
        let mut written = if append { existing } else { 0 };
        if !append {
            tokio::fs::File::create(temp_path).await.map_err(io_error)?;
        }
        let mut handle = tokio::fs::OpenOptions::new()
            .append(append)
            .write(true)
            .open(temp_path)
            .await
            .map_err(io_error)?;
        let mut stream = response.bytes_stream();
        let mut last_progress_bytes = written;
        let mut last_progress_at = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| {
                AppError::with_message(
                    ErrorCode::RustupSyncUpstreamError,
                    format!("rustup 上游响应读取失败: {error}"),
                )
            })?;
            if !chunk.is_empty() {
                hasher.update(&chunk);
                handle.write_all(&chunk).await.map_err(io_error)?;
                written += chunk.len() as u64;
            }
            if written - last_progress_bytes >= PROGRESS_UPDATE_BYTES
                || last_progress_at.elapsed() >= PROGRESS_UPDATE_INTERVAL
            {
                self.ensure_task_still_running(task.id, run_token).await?;
                self.update_file_downloaded_bytes(file.id, written, run_token)
                    .await?;
                last_progress_bytes = written;
                last_progress_at = std::time::Instant::now();
            }
        }
        handle.flush().await.map_err(io_error)?;
        drop(handle);
        if written != last_progress_bytes {
            self.ensure_task_still_running(task.id, run_token).await?;
            self.update_file_downloaded_bytes(file.id, written, run_token)
                .await?;
        }
        let sha256 = hex::encode(hasher.finalize());
        verify_temp_file(temp_path, file, written, &sha256).await?;
        Ok(StoredObject {
            relative_path: temp_path.to_path_buf(),
            size: written,
            sha256,
        })
    }

    async fn promote_temp_file(
        &self,
        temp_path: &Path,
        target: &Path,
        stored: StoredObject,
    ) -> Result<StoredObject, AppError> {
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        tokio::fs::rename(temp_path, target)
            .await
            .map_err(io_error)?;
        Ok(StoredObject {
            relative_path: target.to_path_buf(),
            size: stored.size,
            sha256: stored.sha256,
        })
    }

    async fn mark_file_success(
        &self,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        stored: StoredObject,
        skipped: bool,
        proxy: Option<(Option<i64>, String)>,
        run_token: &str,
    ) -> Result<(), AppError> {
        let status = if skipped {
            FILE_STATUS_SKIPPED
        } else {
            FILE_STATUS_DOWNLOADED
        };
        let proxy_id = proxy.as_ref().and_then(|(id, _)| *id);
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(rustup_sync_task_file::Column::Status, Expr::value(status))
            .col_expr(
                rustup_sync_task_file::Column::DownloadedBytes,
                Expr::value(stored.size as i64),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastProxyRepositoryId,
                Expr::value(proxy_id),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(None::<String>),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file.id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Ok(());
        }
        let storage_path = storage_relative_path(&stored.relative_path, &self.storage);
        rustup_package_file::Entity::update_many()
            .col_expr(
                rustup_package_file::Column::StoragePath,
                Expr::value(Some(storage_path)),
            )
            .col_expr(
                rustup_package_file::Column::SizeBytes,
                Expr::value(stored.size as i64),
            )
            .col_expr(
                rustup_package_file::Column::Status,
                Expr::value(PACKAGE_FILE_STATUS_DOWNLOADED),
            )
            .col_expr(
                rustup_package_file::Column::ErrorMessage,
                Expr::value(None::<String>),
            )
            .col_expr(
                rustup_package_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_package_file::Column::Id.eq(file.rustup_package_file_id))
            .filter(rustup_package_file::Column::Sha256.is_null())
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        rustup_package_file::Entity::update_many()
            .col_expr(
                rustup_package_file::Column::Sha256,
                Expr::value(Some(stored.sha256.clone())),
            )
            .filter(rustup_package_file::Column::Id.eq(file.rustup_package_file_id))
            .filter(rustup_package_file::Column::Sha256.is_null())
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        let package_file = rustup_package_file::Entity::find_by_id(file.rustup_package_file_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if let (Some(package_file), Some(version)) =
            (package_file, task.resolved_version.as_deref())
        {
            self.registry()
                .register_artifact(
                    ARTIFACT_SOURCE_SYNC,
                    Some(package_file.package_name.as_str()),
                    Some(version),
                    package_file.file_name.as_str(),
                    &stored,
                )
                .await?;
        }
        Ok(())
    }

    async fn fail_file(
        &self,
        file_task_id: i64,
        proxy_repository_id: Option<i64>,
        message: &str,
        run_token: &str,
    ) -> Result<(), AppError> {
        let message = truncate(message, ERROR_MESSAGE_MAX_LEN);
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_FAILED),
            )
            .col_expr(
                rustup_sync_task_file::Column::RetryCount,
                Expr::expr(sea_orm::sea_query::ExprTrait::add(
                    Expr::col(rustup_sync_task_file::Column::RetryCount),
                    1,
                )),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastProxyRepositoryId,
                Expr::value(proxy_repository_id),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(Some(message.clone())),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.is_in([
                FILE_STATUS_PENDING,
                FILE_STATUS_QUEUED,
                FILE_STATUS_RUNNING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Ok(());
        }
        let Some(file) = self.find_file_task(file_task_id).await else {
            return Ok(());
        };
        rustup_package_file::Entity::update_many()
            .col_expr(
                rustup_package_file::Column::Status,
                Expr::value(PACKAGE_FILE_STATUS_FAILED),
            )
            .col_expr(
                rustup_package_file::Column::RetryCount,
                Expr::expr(sea_orm::sea_query::ExprTrait::add(
                    Expr::col(rustup_package_file::Column::RetryCount),
                    1,
                )),
            )
            .col_expr(
                rustup_package_file::Column::ErrorMessage,
                Expr::value(Some(message)),
            )
            .col_expr(
                rustup_package_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_package_file::Column::Id.eq(file.rustup_package_file_id))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    async fn try_claim_queued_file(
        &self,
        file_task_id: i64,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_QUEUED))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    async fn persist_running_file(
        &self,
        file_task_id: i64,
        temp_relative: &Path,
        proxy_repository_id: Option<i64>,
        last_error: Option<&str>,
        retry_count: i32,
        run_token: &str,
    ) -> Result<(), AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::TempPath,
                Expr::value(Some(slash_path(temp_relative))),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastProxyRepositoryId,
                Expr::value(proxy_repository_id),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(last_error.map(str::to_owned)),
            )
            .col_expr(
                rustup_sync_task_file::Column::RetryCount,
                Expr::value(retry_count),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::RustupSyncTaskRunInvalidated));
        }
        Ok(())
    }

    async fn update_range_metadata(
        &self,
        file_task_id: i64,
        response: &reqwest::Response,
        run_token: &str,
    ) -> Result<(), AppError> {
        let headers = response.headers();
        let accept_ranges = headers
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("bytes"));
        let etag = header_text(headers, reqwest::header::ETAG);
        let last_modified = header_text(headers, reqwest::header::LAST_MODIFIED);
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::AcceptRanges,
                Expr::value(Some(accept_ranges)),
            )
            .col_expr(rustup_sync_task_file::Column::Etag, Expr::value(etag))
            .col_expr(
                rustup_sync_task_file::Column::LastModified,
                Expr::value(last_modified),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::RustupSyncTaskRunInvalidated));
        }
        Ok(())
    }

    async fn update_file_downloaded_bytes(
        &self,
        file_task_id: i64,
        downloaded: u64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::DownloadedBytes,
                Expr::value(downloaded as i64),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::RustupSyncTaskRunInvalidated));
        }
        Ok(())
    }

    async fn ensure_task_still_running(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let Some(task) = self.find_task(task_id).await else {
            return Err(AppError::new(ErrorCode::RustupSyncTaskNotFound));
        };
        if !is_current_run(&task, run_token) {
            return Err(AppError::new(ErrorCode::RustupSyncTaskRunInvalidated));
        }
        if task.pause_requested || task.stop_requested {
            return Err(AppError::new(ErrorCode::RustupSyncTaskStopped));
        }
        if is_terminal_status(task.status) {
            return Err(AppError::new(ErrorCode::RustupSyncTaskTerminal));
        }
        Ok(())
    }

    async fn find_task(&self, task_id: i64) -> Option<rustup_sync_task::Model> {
        match rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
        {
            Ok(task) => task,
            Err(error) => {
                tracing::warn!(task_id, error = %error, "读取 rustup 同步任务失败");
                None
            }
        }
    }

    async fn find_file_task(&self, file_task_id: i64) -> Option<rustup_sync_task_file::Model> {
        match rustup_sync_task_file::Entity::find_by_id(file_task_id)
            .one(&self.db)
            .await
        {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(file_task_id, error = %error, "读取 rustup 同步文件任务失败");
                None
            }
        }
    }
}

impl ProxySnapshot {
    fn from_model(model: &rustup_sync_task_proxy::Model) -> Self {
        Self {
            proxy_repository_id: model.proxy_repository_id,
            proxy_code: model.proxy_code.clone(),
            priority: model.priority,
            rustup_dist_url: model.rustup_dist_url.clone(),
            connect_timeout_ms: model.connect_timeout_ms,
            read_timeout_ms: model.read_timeout_ms,
            response_timeout_ms: model.response_timeout_ms,
            download_idle_timeout_ms: model.download_idle_timeout_ms,
            download_total_timeout_ms: model.download_total_timeout_ms,
            retry_count: model.retry_count,
            retry_backoff_ms: model.retry_backoff_ms,
            max_redirects: model.max_redirects,
            max_concurrent_downloads: model.max_concurrent_downloads,
            http_proxy_url: model.http_proxy_url.clone(),
            tls_verify: model.tls_verify,
            user_agent: model.user_agent.clone(),
        }
    }
}

/// 文件状态计数聚合。
#[derive(Debug, Clone, Copy, Default)]
struct FileCounters {
    total: i64,
    pending: i64,
    queued: i64,
    running: i64,
    paused: i64,
    downloaded: i64,
    failed: i64,
    skipped: i64,
    total_bytes: i64,
    downloaded_bytes: i64,
}

impl FileCounters {
    fn to_view(self) -> RustupSyncTaskFileCountsView {
        RustupSyncTaskFileCountsView {
            total: self.total,
            pending: self.pending,
            queued: self.queued,
            running: self.running,
            paused: self.paused,
            downloaded: self.downloaded,
            failed: self.failed,
            skipped: self.skipped,
        }
    }
}

fn resolve_proxy_selection_mode(code: Option<i32>) -> Result<i32, AppError> {
    match code {
        None => Ok(PROXY_SELECTION_AUTO),
        Some(PROXY_SELECTION_AUTO) => Ok(PROXY_SELECTION_AUTO),
        Some(PROXY_SELECTION_INCLUDE) => Ok(PROXY_SELECTION_INCLUDE),
        Some(_) => Err(AppError::new(ErrorCode::RustupProxySelectionModeInvalid)),
    }
}

fn first_present<'a>(left: Option<&'a str>, right: Option<&'a str>) -> Option<&'a str> {
    match left.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => Some(value),
        None => right.map(str::trim).filter(|value| !value.is_empty()),
    }
}

fn normalize_list<'a>(values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        if result.iter().any(|existing| existing == trimmed) {
            continue;
        }
        result.push(trimmed.to_owned());
    }
    result
}

fn read_string_list(raw: Option<&str>) -> Result<Vec<String>, AppError> {
    let Some(raw) = raw.filter(|value| !value.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::RustupSyncJsonInvalid,
            "rustup 同步任务 JSON 解析失败",
        )
        .with_source(error)
    })
}

fn matches_selection(
    file: &rustup_package_file::Model,
    hosts: &[String],
    targets: &[String],
    components: &[String],
    sync_mode: i32,
) -> bool {
    if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
        return true;
    }
    if !component_matches(&file.package_name, components) {
        return false;
    }
    if hosts.is_empty() && targets.is_empty() {
        return true;
    }
    let host_hit = file
        .host_triple
        .as_deref()
        .is_some_and(|value| contains_ignore_case(hosts, value));
    let target_hit = file
        .target_triple
        .as_deref()
        .is_some_and(|value| contains_ignore_case(targets, value));
    host_hit || target_hit
}

fn component_matches(package_name: &str, components: &[String]) -> bool {
    if components.is_empty() {
        return true;
    }
    if contains_ignore_case(components, package_name) {
        return true;
    }
    match package_name.strip_suffix("-preview") {
        Some(base) => contains_ignore_case(components, base),
        None => false,
    }
}

fn contains_ignore_case(values: &[String], candidate: &str) -> bool {
    let candidate = candidate.trim().to_lowercase();
    values
        .iter()
        .any(|value| value.trim().to_lowercase() == candidate)
}

fn is_current_run(task: &rustup_sync_task::Model, run_token: &str) -> bool {
    task.jobrunr_job_id.as_deref() == Some(run_token)
}

fn is_current_file_run(file: &rustup_sync_task_file::Model, run_token: &str) -> bool {
    file.run_token.as_deref() == Some(run_token)
}

fn is_terminal_status(status: i32) -> bool {
    matches!(
        status,
        TASK_STATUS_PAUSED
            | TASK_STATUS_STOPPING
            | TASK_STATUS_STOPPED
            | TASK_STATUS_SUCCESS
            | TASK_STATUS_PARTIAL_FAILED
            | TASK_STATUS_FAILED
            | TASK_STATUS_CANCELED
    )
}

fn is_mutable_status(status: i32) -> bool {
    matches!(
        status,
        TASK_STATUS_PENDING
            | TASK_STATUS_RUNNING
            | TASK_STATUS_PAUSED
            | TASK_STATUS_STOPPING
            | TASK_STATUS_CANCELING
    )
}

fn available_actions(status: i32) -> Vec<i32> {
    match status {
        TASK_STATUS_PENDING | TASK_STATUS_RUNNING => {
            vec![ACTION_PAUSE, ACTION_STOP, ACTION_CANCEL, ACTION_DELETE]
        }
        TASK_STATUS_PAUSED => vec![ACTION_RESUME, ACTION_STOP, ACTION_CANCEL, ACTION_DELETE],
        TASK_STATUS_STOPPING => vec![ACTION_CANCEL, ACTION_DELETE],
        TASK_STATUS_STOPPED => vec![ACTION_RESUME, ACTION_DELETE],
        TASK_STATUS_SUCCESS | TASK_STATUS_CANCELED => vec![ACTION_DELETE],
        TASK_STATUS_PARTIAL_FAILED | TASK_STATUS_FAILED => {
            vec![ACTION_RETRY_FAILED, ACTION_DELETE]
        }
        TASK_STATUS_CANCELING => vec![ACTION_DELETE],
        _ => Vec::new(),
    }
}

fn progress_percent(task: &rustup_sync_task::Model, counters: &FileCounters) -> i32 {
    if task.status == TASK_STATUS_SUCCESS {
        return 100;
    }
    if counters.total <= 0 {
        return if task.phase == TASK_PHASE_METADATA {
            10
        } else {
            0
        };
    }
    let done = counters.downloaded + counters.skipped + counters.failed;
    let percent = (done as f64 * 100.0 / counters.total as f64).round() as i32;
    percent.clamp(0, 99)
}

fn to_job_status(status: i32) -> JobStatus {
    match status {
        TASK_STATUS_SUCCESS => JobStatus::Success,
        TASK_STATUS_FAILED | TASK_STATUS_PARTIAL_FAILED => JobStatus::Failed,
        TASK_STATUS_PENDING => JobStatus::Pending,
        TASK_STATUS_CANCELED => JobStatus::Canceled,
        _ => JobStatus::Running,
    }
}

fn validate_file_status(status: i32) -> Result<(), AppError> {
    match status {
        FILE_STATUS_PENDING
        | FILE_STATUS_QUEUED
        | FILE_STATUS_RUNNING
        | FILE_STATUS_PAUSED
        | FILE_STATUS_DOWNLOADED
        | FILE_STATUS_FAILED
        | FILE_STATUS_SKIPPED => Ok(()),
        _ => Err(AppError::new(ErrorCode::RustupSyncFileStatusInvalid)),
    }
}

fn truncate(message: &str, max_len: usize) -> String {
    if message.chars().count() <= max_len {
        return message.to_owned();
    }
    message.chars().take(max_len).collect()
}

fn describe_error(error: &AppError) -> String {
    let message = error.message();
    if message.is_empty() {
        error.code().as_str().to_owned()
    } else {
        message.to_owned()
    }
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 同步任务数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 进程级脏任务标记：文件任务落定后由周期任务批量刷新统计。
static DIRTY_COUNTER_TASKS: OnceLock<Arc<Mutex<BTreeSet<i64>>>> = OnceLock::new();

/// 脏任务标记的容量上限，超过后不再继续累积。
pub const DIRTY_COUNTER_TASK_LIMIT: usize = 10_000;

fn dirty_counter_tasks() -> &'static Arc<Mutex<BTreeSet<i64>>> {
    DIRTY_COUNTER_TASKS.get_or_init(|| Arc::new(Mutex::new(BTreeSet::new())))
}

/// 标记任务统计待刷新。
///
/// 对应 Java `RustupSyncTaskServiceImpl.markTaskCountersDirty`：单个文件下载结束后
/// 只登记脏标记，由后台周期任务批量刷新，避免每文件一次整表统计。
pub fn mark_task_counters_dirty(task_id: i64) {
    let tasks = dirty_counter_tasks();
    let mut guard = match tasks.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.len() < DIRTY_COUNTER_TASK_LIMIT {
        guard.insert(task_id);
    }
}

/// 取出并清空当前全部脏任务标记。
pub fn take_dirty_task_counters() -> Vec<i64> {
    let tasks = dirty_counter_tasks();
    let mut guard = match tasks.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let ids: Vec<i64> = guard.iter().copied().collect();
    guard.clear();
    ids
}

/// 刷新失败时把任务重新放回脏标记集合，等待下一周期重试。
pub fn requeue_dirty_task_counter(task_id: i64) {
    mark_task_counters_dirty(task_id);
}

/// 当前脏任务标记数量，供测试与诊断使用。
pub fn dirty_task_counter_count() -> usize {
    let tasks = dirty_counter_tasks();
    match tasks.lock() {
        Ok(guard) => guard.len(),
        Err(poisoned) => poisoned.into_inner().len(),
    }
}

fn download_semaphore(limit: usize) -> Arc<tokio::sync::Semaphore> {
    DOWNLOAD_SEMAPHORE
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(limit.max(1))))
        .clone()
}

fn header_text(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn storage_relative_path(absolute: &Path, storage: &LocalStorage) -> String {
    match absolute.strip_prefix(storage.root()) {
        Ok(relative) => slash_path(relative),
        Err(_) => slash_path(absolute),
    }
}

fn build_client(endpoint: &EffectiveProxyEndpoint) -> Result<reqwest::Client, AppError> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(endpoint.connect_timeout() as u64))
        .timeout(Duration::from_millis(endpoint.response_timeout() as u64))
        .redirect(reqwest::redirect::Policy::limited(
            endpoint.max_redirects() as usize
        ))
        .danger_accept_invalid_certs(!endpoint.tls_verify.unwrap_or(true));
    if let Some(agent) = endpoint
        .user_agent
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        builder = builder.user_agent(agent);
    }
    if let Some(proxy) = endpoint
        .http_proxy_url
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        let proxy = reqwest::Proxy::all(proxy).map_err(|error| {
            AppError::with_message(ErrorCode::ProxyHttpUrlInvalid, "HTTP 代理地址不合法")
                .with_source(error)
        })?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("构建 HTTP 客户端失败: {error}"),
        )
        .with_source(error)
    })
}

async fn sleep_before_retry(endpoint: &EffectiveProxyEndpoint, attempt: i32, attempts: i32) {
    if attempt >= attempts {
        return;
    }
    let backoff = endpoint.retry_backoff().max(0) as u64;
    if backoff > 0 {
        tokio::time::sleep(Duration::from_millis(backoff)).await;
    }
}

async fn local_cached_object(
    path: &Path,
    expected_size: i64,
    expected_sha256: Option<&str>,
) -> Result<Option<StoredObject>, AppError> {
    let metadata = match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata,
        Err(_) => return Ok(None),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let size = metadata.len();
    if expected_size > 0 && size != expected_size as u64 {
        return Ok(None);
    }
    let path_buf = path.to_path_buf();
    let sha256 = tokio::task::spawn_blocking(move || crate::digest::sha256_file(&path_buf))
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
    if let Some(expected) = expected_sha256
        && crate::digest::normalize_sha256(Some(expected)) != Some(sha256.clone())
    {
        return Ok(None);
    }
    Ok(Some(StoredObject {
        relative_path: path.to_path_buf(),
        size,
        sha256,
    }))
}

async fn verify_temp_file(
    path: &Path,
    file: &rustup_sync_task_file::Model,
    size: u64,
    sha256: &str,
) -> Result<(), AppError> {
    if file.expected_size_bytes > 0 && size != file.expected_size_bytes as u64 {
        return Err(AppError::new(ErrorCode::RustupSyncFileSizeMismatch));
    }
    if let Some(expected) = file.expected_sha256.as_deref()
        && crate::digest::normalize_sha256(Some(expected)) != Some(sha256.to_owned())
    {
        let _ = tokio::fs::remove_file(path).await;
        return Err(AppError::new(ErrorCode::RustupSyncFileSha256Mismatch));
    }
    Ok(())
}

#[cfg(test)]
mod dirty_counter_tests {
    use super::{
        DIRTY_COUNTER_TASK_LIMIT, dirty_task_counter_count, mark_task_counters_dirty,
        requeue_dirty_task_counter, take_dirty_task_counters,
    };

    /// 进程级集合被多个用例共享，必须串行执行。
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        match TEST_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    #[test]
    fn dirty_marks_are_collected_once_per_task() {
        let _guard = lock();
        take_dirty_task_counters();
        mark_task_counters_dirty(11);
        mark_task_counters_dirty(11);
        mark_task_counters_dirty(7);
        assert_eq!(dirty_task_counter_count(), 2);
        assert_eq!(take_dirty_task_counters(), vec![7, 11]);
        assert_eq!(dirty_task_counter_count(), 0);
    }

    #[test]
    fn failed_refresh_can_requeue_task() {
        let _guard = lock();
        take_dirty_task_counters();
        mark_task_counters_dirty(21);
        assert_eq!(take_dirty_task_counters(), vec![21]);
        requeue_dirty_task_counter(21);
        assert_eq!(take_dirty_task_counters(), vec![21]);
    }

    #[test]
    fn dirty_marks_stop_growing_at_limit() {
        let _guard = lock();
        take_dirty_task_counters();
        for task_id in 1..=(DIRTY_COUNTER_TASK_LIMIT as i64 + 5) {
            mark_task_counters_dirty(task_id);
        }
        assert_eq!(dirty_task_counter_count(), DIRTY_COUNTER_TASK_LIMIT);
        take_dirty_task_counters();
    }
}
