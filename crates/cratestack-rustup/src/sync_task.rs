//! rustup 同步任务：创建、控制、文件规划与下载编排。
//!
//! `RustupSyncTaskLifecycleSupport` 与
//! `RustupSyncFileDownloadExecutor`。所有状态迁移都使用条件更新，避免并发任务互相覆盖。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_config::Config;
use futures_util::StreamExt;
use headers::{ContentRange, HeaderMapExt, Range};
use std::error::Error as StdError;

use cratestack_infra::db::error::is_database_busy;
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::{
    rustup_package_file, rustup_sync_task, rustup_sync_task_file, rustup_sync_task_proxy,
};
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_infra::transaction_write;
use cratestack_platform::environment::EnvironmentService;
use cratestack_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType};
use cratestack_platform::proxy::support::build_upstream_uri;
use cratestack_platform::proxy::{
    EffectiveProxyEndpoint, ProxyEndpointKind, ProxyHealthRegistry, ProxyRuntime, ProxyService,
};
use cratestack_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::digest::normalize_hash;
use crate::path::{DIST_CACHE_ROOT, dist_cache_path, dist_request_path};
use crate::registry::{
    ARTIFACT_SOURCE_SYNC, PACKAGE_FILE_STATUS_DOWNLOADED, PACKAGE_FILE_STATUS_FAILED,
    RustupArtifactRegistryService, slash_path,
};
use crate::snapshot_sync::{
    RustupSnapshotOnlineSyncService, RustupSnapshotSyncRequest, SNAPSHOT_MODE_FULL,
    SNAPSHOT_MODE_METADATA, SNAPSHOT_MODE_SELECTED, resolve_mode,
};
use crate::version::normalize_version;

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
/// 任务阶段：预缓存 rustup update-root。
pub const TASK_PHASE_UPDATE_ROOT: i32 = 6;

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
pub(crate) const DOWNLOAD_TMP_ROOT: &str = "tmp/rustup-download";
/// 进度落库间隔字节数，8 MiB。
const PROGRESS_UPDATE_BYTES: u64 = 8 * 1024 * 1024;
/// 进度落库间隔时间。
const PROGRESS_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
/// 文件行批量插入的分块大小，避免单条 SQL 绑定参数超过数据库上限。
const FILE_INSERT_CHUNK: usize = 500;

/// 续传前重算前缀摘要时的读取缓冲，1 MiB 与 `cratestack-infra` 的摘要实现保持一致。
const PREFIX_HASH_BUFFER_SIZE: usize = 1024 * 1024;

/// 进程内按并发上限缓存的下载信号量。
///
/// 以配置值为键缓存多实例：同一上限的任务共享同一个信号量，配置值变化后新上限
/// 立即对新任务生效，正在进行的旧任务继续持有旧信号量直至释放。
///
/// 默认随 [`RustupSyncTaskService`] 私有；应用通过 `with_download_limiter` 注入共享实例，
/// 让所有任务与队列处理器遵守同一进程级并发上限。
#[derive(Debug, Default)]
pub struct RustupDownloadLimiter {
    semaphores: Mutex<HashMap<usize, Arc<tokio::sync::Semaphore>>>,
}

impl RustupDownloadLimiter {
    /// 取得当前配置并发上限对应的信号量，零值按 1 处理。
    pub fn semaphore(&self, limit: usize) -> Arc<tokio::sync::Semaphore> {
        let limit = limit.max(1);
        let mut semaphores = self
            .semaphores
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        semaphores
            .entry(limit)
            .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(limit)))
            .clone()
    }
}

/// 创建 rustup 同步任务请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

/// 按快照补齐缺失缓存请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct PullRustupSnapshotMissingRequest {
    /// 指定要补齐的快照包文件 ID；为空时按当前快照范围筛选。
    #[serde(default)]
    pub file_ids: Vec<i64>,
    /// 包名过滤。
    pub package_name: Option<String>,
    /// 组件分类过滤。
    pub component_kind: Option<String>,
    /// host triple 过滤。
    pub host_triple: Option<String>,
    /// target triple 过滤。
    pub target_triple: Option<String>,
    /// 代理选择模式 code。
    pub proxy_selection_mode: Option<i32>,
    /// 指定代理仓库 ID。
    #[serde(default)]
    pub proxy_repository_ids: Vec<i64>,
    /// 是否同步 rustup update-root 资源。
    pub include_rustup: Option<bool>,
}

/// 服务端拉取缓存到服务端缓存的请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct PullRustupCacheRequest {
    /// 快照 ID。
    pub snapshot_id: i64,
    /// 指定要补齐的快照包文件 ID；为空时按快照当前范围筛选。
    #[serde(default)]
    pub file_ids: Vec<i64>,
    /// 包名过滤。
    pub package_name: Option<String>,
    /// 组件分类过滤。
    pub component_kind: Option<String>,
    /// host triple 过滤。
    pub host_triple: Option<String>,
    /// target triple 过滤。
    pub target_triple: Option<String>,
    /// 代理选择模式 code。
    pub proxy_selection_mode: Option<i32>,
    /// 指定代理仓库 ID。
    #[serde(default)]
    pub proxy_repository_ids: Vec<i64>,
    /// 是否同步 rustup update-root 资源。
    pub include_rustup: Option<bool>,
}

impl PullRustupCacheRequest {
    /// 转为补齐缓存请求。
    pub fn into_missing_request(self) -> PullRustupSnapshotMissingRequest {
        PullRustupSnapshotMissingRequest {
            file_ids: self.file_ids,
            package_name: self.package_name,
            component_kind: self.component_kind,
            host_triple: self.host_triple,
            target_triple: self.target_triple,
            proxy_selection_mode: self.proxy_selection_mode,
            proxy_repository_ids: self.proxy_repository_ids,
            include_rustup: self.include_rustup,
        }
    }
}

/// 补拉预检中的新增文件摘要。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotSupplementFileView {
    /// 快照包文件 ID。
    pub id: i64,
    /// package 名称。
    pub package_name: String,
    /// 组件分类。
    pub component_kind: String,
    /// host triple。
    pub host_triple: Option<String>,
    /// target triple。
    pub target_triple: Option<String>,
    /// 文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 当前缓存状态 code：1 已缓存校验通过、2 缺失、3 大小不一致、4 下载失败。
    pub cache_state: i32,
}

/// 快照补拉预检结果。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotSupplementPreviewView {
    /// 合并后的同步模式 code。
    pub merged_mode: i32,
    /// 合并后的 host triple 列表。
    pub merged_hosts: Vec<String>,
    /// 合并后的 target triple 列表。
    pub merged_targets: Vec<String>,
    /// 合并后的组件列表。
    pub merged_components: Vec<String>,
    /// 合并后是否包含 rustup 发行文件。
    pub include_rustup: bool,
    /// 当前已选文件数。
    pub existing_file_count: i64,
    /// 新增文件数。
    pub new_file_count: i64,
    /// 目标范围内已缓存文件数。
    pub already_cached_count: i64,
    /// 已缓存且无需再次下载的已存在文件数。
    pub skipped_count: i64,
    /// 预计需要下载的字节数。
    pub estimated_download_bytes: i64,
    /// 新增文件摘要（最多 200 条）。
    pub new_files: Vec<RustupSnapshotSupplementFileView>,
    /// 预检提示。
    pub warnings: Vec<String>,
}

/// 同步任务视图。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    /// 当前可用动作 code 列表。
    pub available_actions: Vec<i32>,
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
            available_actions: available_actions(model.status, model.failed_files),
            created_at: model.created_at,
            updated_at: model.updated_at,
        }
    }
}

/// 同步任务文件视图。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    ///
    /// 内联展开：`PageResult<T>` 是泛型外壳，不内联会生成带类型参数的组件名
    /// （`PageResult_RustupSyncTaskFileView`），与其余分页响应的结构不一致。
    #[cfg_attr(feature = "openapi", schema(inline))]
    pub files: PageResult<RustupSyncTaskFileView>,
    /// 进度百分比。
    pub progress_percent: i32,
    /// 服务端时间。
    pub server_time: DateTime<FixedOffset>,
}

/// 同步任务控制结果。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSyncTaskControlView {
    /// 任务视图。
    pub task: RustupSyncTaskView,
    /// 操作提示。
    pub message: String,
}

/// 代理快照行。
#[derive(Debug, Clone)]
pub(crate) struct ProxySnapshot {
    pub(crate) proxy_repository_id: Option<i64>,
    pub(crate) proxy_code: Option<String>,
    pub(crate) priority: i32,
    pub(crate) rustup_dist_url: String,
    pub(crate) connect_timeout_ms: Option<i32>,
    pub(crate) read_timeout_ms: Option<i32>,
    pub(crate) response_timeout_ms: Option<i32>,
    pub(crate) download_idle_timeout_ms: Option<i32>,
    pub(crate) download_total_timeout_ms: Option<i32>,
    pub(crate) retry_count: Option<i32>,
    pub(crate) retry_backoff_ms: Option<i32>,
    pub(crate) max_redirects: Option<i32>,
    pub(crate) max_concurrent_downloads: Option<i32>,
    pub(crate) http_proxy_url: Option<String>,
    pub(crate) tls_verify: Option<bool>,
    pub(crate) user_agent: Option<String>,
}

impl ProxySnapshot {
    pub(crate) fn from_endpoint(endpoint: &EffectiveProxyEndpoint) -> Option<Self> {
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

    pub(crate) fn to_endpoint(&self) -> EffectiveProxyEndpoint {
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
    dirty: Arc<DirtyCounterTasks>,
    health: Arc<ProxyHealthRegistry>,
    version_platforms_cache: Arc<crate::version_platforms::RustupVersionPlatformsCache>,
    runtime: Arc<ProxyRuntime>,
    download_limiter: Arc<RustupDownloadLimiter>,
}

impl RustupSyncTaskService {
    /// 构造服务。
    ///
    /// 脏标记集合默认随服务私有；需要与后台刷新循环共享同一集合时调用
    /// [`RustupSyncTaskService::with_dirty_tasks`] 注入。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        let runtime = ProxyRuntime::from_config(&config);
        Self {
            db,
            config,
            storage,
            queue: None,
            dirty: Arc::new(DirtyCounterTasks::new()),
            health,
            version_platforms_cache: Arc::new(
                crate::version_platforms::RustupVersionPlatformsCache::new(),
            ),
            runtime,
            download_limiter: Arc::new(RustupDownloadLimiter::default()),
        }
    }

    /// 注入共享的下载并发信号量集合。
    pub fn with_download_limiter(mut self, limiter: Arc<RustupDownloadLimiter>) -> Self {
        self.download_limiter = limiter;
        self
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 注入共享的代理运行期状态。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.runtime = runtime;
        self
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 注入脏标记集合，使其与后台统计刷新循环共享同一实例。
    pub fn with_dirty_tasks(mut self, dirty: Arc<DirtyCounterTasks>) -> Self {
        self.dirty = dirty;
        self
    }

    /// 注入共享的版本平台目录缓存。
    pub fn with_version_platforms_cache(
        mut self,
        cache: Arc<crate::version_platforms::RustupVersionPlatformsCache>,
    ) -> Self {
        self.version_platforms_cache = cache;
        self
    }

    /// 当前服务使用的脏标记集合。
    pub fn dirty_tasks(&self) -> &Arc<DirtyCounterTasks> {
        &self.dirty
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
        .with_health(Arc::clone(&self.health))
        .with_runtime(Arc::clone(&self.runtime))
    }

    /// 版本平台目录服务，复用本服务的数据库、配置、存储、健康与 manifest 缓存。
    pub(crate) fn version_platforms(
        &self,
    ) -> crate::version_platforms::RustupVersionPlatformsService {
        crate::version_platforms::RustupVersionPlatformsService::new(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
        )
        .with_health(Arc::clone(&self.health))
        .with_cache(Arc::clone(&self.version_platforms_cache))
        .with_runtime(Arc::clone(&self.runtime))
    }
}

mod control;
mod download;
mod interrupt;
mod query;
mod runner;

impl RustupSyncTaskService {
    pub(super) async fn find_task(&self, task_id: i64) -> Option<rustup_sync_task::Model> {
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

    /// 读取任务并把数据库繁忙等错误向上抛出，用于不能把「读失败」误判为「不存在」的路径。
    pub(super) async fn load_task(
        &self,
        task_id: i64,
    ) -> Result<Option<rustup_sync_task::Model>, AppError> {
        retry_database_busy(|| async {
            rustup_sync_task::Entity::find_by_id(task_id)
                .one(&self.db)
                .await
                .map_err(map_db_error)
        })
        .await
    }

    /// 带有限次繁忙重试的任务读取。
    pub(super) async fn load_task_limited(
        &self,
        task_id: i64,
        max_retries: u32,
    ) -> Result<Option<rustup_sync_task::Model>, AppError> {
        retry_database_busy_limited(
            || async {
                rustup_sync_task::Entity::find_by_id(task_id)
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)
            },
            max_retries,
        )
        .await
    }

    /// 读取文件任务并把数据库繁忙等错误向上抛出。
    pub(super) async fn load_file_task(
        &self,
        file_task_id: i64,
    ) -> Result<Option<rustup_sync_task_file::Model>, AppError> {
        retry_database_busy(|| async {
            rustup_sync_task_file::Entity::find_by_id(file_task_id)
                .one(&self.db)
                .await
                .map_err(map_db_error)
        })
        .await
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

pub(crate) fn resolve_proxy_selection_mode(code: Option<i32>) -> Result<i32, AppError> {
    match code {
        None => Ok(PROXY_SELECTION_AUTO),
        Some(PROXY_SELECTION_AUTO) => Ok(PROXY_SELECTION_AUTO),
        Some(PROXY_SELECTION_INCLUDE) => Ok(PROXY_SELECTION_INCLUDE),
        Some(_) => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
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
            ErrorCode::CargoExportJsonInvalid,
            "rustup 同步任务 JSON 解析失败",
        )
        .with_source(error)
    })
}

fn is_current_run(task: &rustup_sync_task::Model, run_token: &str) -> bool {
    task.jobrunr_job_id.as_deref() == Some(run_token)
}

fn is_current_file_run(file: &rustup_sync_task_file::Model, run_token: &str) -> bool {
    file.run_token.as_deref() == Some(run_token)
}

/// 数据库繁忙重试的默认次数与退避上限。
///
/// SQLite 只有一个写者；提升 channel 等写事务可能持续数秒。同步任务里的关键写入
/// （失败态、完成态、断点元数据）不能因为一次 busy 就永久失败或留下孤儿 RUNNING。
const DB_BUSY_RETRY_LIMIT: u32 = 60;
const DB_BUSY_RETRY_BASE_DELAY_MS: u64 = 200;
const DB_BUSY_RETRY_MAX_DELAY_MS: u64 = 2_000;

/// 判断 AppError 的错误链里是否包含数据库繁忙（SQLITE_BUSY/LOCKED 或 PG 55P03）。
pub(super) fn is_database_busy_error(error: &AppError) -> bool {
    fn walk(source: &(dyn std::error::Error + 'static)) -> bool {
        if let Some(database) = source.downcast_ref::<sea_orm::DbErr>() {
            return is_database_busy(database);
        }
        source.source().is_some_and(walk)
    }
    StdError::source(error).is_some_and(walk)
}

/// 在遇到数据库繁忙错误时按退避重试，其它错误立即返回。
pub(super) async fn retry_database_busy<T, F, Fut>(operation: F) -> Result<T, AppError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, AppError>>,
{
    retry_database_busy_limited(operation, DB_BUSY_RETRY_LIMIT).await
}

/// 带最大重试次数的繁忙重试实现。
pub(super) async fn retry_database_busy_limited<T, F, Fut>(
    mut operation: F,
    max_retries: u32,
) -> Result<T, AppError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, AppError>>,
{
    let mut retry = 0;
    loop {
        match operation().await {
            Ok(value) => return Ok(value),
            Err(error) if is_database_busy_error(&error) && retry < max_retries => {
                retry += 1;
                let multiplier = 1u64 << retry.min(4);
                let delay_ms = DB_BUSY_RETRY_BASE_DELAY_MS
                    .saturating_mul(multiplier)
                    .min(DB_BUSY_RETRY_MAX_DELAY_MS);
                tracing::warn!(
                    attempt = retry,
                    delay_ms,
                    error = %error,
                    "rustup 同步任务数据库繁忙，延迟后重试"
                );
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            Err(error) => return Err(error),
        }
    }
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

fn available_actions(status: i32, failed_files: i64) -> Vec<i32> {
    match status {
        TASK_STATUS_PENDING | TASK_STATUS_RUNNING => {
            let mut actions = vec![ACTION_PAUSE, ACTION_STOP, ACTION_CANCEL, ACTION_DELETE];
            if failed_files > 0 {
                actions.push(ACTION_RETRY_FAILED);
            }
            actions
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
    progress_percent_for(task.status, task.phase, counters)
}

fn progress_percent_for(status: i32, phase: i32, counters: &FileCounters) -> i32 {
    if status == TASK_STATUS_SUCCESS {
        return 100;
    }
    if counters.total <= 0 && counters.total_bytes <= 0 {
        return if phase == TASK_PHASE_METADATA { 10 } else { 0 };
    }
    let percent = if counters.total_bytes > 0 {
        let total = i128::from(counters.total_bytes.max(1));
        let done = i128::from(counters.downloaded_bytes.max(0));
        done.saturating_mul(100) / total
    } else if counters.total > 0 {
        // 字节未知时回退文件口径；失败文件不计入完成，避免把失败伪装成进度。
        let total = i128::from(counters.total.max(1));
        let done = i128::from(
            counters
                .downloaded
                .max(0)
                .saturating_add(counters.skipped.max(0)),
        );
        done.saturating_mul(100) / total
    } else {
        0
    };
    i32::try_from(percent).unwrap_or(99).clamp(0, 99)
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
        _ => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
    }
}

fn truncate(message: &str, max_len: usize) -> String {
    if message.chars().count() <= max_len {
        return message.to_owned();
    }
    message.chars().take(max_len).collect()
}

/// 把错误压成一行可落库的说明。
///
/// 文件任务行没有 requestId 可追溯，所以稳定错误码必须写进文本，
/// 否则前端只看到一句中文，排查时无法区分是校验失败还是上游异常。
pub(crate) fn describe_error(error: &AppError) -> String {
    let code = error.code().as_code();
    let message = error.message().trim();
    if message.is_empty() {
        code.to_string()
    } else {
        format!("{code}: {message}")
    }
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 同步任务数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

/// 脏任务标记的容量上限，超过后不再继续累积。
pub const DIRTY_COUNTER_TASK_LIMIT: usize = 10_000;

/// 单个应用实例的脏任务标记集合。
///
/// `RustupSyncTaskServiceImpl.markTaskCountersDirty`：单个文件下载结束后
/// 只登记脏标记，由后台周期任务批量刷新，避免每文件一次整表统计。
///
/// 集合按应用实例隔离（由 `AppState` 持有并注入 `RustupSyncTaskService`），
/// 而不是进程级全局变量：同一进程连接不同数据库时，任务 ID 在不同库中会重复，
/// 进程级集合会让一个实例的刷新循环取走另一个实例的标记，被取走标记的任务统计
/// 将永久停留在 RUNNING。
#[derive(Debug, Default)]
pub struct DirtyCounterTasks {
    tasks: Mutex<BTreeSet<i64>>,
}

impl DirtyCounterTasks {
    /// 构造空的脏标记集合。
    pub fn new() -> Self {
        Self::default()
    }

    /// 标记任务统计待刷新；集合达到上限后不再累积新标记。
    pub fn mark(&self, task_id: i64) {
        let mut guard = match self.tasks.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.len() < DIRTY_COUNTER_TASK_LIMIT {
            guard.insert(task_id);
        }
    }

    /// 取出并清空当前全部脏任务标记。
    pub fn take(&self) -> Vec<i64> {
        let mut guard = match self.tasks.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let ids: Vec<i64> = guard.iter().copied().collect();
        guard.clear();
        ids
    }

    /// 刷新失败时把任务重新放回集合，等待下一周期重试。
    pub fn requeue(&self, task_id: i64) {
        self.mark(task_id);
    }

    /// 当前脏任务标记数量，供测试与诊断使用。
    pub fn len(&self) -> usize {
        match self.tasks.lock() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }

    /// 集合是否为空。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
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

async fn local_cached_object(
    path: &Path,
    relative: &Path,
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
    if expected_size > 0 && u64::try_from(expected_size).ok() != Some(size) {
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
    Ok(Some(StoredObject::new(relative, size, sha256)?))
}

async fn verify_temp_file(
    path: &Path,
    file: &rustup_sync_task_file::Model,
    size: u64,
    sha256: &str,
) -> Result<(), AppError> {
    if file.expected_size_bytes > 0 && u64::try_from(file.expected_size_bytes).ok() != Some(size) {
        // 长度不足说明响应流提前结束，临时文件是下一次续传的起点，必须保留。
        return Err(AppError::new(ErrorCode::ProxyUpstreamInvalid));
    }
    if let Some(expected) = file.expected_sha256.as_deref()
        && crate::digest::normalize_sha256(Some(expected)) != Some(sha256.to_owned())
    {
        // 长度已对但摘要不符，说明落盘的字节本身是坏的（续传时也可能是前缀坏了），
        // 保留它只会让后续每次续传都拼上同一段坏数据，必须丢弃重下。
        if let Err(error) = tokio::fs::remove_file(path).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), %error, "清理摘要不符的临时文件失败");
        }
        return Err(AppError::new(ErrorCode::ProxyUpstreamInvalid));
    }
    Ok(())
}

/// 校验 206 响应的 `Content-Range` 并取出起始偏移；缺失、格式非法或不满足边界时返回错误。
fn content_range_start(response: &reqwest::Response) -> Result<u64, AppError> {
    content_range_start_from_headers(response.headers())
}

/// 从响应头解析并校验 `Content-Range`，供下载流程与单测共用。
fn content_range_start_from_headers(headers: &reqwest::header::HeaderMap) -> Result<u64, AppError> {
    let range = headers
        .typed_get::<ContentRange>()
        .ok_or_else(invalid_content_range)?;
    let (start, end) = range.bytes_range().ok_or_else(invalid_content_range)?;
    if end < start {
        return Err(invalid_content_range());
    }
    if let Some(total) = range.bytes_len()
        && end >= total
    {
        return Err(invalid_content_range());
    }
    Ok(start)
}

/// 续传响应缺少合法的 Content-Range。
fn invalid_content_range() -> AppError {
    AppError::with_message(
        ErrorCode::ProxyUpstreamInvalid,
        "rustup 续传响应 Content-Range 无效",
    )
}

/// 对临时文件已有内容重算摘要，返回摘要与读取到的字节数。
fn prefix_hasher(path: &Path) -> Result<(Sha256, u64), AppError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; PREFIX_HASH_BUFFER_SIZE];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        let read = u64::try_from(read).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        total = total
            .checked_add(read)
            .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
    }
    Ok((hasher, total))
}

#[cfg(test)]
mod download_semaphore_tests {
    use std::sync::Arc;

    use super::RustupDownloadLimiter;

    #[test]
    fn same_limit_shares_one_semaphore() {
        let limiter = RustupDownloadLimiter::default();
        let first = limiter.semaphore(101);
        let second = limiter.semaphore(101);
        assert!(
            Arc::ptr_eq(&first, &second),
            "同一并发上限必须复用同一个进程内信号量"
        );
        assert_eq!(first.available_permits(), 101);
    }

    #[test]
    fn changed_limit_gets_a_new_semaphore() {
        let limiter = RustupDownloadLimiter::default();
        let fixed = limiter.semaphore(102);
        let changed = limiter.semaphore(103);
        assert!(
            !Arc::ptr_eq(&fixed, &changed),
            "配置上限变化后必须换用新的信号量"
        );
        assert_eq!(changed.available_permits(), 103);
        assert_eq!(
            limiter.semaphore(102).available_permits(),
            102,
            "旧上限的信号量仍可独立使用"
        );
    }

    #[test]
    fn zero_limit_falls_back_to_one_permit() {
        let limiter = RustupDownloadLimiter::default();
        assert_eq!(limiter.semaphore(0).available_permits(), 1);
    }
}

#[cfg(test)]
mod content_range_tests {
    use super::content_range_start_from_headers;

    fn parse(value: &'static str) -> Result<u64, super::AppError> {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::CONTENT_RANGE,
            reqwest::header::HeaderValue::from_static(value),
        );
        content_range_start_from_headers(&headers)
    }

    #[test]
    fn content_range_is_parsed_by_headers() {
        assert_eq!(parse("bytes 1024-2047/4096").unwrap(), 1024);
        assert_eq!(parse("bytes 0-0/*").unwrap(), 0);
        assert!(parse("bytes=0-99/100").is_err());
        assert!(parse("items 0-99/100").is_err());
        assert!(parse("").is_err());
        assert!(parse("bytes 0-99/100").is_ok());
        assert!(
            parse("bytes 0-100/100").is_err(),
            "end 超出完整长度必须拒绝"
        );
    }
}

#[cfg(test)]
mod dirty_counter_tests {
    use super::{DIRTY_COUNTER_TASK_LIMIT, DirtyCounterTasks};

    #[test]
    fn dirty_marks_are_collected_once_per_task() {
        let dirty = DirtyCounterTasks::new();
        dirty.mark(11);
        dirty.mark(11);
        dirty.mark(7);
        assert_eq!(dirty.len(), 2);
        assert_eq!(dirty.take(), vec![7, 11]);
        assert_eq!(dirty.len(), 0);
        assert!(dirty.is_empty());
    }

    #[test]
    fn failed_refresh_can_requeue_task() {
        let dirty = DirtyCounterTasks::new();
        dirty.mark(21);
        assert_eq!(dirty.take(), vec![21]);
        dirty.requeue(21);
        assert_eq!(dirty.take(), vec![21]);
    }

    #[test]
    fn dirty_marks_stop_growing_at_limit() {
        let dirty = DirtyCounterTasks::new();
        for task_id in 1..=(DIRTY_COUNTER_TASK_LIMIT as i64 + 5) {
            dirty.mark(task_id);
        }
        assert_eq!(dirty.len(), DIRTY_COUNTER_TASK_LIMIT);
        dirty.take();
    }

    /// 两个实例互不干扰：对应「同一进程连接不同数据库」的隔离要求。
    #[test]
    fn instances_are_isolated() {
        let first = DirtyCounterTasks::new();
        let second = DirtyCounterTasks::new();
        first.mark(1);
        assert!(second.is_empty());
        assert_eq!(second.take(), Vec::<i64>::new());
        assert_eq!(first.take(), vec![1]);
    }
}

#[cfg(test)]
mod available_actions_tests {
    use super::{
        ACTION_CANCEL, ACTION_DELETE, ACTION_PAUSE, ACTION_RESUME, ACTION_RETRY_FAILED,
        ACTION_STOP, available_actions,
    };

    #[test]
    fn task_actions_follow_status_and_failed_files() {
        assert_eq!(
            available_actions(2, 0),
            vec![ACTION_PAUSE, ACTION_STOP, ACTION_CANCEL, ACTION_DELETE]
        );
        assert_eq!(
            available_actions(2, 1),
            vec![
                ACTION_PAUSE,
                ACTION_STOP,
                ACTION_CANCEL,
                ACTION_DELETE,
                ACTION_RETRY_FAILED
            ]
        );
        assert_eq!(
            available_actions(3, 0),
            vec![ACTION_RESUME, ACTION_STOP, ACTION_CANCEL, ACTION_DELETE]
        );
        assert_eq!(available_actions(6, 0), vec![ACTION_DELETE]);
        assert_eq!(
            available_actions(8, 0),
            vec![ACTION_RETRY_FAILED, ACTION_DELETE]
        );
    }
}

#[cfg(test)]
mod progress_tests {
    use super::{FileCounters, progress_percent_for};

    #[test]
    fn byte_progress_is_used_when_size_known() {
        let counters = FileCounters {
            total: 2,
            downloaded: 1,
            failed: 1,
            total_bytes: 1000,
            downloaded_bytes: 250,
            ..Default::default()
        };
        assert_eq!(progress_percent_for(2, 2, &counters), 25);
    }

    #[test]
    fn failed_files_do_not_count_as_completed_in_file_fallback() {
        let counters = FileCounters {
            total: 4,
            downloaded: 2,
            failed: 1,
            skipped: 1,
            ..Default::default()
        };
        assert_eq!(progress_percent_for(2, 2, &counters), 75);
    }

    #[test]
    fn success_is_100_and_metadata_phase_without_files_is_10() {
        let counters = FileCounters::default();
        assert_eq!(progress_percent_for(6, 2, &counters), 100);
        assert_eq!(progress_percent_for(2, 1, &counters), 10);
        assert_eq!(progress_percent_for(2, 2, &counters), 0);
    }

    #[test]
    fn non_success_progress_never_reaches_100() {
        let counters = FileCounters {
            total: 1,
            downloaded: 1,
            total_bytes: 100,
            downloaded_bytes: 100,
            ..Default::default()
        };
        assert_eq!(progress_percent_for(7, 2, &counters), 99);
    }
}
