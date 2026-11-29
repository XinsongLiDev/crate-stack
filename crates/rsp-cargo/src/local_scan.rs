//! 本地扫描：导入目录扫描、元数据重建、存储对账与后台扫描任务。
//!
//! 对齐 Java 版 LocalScanServiceImpl、LocalScanTaskServiceImpl 与
//! LocalScanStorageIndexer。本模块负责收件箱遍历、静默期判断、归档与任务
//! 生命周期，Cargo 步骤在本地实现；rustup 步骤通过 RustupScanDelegate
//! 注入，从而保持 rsp-cargo 与 rsp-rustup 互不依赖。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::LocalStorage;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use rsp_infra::entity::local_scan_lease::{self, Column as LeaseColumn, Entity as LeaseEntity};
use rsp_platform::environment::EnvironmentService;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};
use rsp_platform::local_scan::{RustupScanDelegate, RustupScanFileType, RustupScanSink};
use rsp_platform::sha256_cache::Sha256MtimeCache;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::import::CargoRepositoryImportService;
use crate::index::CargoIndexPath;
use crate::manifest::{self, CrateMetadata};
use crate::rebuild::infer_registry_code;
use crate::version::uniqueness_key;

/// 导入收件箱下的 Cargo crate 目录名。
pub const CARGO_CRATES_DIR: &str = "cargo-crates";
/// 导入收件箱下的 Cargo 离线包目录名。
pub const CARGO_BUNDLES_DIR: &str = "cargo-bundles";
/// 导入收件箱下的 rustup 单文件目录名。
pub const RUSTUP_FILES_DIR: &str = "rustup-files";
/// 导入收件箱下的 rustup 离线包目录名。
pub const RUSTUP_SNAPSHOTS_DIR: &str = "rustup-snapshots";
/// 已处理文件归档目录名。
pub const PROCESSED_DIR: &str = "processed";
/// 失败文件归档目录名。
pub const FAILED_DIR: &str = "failed";
/// 单次响应最多携带的条目数。
pub const MAX_ITEMS: usize = 200;
/// 扫描租约的全局锁名称。
pub const LEASE_LOCK_NAME: &str = "global";
/// 默认 registry 编码。
pub const DEFAULT_REGISTRY: &str = "hosted";
/// artifact 类型：Cargo crate。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// 制品来源：代理缓存。
pub const ARTIFACT_SOURCE_PROXY_CACHE: i32 = 3;
/// 制品来源：本地扫描。
pub const ARTIFACT_SOURCE_LOCAL_SCAN: i32 = 6;
/// 制品来源：命令行上传。
pub const ARTIFACT_SOURCE_CLI_UPLOAD: i32 = 2;
/// 版本来源：命令行上传。
pub const CRATE_VERSION_SOURCE_CLI_UPLOAD: i32 = 3;
/// 版本来源：本地扫描。
pub const CRATE_VERSION_SOURCE_LOCAL_SCAN: i32 = 7;
/// crate 文件内容类型。
pub const CRATE_CONTENT_TYPE: &str = "application/gzip";
/// 默认单次扫描文件数上限。
pub const DEFAULT_MAX_FILES_PER_RUN: i64 = 200;
/// 归档目标重试上限。
const ARCHIVE_TARGET_RETRY: usize = 1000;
/// 摘要计算缓冲区大小。
const DIGEST_BUFFER_SIZE: usize = 64 * 1024;
/// rustup 单文件后缀。
const RUSTUP_FILE_EXTENSIONS: &[&str] = &[
    ".tar.xz", ".tar.gz", ".tar.zst", ".tar", ".xz", ".gz", ".zst", ".zip", ".exe", ".msi", ".pkg",
    ".asc",
];

/// 本地扫描类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanType {
    /// 导入收件箱扫描。
    ImportInbox,
    /// 元数据重建。
    RebuildMetadata,
    /// 正式存储对账。
    StorageReconcile,
}

impl LocalScanType {
    /// 稳定协议值：import_inbox=1、rebuild_metadata=2、storage_reconcile=3。
    pub const fn code(self) -> i32 {
        match self {
            Self::ImportInbox => 1,
            Self::RebuildMetadata => 2,
            Self::StorageReconcile => 3,
        }
    }

    /// 解析协议值，未知值返回 LOCAL_SCAN_TYPE_INVALID。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::ImportInbox),
            2 => Ok(Self::RebuildMetadata),
            3 => Ok(Self::StorageReconcile),
            _ => Err(AppError::new(ErrorCode::LocalScanTypeInvalid)),
        }
    }

    /// 对应后台任务类型。
    pub const fn job_type(self) -> JobType {
        match self {
            Self::ImportInbox => JobType::LocalImportScan,
            Self::RebuildMetadata => JobType::MetadataRebuild,
            Self::StorageReconcile => JobType::StorageReconcile,
        }
    }

    /// 任务标题动作名。
    pub const fn action(self) -> &'static str {
        match self {
            Self::ImportInbox => "本地导入目录扫描",
            Self::RebuildMetadata => "本地元数据重建",
            Self::StorageReconcile => "手动对齐 Cargo/rustup 存储",
        }
    }
}

/// 扫描条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanItemStatus {
    /// 已导入。
    Imported,
    /// 已跳过。
    Skipped,
    /// 失败。
    Failed,
    /// 已移动。
    Moved,
    /// 已复制。
    Copied,
    /// 已删除。
    Deleted,
}

impl LocalScanItemStatus {
    /// 稳定协议值：imported=1、skipped=2、failed=3、moved=4、copied=5、deleted=6。
    pub const fn code(self) -> i32 {
        match self {
            Self::Imported => 1,
            Self::Skipped => 2,
            Self::Failed => 3,
            Self::Moved => 4,
            Self::Copied => 5,
            Self::Deleted => 6,
        }
    }
}

/// 扫描文件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanFileType {
    /// Cargo crate 文件。
    CargoCrate,
    /// Cargo v2 仓库离线包。
    CargoRepositoryBundle,
    /// rustup 单文件。
    RustupFile,
    /// rustup 离线包。
    RustupRepositoryBundle,
    /// 元数据记录。
    MetadataRecord,
}

impl LocalScanFileType {
    /// 稳定协议值：cargo_crate=1、cargo_bundle=2、rustup_file=3、rustup_bundle=4、metadata=5。
    pub const fn code(self) -> i32 {
        match self {
            Self::CargoCrate => 1,
            Self::CargoRepositoryBundle => 2,
            Self::RustupFile => 3,
            Self::RustupRepositoryBundle => 4,
            Self::MetadataRecord => 5,
        }
    }
}

/// 扫描请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalScanRequest {
    /// 可选根目录；正式存储扫描只允许使用配置目录。
    #[serde(default)]
    pub root_path: Option<String>,
    /// 是否预检，缺省为 true。
    #[serde(default)]
    pub dry_run: Option<bool>,
}

impl LocalScanRequest {
    /// 规整后的预检开关：缺省按 true 处理。
    pub fn dry_run(&self) -> bool {
        self.dry_run != Some(false)
    }
}

/// 创建本地扫描任务请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateLocalScanTaskRequest {
    /// 扫描类型 code。
    #[serde(default)]
    pub scan_type: Option<i32>,
    /// 可选根目录。
    #[serde(default)]
    pub root_path: Option<String>,
    /// 是否预检，缺省为 true。
    #[serde(default)]
    pub dry_run: Option<bool>,
}

impl CreateLocalScanTaskRequest {
    /// 规整后的预检开关：缺省按 true 处理。
    pub fn dry_run(&self) -> bool {
        self.dry_run != Some(false)
    }
}

/// 单条扫描结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanItemResponse {
    /// 文件路径或逻辑标识。
    pub path: String,
    /// 文件类型 code。
    pub file_type: i32,
    /// 状态 code。
    pub status: i32,
    /// 说明文案。
    pub message: String,
}

/// 扫描响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanResponse {
    /// 扫描类型 code。
    pub scan_type: i32,
    /// 扫描根目录。
    pub root_path: String,
    /// 是否预检。
    pub dry_run: bool,
    /// 扫描到的文件数。
    pub scanned_files: i64,
    /// 导入数量。
    pub imported: i64,
    /// 跳过数量。
    pub skipped: i64,
    /// 失败数量。
    pub failed: i64,
    /// 移动数量。
    pub moved: i64,
    /// 复制数量。
    pub copied: i64,
    /// 删除数量。
    pub deleted: i64,
    /// 耗时毫秒。
    pub duration_millis: i64,
    /// 明细条目，最多 MAX_ITEMS 条。
    pub items: Vec<LocalScanItemResponse>,
    /// 明细条目总数。
    pub total_items: i64,
    /// 明细是否被截断。
    pub items_truncated: bool,
}

/// 扫描配置响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanConfigResponse {
    /// 是否启用定时扫描。
    pub enabled: bool,
    /// 导入收件箱根目录。
    pub import_inbox_root: String,
    /// 正式存储根目录。
    pub storage_root: String,
    /// 调度间隔，ISO-8601 时长文本。
    pub fixed_delay: String,
    /// 文件稳定静默期毫秒。
    pub stable_quiet_period_millis: i64,
    /// 单次扫描最多处理文件数，-1 表示不限。
    pub max_files_per_run: i64,
}

/// 扫描累加器：统计计数并保留前 MAX_ITEMS 条明细。
#[derive(Debug)]
pub struct LocalScanAccumulator {
    scan_type: LocalScanType,
    root_path: String,
    dry_run: bool,
    started: std::time::Instant,
    scanned_files: i64,
    imported: i64,
    skipped: i64,
    failed: i64,
    moved: i64,
    copied: i64,
    deleted: i64,
    total_items: i64,
    items: Vec<LocalScanItemResponse>,
}

impl LocalScanAccumulator {
    /// 创建累加器。
    pub fn new(scan_type: LocalScanType, root_path: impl Into<String>, dry_run: bool) -> Self {
        Self {
            scan_type,
            root_path: root_path.into(),
            dry_run,
            started: std::time::Instant::now(),
            scanned_files: 0,
            imported: 0,
            skipped: 0,
            failed: 0,
            moved: 0,
            copied: 0,
            deleted: 0,
            total_items: 0,
            items: Vec::new(),
        }
    }

    /// 记录扫描到的文件。
    pub fn increment_scanned(&mut self) {
        self.scanned_files += 1;
    }

    /// 记录导入成功。
    pub fn record_imported(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        count: i64,
        message: impl Into<String>,
    ) {
        self.imported += count.max(0);
        self.push(path, file_type, LocalScanItemStatus::Imported, message);
    }

    /// 记录跳过。
    pub fn record_skipped(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        count: i64,
        message: impl Into<String>,
    ) {
        self.skipped += count.max(0);
        self.push(path, file_type, LocalScanItemStatus::Skipped, message);
    }

    /// 记录失败。
    pub fn record_failed(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        message: impl Into<String>,
    ) {
        self.failed += 1;
        self.push(path, file_type, LocalScanItemStatus::Failed, message);
    }

    /// 记录删除。
    pub fn record_deleted(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        message: impl Into<String>,
    ) {
        self.deleted += 1;
        self.push(path, file_type, LocalScanItemStatus::Deleted, message);
    }

    /// 记录归档移动。
    pub fn record_moved(&mut self, count: i64) {
        self.moved += count.max(0);
    }

    /// 记录归档复制。
    pub fn record_copied(&mut self, count: i64) {
        self.copied += count.max(0);
    }

    /// 是否存在失败条目。
    pub fn has_failures(&self) -> bool {
        self.failed > 0
    }

    /// 输出响应。
    pub fn finish(self) -> LocalScanResponse {
        let total_items = self.total_items;
        let items_len = self.items.len() as i64;
        LocalScanResponse {
            scan_type: self.scan_type.code(),
            root_path: self.root_path,
            dry_run: self.dry_run,
            scanned_files: self.scanned_files,
            imported: self.imported,
            skipped: self.skipped,
            failed: self.failed,
            moved: self.moved,
            copied: self.copied,
            deleted: self.deleted,
            duration_millis: self.started.elapsed().as_millis() as i64,
            items: self.items,
            total_items,
            items_truncated: total_items > items_len,
        }
    }

    fn push(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        status: LocalScanItemStatus,
        message: impl Into<String>,
    ) {
        self.total_items += 1;
        if self.items.len() >= MAX_ITEMS {
            return;
        }
        self.items.push(LocalScanItemResponse {
            path: path.into(),
            file_type: file_type.code(),
            status: status.code(),
            message: message.into(),
        });
    }
}

impl RustupScanSink for LocalScanAccumulator {
    fn increment_scanned(&mut self) {
        self.scanned_files += 1;
    }

    fn record_imported(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    ) {
        LocalScanAccumulator::record_imported(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            count,
            message.to_owned(),
        );
    }

    fn record_skipped(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    ) {
        LocalScanAccumulator::record_skipped(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            count,
            message.to_owned(),
        );
    }

    fn record_failed(&mut self, path: &str, file_type: RustupScanFileType, message: &str) {
        LocalScanAccumulator::record_failed(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            message.to_owned(),
        );
    }

    fn record_deleted(&mut self, path: &str, file_type: RustupScanFileType, message: &str) {
        LocalScanAccumulator::record_deleted(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            message.to_owned(),
        );
    }
}

/// 把 rustup 扫描文件类型映射为本地扫描文件类型。
fn rustup_file_type(file_type: RustupScanFileType) -> LocalScanFileType {
    match file_type {
        RustupScanFileType::RustupFile => LocalScanFileType::RustupFile,
        RustupScanFileType::RustupRepositoryBundle => LocalScanFileType::RustupRepositoryBundle,
        RustupScanFileType::MetadataRecord => LocalScanFileType::MetadataRecord,
    }
}

/// 本地扫描服务。
#[derive(Debug, Clone)]
pub struct LocalScanService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
    queue: Option<std::sync::Arc<JobQueue>>,
    rustup: Option<std::sync::Arc<dyn RustupScanDelegate>>,
    sha256: Sha256MtimeCache,
}

impl LocalScanService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        let sha256 = Sha256MtimeCache::new(db.clone(), &config.local_scan);
        Self {
            db,
            storage,
            config,
            queue: None,
            rustup: None,
            sha256,
        }
    }

    /// SHA-256 计算与 mtime 缓存。
    pub fn sha256_cache(&self) -> &Sha256MtimeCache {
        &self.sha256
    }

    /// 注入 rustup 域扫描委托；未注入时 rustup 步骤以 skipped 条目说明。
    pub fn with_rustup(mut self, rustup: Option<std::sync::Arc<dyn RustupScanDelegate>>) -> Self {
        self.rustup = rustup;
        self
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 扫描配置响应。
    pub fn config_view(&self) -> Result<LocalScanConfigResponse, AppError> {
        let storage_root = storage_root_path(&self.storage)?;
        let inbox = self
            .config
            .local_scan
            .effective_import_inbox_root(&storage_root);
        Ok(LocalScanConfigResponse {
            enabled: self.config.local_scan.enabled,
            import_inbox_root: to_slash_path(&inbox),
            storage_root: to_slash_path(&storage_root),
            fixed_delay: iso_duration(self.config.local_scan.fixed_delay_ms),
            stable_quiet_period_millis: self.config.local_scan.stable_quiet_period_ms as i64,
            max_files_per_run: normalize_max_files(self.config.local_scan.max_files_per_run),
        })
    }

    /// 执行导入收件箱扫描。
    pub async fn scan_import_inbox(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let token = self.acquire_lease().await?;
        let result = self.scan_import_inbox_inner(request).await;
        self.release_lease(&token).await;
        result
    }

    /// 执行元数据重建。
    pub async fn rebuild_metadata(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        self.rebuild_metadata_inner(request).await
    }

    /// 执行正式存储对账。
    pub async fn reconcile_storage(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        self.reconcile_storage_inner(request).await
    }

    /// 按类型分派扫描。
    pub async fn execute(
        &self,
        scan_type: LocalScanType,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        match scan_type {
            LocalScanType::ImportInbox => self.scan_import_inbox(request).await,
            LocalScanType::RebuildMetadata => self.rebuild_metadata(request).await,
            LocalScanType::StorageReconcile => self.reconcile_storage(request).await,
        }
    }

    /// 创建本地扫描后台任务。
    pub async fn create_task(
        &self,
        request: Option<CreateLocalScanTaskRequest>,
    ) -> Result<JobView, AppError> {
        let request = normalize_task_request(request)?;
        let scan_type = LocalScanType::from_code(
            request
                .scan_type
                .ok_or_else(|| AppError::new(ErrorCode::LocalScanTypeRequired))?,
        )?;
        let title = build_task_title(scan_type, request.dry_run());
        let request_json = serde_json::to_string(&request).map_err(json_error)?;
        let job = JobLifecycle::new(self.db.clone())
            .create(scan_type.job_type(), &title, Some(&request_json))
            .await?;
        let job_id = job.id;
        self.enqueue(job_id, scan_type.job_type()).await;
        self.get_task(job_id).await
    }

    /// 查询本地扫描任务。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_scan_job(job_id).await?;
        Ok(JobView::from_model(&job))
    }

    /// 读取扫描任务；不存在时按本地扫描语义返回专用错误码。
    async fn require_scan_job(
        &self,
        job_id: i64,
    ) -> Result<rsp_infra::entity::job::Model, AppError> {
        JobLifecycle::new(self.db.clone())
            .require_job(job_id)
            .await
            .map_err(|error| {
                if error.code() == ErrorCode::JobNotFound {
                    AppError::new(ErrorCode::LocalScanTaskNotFound)
                } else {
                    error
                }
            })
    }

    /// 取消本地扫描任务。
    pub async fn cancel_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_scan_job(job_id).await?;
        require_local_scan_job(&job)?;
        if JobLifecycle::is_terminal(job.status) {
            return Ok(JobView::from_model(&job));
        }
        JobLifecycle::new(self.db.clone())
            .mark_canceled(job_id)
            .await?;
        self.get_task(job_id).await
    }

    /// 后台执行扫描任务。
    pub async fn run_task(&self, job_id: i64) {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let Ok(job) = lifecycle.require_job(job_id).await else {
            return;
        };
        if job.status != JobStatus::Pending.code() || require_local_scan_job(&job).is_err() {
            return;
        }
        if !matches!(lifecycle.mark_running(job_id, 1).await, Ok(true)) {
            return;
        }
        let request = match read_task_request(&job) {
            Ok(value) => value,
            Err(error) => {
                let _ = lifecycle.mark_failed(job_id, error.message(), None).await;
                return;
            }
        };
        let scan_type = match request
            .scan_type
            .ok_or_else(|| AppError::new(ErrorCode::LocalScanTypeRequired))
            .and_then(LocalScanType::from_code)
        {
            Ok(value) => value,
            Err(error) => {
                let _ = lifecycle.mark_failed(job_id, error.message(), None).await;
                return;
            }
        };
        let scan_request = LocalScanRequest {
            root_path: request.root_path.clone(),
            dry_run: Some(request.dry_run()),
        };
        match self.execute(scan_type, &scan_request).await {
            Ok(response) => {
                let payload = serde_json::to_string(&response).ok();
                if response.failed > 0 {
                    let _ = lifecycle
                        .mark_failed(
                            job_id,
                            "存在失败条目，请查看任务结果明细",
                            payload.as_deref(),
                        )
                        .await;
                } else {
                    let _ = lifecycle.mark_success(job_id, payload.as_deref()).await;
                }
            }
            Err(error) => {
                let _ = lifecycle
                    .mark_failed(job_id, &safe_message(&error), None)
                    .await;
            }
        }
    }

    /// 定时扫描入口：enabled 为 false 时直接返回 None。
    pub async fn scheduled_scan(&self) -> Result<Option<LocalScanResponse>, AppError> {
        if !self.config.local_scan.enabled {
            return Ok(None);
        }
        let request = LocalScanRequest {
            root_path: None,
            dry_run: Some(false),
        };
        self.scan_import_inbox(&request).await.map(Some)
    }

    /// 提交后台任务：优先投递到任务队列，队列不可用时回退直接 spawn。
    async fn enqueue(&self, job_id: i64, job_type: JobType) {
        if let Some(queue) = self.queue.as_ref()
            && queue.submit(JobTask::new(job_id, job_type)).is_ok()
        {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                let service = self.clone();
                handle.spawn(async move { service.run_task(job_id).await });
            }
            Err(error) => {
                tracing::error!(error = %error, job_id, "提交本地扫描后台任务失败");
                let _ = JobLifecycle::new(self.db.clone())
                    .mark_pending_failed(job_id, "提交本地扫描后台任务失败，请重试")
                    .await;
            }
        }
    }

    /// 获取扫描租约。
    async fn acquire_lease(&self) -> Result<String, AppError> {
        let token = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let expires_at = now + self.config.local_scan.lease_ttl_ms as i64;
        let updated = LeaseEntity::update_many()
            .col_expr(LeaseColumn::OwnerToken, Expr::value(Some(token.clone())))
            .col_expr(LeaseColumn::ExpiresAt, Expr::value(expires_at))
            .col_expr(
                LeaseColumn::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .filter(
                Condition::any()
                    .add(LeaseColumn::OwnerToken.is_null())
                    .add(LeaseColumn::ExpiresAt.lte(now)),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if updated.rows_affected > 0 {
            return Ok(token);
        }
        let existing = LeaseEntity::find()
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if existing.is_none() {
            let now_at = Utc::now().fixed_offset();
            let active = local_scan_lease::ActiveModel {
                lock_name: Set(LEASE_LOCK_NAME.to_owned()),
                owner_token: Set(Some(token.clone())),
                expires_at: Set(expires_at),
                created_at: Set(now_at),
                updated_at: Set(now_at),
                ..Default::default()
            };
            if active.insert(&self.db).await.is_ok() {
                return Ok(token);
            }
        }
        Err(AppError::new(ErrorCode::LocalScanAlreadyRunning))
    }

    /// 释放扫描租约。
    async fn release_lease(&self, token: &str) {
        let result = LeaseEntity::update_many()
            .col_expr(LeaseColumn::OwnerToken, Expr::value(Some(String::new())))
            .col_expr(LeaseColumn::ExpiresAt, Expr::value(0_i64))
            .col_expr(
                LeaseColumn::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .filter(LeaseColumn::OwnerToken.eq(token))
            .exec(&self.db)
            .await;
        if let Err(error) = result {
            tracing::warn!(error = %error, "释放本地扫描租约失败");
        }
    }

    /// 导入收件箱扫描主流程。
    async fn scan_import_inbox_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = storage_root_path(&self.storage)?;
        let default_root = self
            .config
            .local_scan
            .effective_import_inbox_root(&storage_root);
        let inbox_root = resolve_scan_root(request, &default_root)?;
        let dry_run = request.dry_run();
        if !dry_run {
            create_inbox_directories(&inbox_root)?;
        }
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::ImportInbox,
            to_slash_path(&inbox_root),
            dry_run,
        );
        let mut remaining = normalize_max_files(self.config.local_scan.max_files_per_run);
        let mut touched: Vec<String> = Vec::new();
        for (child, file_type) in [
            (CARGO_CRATES_DIR, LocalScanFileType::CargoCrate),
            (CARGO_BUNDLES_DIR, LocalScanFileType::CargoRepositoryBundle),
            (RUSTUP_FILES_DIR, LocalScanFileType::RustupFile),
            (
                RUSTUP_SNAPSHOTS_DIR,
                LocalScanFileType::RustupRepositoryBundle,
            ),
        ] {
            remaining = self
                .scan_inbox_directory(
                    &inbox_root,
                    child,
                    file_type,
                    remaining,
                    &mut accumulator,
                    &mut touched,
                )
                .await?;
        }
        let response = accumulator.finish();
        if !dry_run {
            self.refresh_indexes(&touched).await;
        }
        Ok(response)
    }

    /// 扫描单个收件箱子目录，返回剩余可处理文件数。
    async fn scan_inbox_directory(
        &self,
        inbox_root: &Path,
        child: &str,
        file_type: LocalScanFileType,
        remaining: i64,
        accumulator: &mut LocalScanAccumulator,
        touched: &mut Vec<String>,
    ) -> Result<i64, AppError> {
        if remaining == 0 {
            return Ok(remaining);
        }
        let directory = inbox_root.join(child);
        ensure_under_root(inbox_root, &directory)?;
        if !directory.is_dir() {
            return Ok(remaining);
        }
        let processed_root = inbox_root.join(PROCESSED_DIR);
        let failed_root = inbox_root.join(FAILED_DIR);
        let mut files = Vec::new();
        collect_regular_files(&directory, &mut files);
        files.retain(|path| !path.starts_with(&processed_root) && !path.starts_with(&failed_root));
        files.sort();
        if remaining >= 0 {
            files.truncate(remaining as usize);
        }
        let total = files.len() as i64;
        if !accumulator.dry_run {
            self.wait_for_quiet_period(&files).await;
        }
        for file in files {
            self.process_inbox_file(inbox_root, &file, file_type, accumulator, touched)
                .await;
        }
        if remaining < 0 {
            Ok(-1)
        } else {
            Ok(remaining - total)
        }
    }

    /// 等待本批文件进入稳定静默期。
    async fn wait_for_quiet_period(&self, files: &[PathBuf]) {
        let quiet = self.config.local_scan.stable_quiet_period_ms as i64;
        if quiet <= 0 {
            return;
        }
        let now = Utc::now().timestamp_millis();
        let latest = files
            .iter()
            .filter_map(|path| modified_millis(path))
            .max()
            .unwrap_or(now);
        let ready_at = latest + quiet;
        if ready_at > now {
            let wait = (ready_at - now).max(0) as u64;
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        }
    }

    /// 处理单个收件箱文件。
    async fn process_inbox_file(
        &self,
        inbox_root: &Path,
        file: &Path,
        file_type: LocalScanFileType,
        accumulator: &mut LocalScanAccumulator,
        touched: &mut Vec<String>,
    ) {
        accumulator.increment_scanned();
        let relative = relative_text(inbox_root, file);
        if let Err(error) = ensure_under_root(inbox_root, file) {
            accumulator.record_failed(relative, file_type, error.message());
            return;
        }
        if !is_expected_inbox_file(file_type, file) {
            accumulator.record_skipped(relative, file_type, 1, "文件后缀不匹配，已跳过");
            return;
        }
        if accumulator.dry_run {
            accumulator.record_skipped(relative, file_type, 1, "预检模式未执行导入");
            return;
        }
        let quiet = self.config.local_scan.stable_quiet_period_ms as i64;
        if let Some(modified) = modified_millis(file)
            && Utc::now().timestamp_millis() - modified < quiet
        {
            accumulator.record_skipped(relative, file_type, 1, "文件仍在变化，等待下次扫描");
            return;
        }
        match self.import_file(file, file_type).await {
            Ok(outcome) => {
                if outcome.imported > 0 {
                    accumulator.record_imported(
                        relative.clone(),
                        file_type,
                        outcome.imported,
                        outcome.message.clone(),
                    );
                }
                if outcome.skipped > 0 {
                    accumulator.record_skipped(
                        relative.clone(),
                        file_type,
                        outcome.skipped,
                        outcome.message,
                    );
                }
                if let Some(code) = outcome.registry_code {
                    touched.push(code);
                }
                match archive_inbox_file(inbox_root, file, PROCESSED_DIR) {
                    Ok(ArchiveOutcome::Moved) => accumulator.record_moved(1),
                    Ok(ArchiveOutcome::Copied) => accumulator.record_copied(1),
                    Err(error) => accumulator.record_failed(relative, file_type, error.message()),
                }
            }
            Err(error) => {
                accumulator.record_failed(relative, file_type, error.message());
                if let Err(archive_error) = archive_inbox_file(inbox_root, file, FAILED_DIR) {
                    tracing::warn!(
                        error = %archive_error.message(),
                        "本地扫描失败文件归档失败"
                    );
                }
            }
        }
    }

    /// 导入单个收件箱文件。
    async fn import_file(
        &self,
        file: &Path,
        file_type: LocalScanFileType,
    ) -> Result<ImportOutcome, AppError> {
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        match file_type {
            LocalScanFileType::CargoCrate => {
                EnvironmentService::new(self.config.clone())
                    .require_direct_upload_allowed()
                    .await?;
                let registry = self.import_crate_file(file, &file_name).await?;
                Ok(ImportOutcome {
                    imported: 1,
                    skipped: 0,
                    message: format!("crate 已导入: {file_name}"),
                    registry_code: Some(registry),
                })
            }
            LocalScanFileType::CargoRepositoryBundle => {
                let service = CargoRepositoryImportService::new(
                    self.db.clone(),
                    self.storage.clone(),
                    self.config.cargo.import.clone(),
                );
                let response = service
                    .import_bundle_from_path(file.to_path_buf(), "")
                    .await?;
                Ok(ImportOutcome {
                    imported: response.imported,
                    skipped: response.skipped,
                    message: "Cargo v2 仓库包已导入".to_owned(),
                    registry_code: Some(response.completeness.registry_code),
                })
            }
            LocalScanFileType::RustupFile | LocalScanFileType::RustupRepositoryBundle => {
                let scan_file_type = if matches!(file_type, LocalScanFileType::RustupFile) {
                    RustupScanFileType::RustupFile
                } else {
                    RustupScanFileType::RustupRepositoryBundle
                };
                let Some(delegate) = self.rustup.as_ref() else {
                    return Ok(ImportOutcome {
                        imported: 0,
                        skipped: 1,
                        message: "未注入 rustup 扫描委托，本次跳过".to_owned(),
                        registry_code: None,
                    });
                };
                let outcome = delegate.import_inbox_file(file, scan_file_type).await?;
                Ok(ImportOutcome {
                    imported: outcome.imported,
                    skipped: outcome.skipped,
                    message: outcome.message,
                    registry_code: None,
                })
            }
            LocalScanFileType::MetadataRecord => Ok(ImportOutcome {
                imported: 0,
                skipped: 1,
                message: "元数据记录不能作为导入文件处理".to_owned(),
                registry_code: None,
            }),
        }
    }

    /// 导入单个 crate 文件并返回 registry 编码。
    async fn import_crate_file(&self, file: &Path, file_name: &str) -> Result<String, AppError> {
        if !file_name.ends_with(".crate") {
            return Err(AppError::new(ErrorCode::CrateFileSuffixInvalid));
        }
        let metadata = manifest::read_metadata(file)?;
        let crate_name = CargoIndexPath::parse_crate_name(&metadata.name)?;
        let semver_key = uniqueness_key(&metadata.version)?;
        let display_name = CargoIndexPath::normalize_crate_display_name(&metadata.name)?;
        let relative = format!(
            "cargo/hosted/uploads/{}-{}",
            uuid::Uuid::new_v4(),
            file_name
        );
        let storage = self.storage.clone();
        let source = file.to_path_buf();
        let relative_for_save = relative.clone();
        let stored = tokio::task::spawn_blocking(move || {
            storage.save_file(Path::new(&relative_for_save), &source)
        })
        .await
        .map_err(join_error)??;
        let size_bytes = stored.size as i64;
        let sha256 = stored.sha256.clone();
        let now = Utc::now().fixed_offset();
        let db = self.db.clone();
        let crate_name_owned = crate_name.clone();
        let version = metadata.version.clone();
        let file_name_owned = file_name.to_owned();
        let relative_owned = relative.clone();
        let result = db
            .transaction::<_, (), AppError>(move |txn| {
                Box::pin(async move {
                    let existing = ArtifactEntity::find()
                        .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
                        .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
                        .one(txn)
                        .await
                        .map_err(map_db_error)?;
                    if existing.is_none() {
                        artifact::ActiveModel {
                            kind: Set(ARTIFACT_KIND_CARGO_CRATE),
                            source: Set(ARTIFACT_SOURCE_CLI_UPLOAD),
                            package_name: Set(Some(crate_name_owned.clone())),
                            package_version: Set(Some(version.clone())),
                            file_name: Set(file_name_owned.clone()),
                            storage_path: Set(relative_owned.clone()),
                            size_bytes: Set(size_bytes),
                            sha256: Set(sha256.clone()),
                            content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
                            created_at: Set(now),
                            updated_at: Set(now),
                            ..Default::default()
                        }
                        .insert(txn)
                        .await
                        .map_err(map_db_error)?;
                    }
                    let found = VersionEntity::find()
                        .filter(VersionColumn::RegistryCode.eq(DEFAULT_REGISTRY))
                        .filter(VersionColumn::CrateName.eq(crate_name_owned.as_str()))
                        .filter(VersionColumn::SemverKey.eq(semver_key.as_str()))
                        .one(txn)
                        .await
                        .map_err(map_db_error)?;
                    if found.is_none() {
                        crate_version::ActiveModel {
                            registry_code: Set(DEFAULT_REGISTRY.to_owned()),
                            crate_name: Set(crate_name_owned),
                            crate_display_name: Set(Some(display_name)),
                            crate_version: Set(version),
                            semver_key: Set(Some(semver_key)),
                            dependencies_json: Set(default_text(&metadata.dependencies_json, "[]")),
                            features_json: Set(default_text(&metadata.features_json, "{}")),
                            features2_json: Set(metadata.features2_json.clone()),
                            links: Set(metadata.links.clone()),
                            rust_version: Set(metadata.rust_version.clone()),
                            description: Set(normalize_optional(metadata.description.as_deref())),
                            yanked: Set(false),
                            size_bytes: Set(size_bytes),
                            sha256: Set(sha256),
                            file_name: Set(file_name_owned),
                            storage_path: Set(relative_owned),
                            source: Set(CRATE_VERSION_SOURCE_CLI_UPLOAD),
                            created_at: Set(now),
                            updated_at: Set(now),
                            ..Default::default()
                        }
                        .insert(txn)
                        .await
                        .map_err(map_db_error)?;
                    }
                    Ok(())
                })
            })
            .await;
        if let Err(error) = result {
            let storage = self.storage.clone();
            let cleanup = relative.clone();
            let _ = tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup))).await;
            return Err(map_txn_error(error));
        }
        Ok(DEFAULT_REGISTRY.to_owned())
    }

    /// 刷新受影响的 Cargo 索引。
    async fn refresh_indexes(&self, registries: &[String]) {
        let mut unique: Vec<String> = Vec::new();
        for code in registries {
            let trimmed = code.trim();
            if trimmed.is_empty() || unique.iter().any(|item| item == trimmed) {
                continue;
            }
            unique.push(trimmed.to_owned());
        }
        for registry in unique {
            let service = crate::rebuild::CargoIndexRebuildService::new(
                self.db.clone(),
                self.storage.clone(),
            );
            if let Err(error) = service.rebuild(&registry).await {
                tracing::warn!(error = %error.message(), registry, "本地扫描后刷新索引失败");
            }
        }
    }

    /// 元数据重建主流程。
    async fn rebuild_metadata_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = self.resolve_storage_root(request)?;
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::RebuildMetadata,
            to_slash_path(&storage_root),
            request.dry_run(),
        );
        self.rebuild_artifact_metadata(&storage_root, &mut accumulator, false, None)
            .await?;
        if let Some(delegate) = self.rustup.as_ref() {
            delegate
                .rebuild_metadata(&storage_root, request.dry_run(), &mut accumulator)
                .await?;
        }
        let response = accumulator.finish();
        if !request.dry_run() {
            self.refresh_indexes(&[DEFAULT_REGISTRY.to_owned()]).await;
        }
        Ok(response)
    }

    /// 正式存储对账主流程。
    async fn reconcile_storage_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = self.resolve_storage_root(request)?;
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::StorageReconcile,
            to_slash_path(&storage_root),
            request.dry_run(),
        );
        let indexed_files = count_crate_files(&storage_root.join("cargo"))
            + self
                .rustup
                .as_ref()
                .map(|delegate| delegate.count_payload_files(&storage_root))
                .unwrap_or(0);
        let remove_missing_records = indexed_files > 0;
        if !remove_missing_records {
            accumulator.record_skipped(
                "storage-index",
                LocalScanFileType::MetadataRecord,
                1,
                "正式存储未发现任何可索引文件，疑似 storage.root 配置错误，本次保留缺失记录",
            );
        }
        let index = self
            .build_local_file_index(&storage_root, request.dry_run())
            .await?;
        self.rebuild_artifact_metadata(
            &storage_root,
            &mut accumulator,
            remove_missing_records,
            Some(&index),
        )
        .await?;
        self.reconcile_cargo_storage(&storage_root, &mut accumulator)
            .await?;
        if let Some(delegate) = self.rustup.as_ref() {
            delegate
                .reconcile_storage(&storage_root, request.dry_run(), &mut accumulator)
                .await?;
        } else {
            accumulator.record_skipped(
                "rustup",
                LocalScanFileType::MetadataRecord,
                1,
                "未注入 rustup 扫描委托，本次跳过 rustup 存储对账",
            );
        }
        let response = accumulator.finish();
        if !request.dry_run() {
            self.refresh_indexes(&[DEFAULT_REGISTRY.to_owned()]).await;
        }
        Ok(response)
    }

    /// 解析并校验正式存储根目录。
    fn resolve_storage_root(&self, request: &LocalScanRequest) -> Result<PathBuf, AppError> {
        let configured = storage_root_path(&self.storage)?;
        if let Some(requested) = request.root_path.as_deref()
            && !requested.trim().is_empty()
        {
            let requested = std::path::absolute(Path::new(requested.trim())).map_err(io_error)?;
            if requested != configured {
                return Err(AppError::new(ErrorCode::LocalScanStorageRootForbidden));
            }
        }
        if !configured.is_dir() {
            return Err(AppError::new(ErrorCode::LocalScanStorageRootInvalid));
        }
        let has_cargo = configured.join("cargo").is_dir();
        let has_rustup = configured.join("rustup").is_dir();
        if !has_cargo && !has_rustup {
            return Err(AppError::new(ErrorCode::LocalScanStorageRootInvalid));
        }
        Ok(configured)
    }

    /// 重建 artifact 元数据。
    async fn rebuild_artifact_metadata(
        &self,
        storage_root: &Path,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        let batch = self.config.local_scan.effective_batch_update_size();
        let mut last_id = 0_i64;
        loop {
            let page = ArtifactEntity::find()
                .filter(ArtifactColumn::Id.gt(last_id))
                .order_by_asc(ArtifactColumn::Id)
                .limit(batch)
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            if page.is_empty() {
                break;
            }
            last_id = page.last().map(|row| row.id).unwrap_or(last_id);
            for artifact in page {
                if let Err(error) = self
                    .rebuild_single_artifact(
                        storage_root,
                        &artifact,
                        accumulator,
                        remove_missing_records,
                        index,
                    )
                    .await
                {
                    accumulator.record_failed(
                        metadata_record_path(&artifact),
                        LocalScanFileType::MetadataRecord,
                        format!("处理制品元数据失败：{}", error.message()),
                    );
                }
            }
        }
        Ok(())
    }

    /// 重建单条 artifact 元数据。
    async fn rebuild_single_artifact(
        &self,
        storage_root: &Path,
        artifact: &artifact::Model,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        accumulator.increment_scanned();
        let mut relative = artifact.storage_path.replace('\\', "/");
        let mut path = storage_root.join(&relative);
        let mut repaired = false;
        if ensure_under_root(storage_root, &path).is_err() || !path.is_file() {
            match find_local_artifact_file(storage_root, artifact, index) {
                None => {
                    let conflicts = index
                        .map(|value| value.find_by_file_name(&artifact.file_name).len())
                        .unwrap_or(0);
                    if conflicts > 1 {
                        accumulator.record_failed(
                            metadata_record_path(artifact),
                            LocalScanFileType::MetadataRecord,
                            "存在多个同名本地文件，无法安全匹配，已保留数据库记录",
                        );
                        return Ok(());
                    }
                    return self
                        .remove_missing_artifact(
                            storage_root,
                            artifact,
                            &relative,
                            accumulator,
                            remove_missing_records,
                        )
                        .await;
                }
                Some(found) => {
                    relative = found;
                    path = storage_root.join(&relative);
                    repaired = true;
                }
            }
        }
        let write_cache = !accumulator.dry_run;
        let sha256 = self.sha256.sha256(&path, write_cache).await?;
        let size_bytes = file_size(&path);
        let mut active = artifact::ActiveModel {
            id: sea_orm::ActiveValue::Unchanged(artifact.id),
            ..Default::default()
        };
        let mut changed = false;
        if repaired {
            active.storage_path = Set(relative.clone());
            changed = true;
        }
        if size_bytes != artifact.size_bytes {
            active.size_bytes = Set(size_bytes);
            changed = true;
        }
        if !sha256.eq_ignore_ascii_case(&artifact.sha256) {
            active.sha256 = Set(sha256.clone());
            changed = true;
        }
        if changed && !accumulator.dry_run {
            active.updated_at = Set(Utc::now().fixed_offset());
            active.update(&self.db).await.map_err(map_db_error)?;
        }
        if repaired {
            accumulator.record_imported(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                "已按本地文件修复制品存储路径",
            );
        }
        if changed {
            accumulator.record_imported(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                "已刷新制品 size/sha256",
            );
        } else {
            accumulator.record_skipped(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                "制品元数据已一致",
            );
        }
        if artifact.kind == ARTIFACT_KIND_CARGO_CRATE {
            self.ensure_crate_version_for_path(artifact, &path, &relative, &sha256, accumulator)
                .await?;
            self.sync_crate_version_storage_path(artifact, &path, &relative, accumulator)
                .await?;
        }
        Ok(())
    }

    /// 处理本地文件缺失的 artifact 记录。
    async fn remove_missing_artifact(
        &self,
        storage_root: &Path,
        artifact: &artifact::Model,
        relative: &str,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
    ) -> Result<(), AppError> {
        let _ = storage_root;
        if !remove_missing_records {
            accumulator.record_failed(
                relative.to_owned(),
                LocalScanFileType::MetadataRecord,
                "数据库记录对应文件不存在，且本地存储未找到可对齐文件",
            );
            return Ok(());
        }
        if accumulator.dry_run {
            accumulator.record_deleted(
                relative.to_owned(),
                LocalScanFileType::MetadataRecord,
                "预检: 本地文件不存在，将删除数据库制品记录",
            );
            return Ok(());
        }
        VersionEntity::delete_many()
            .filter(VersionColumn::StoragePath.eq(artifact.storage_path.as_str()))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        ArtifactEntity::delete_by_id(artifact.id)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        accumulator.record_deleted(
            relative.to_owned(),
            LocalScanFileType::MetadataRecord,
            "本地文件不存在，已删除数据库制品记录",
        );
        Ok(())
    }

    /// 按本地磁盘同步 crate_version 的存储信息。
    async fn sync_crate_version_storage_path(
        &self,
        artifact: &artifact::Model,
        path: &Path,
        relative: &str,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        if artifact.kind != ARTIFACT_KIND_CARGO_CRATE {
            return Ok(());
        }
        let (Some(package_name), Some(package_version)) = (
            artifact.package_name.as_deref(),
            artifact.package_version.as_deref(),
        ) else {
            return Ok(());
        };
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let Some(version) =
            find_crate_version(&self.db, &registry, package_name, package_version).await?
        else {
            return Ok(());
        };
        let size_bytes = file_size(path);
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let changed = version.storage_path != relative
            || version.file_name != file_name
            || version.size_bytes != size_bytes
            || !version.sha256.eq_ignore_ascii_case(&artifact.sha256);
        if !changed {
            return Ok(());
        }
        if !accumulator.dry_run {
            crate_version::ActiveModel {
                id: sea_orm::ActiveValue::Unchanged(version.id),
                storage_path: Set(relative.to_owned()),
                file_name: Set(file_name),
                size_bytes: Set(size_bytes),
                sha256: Set(artifact.sha256.clone()),
                updated_at: Set(Utc::now().fixed_offset()),
                ..Default::default()
            }
            .update(&self.db)
            .await
            .map_err(map_db_error)?;
        }
        accumulator.record_imported(
            relative.to_owned(),
            LocalScanFileType::MetadataRecord,
            1,
            "已按本地磁盘刷新 Cargo registry 版本记录",
        );
        Ok(())
    }

    /// 构建正式存储的本地文件索引。
    async fn build_local_file_index(
        &self,
        storage_root: &Path,
        dry_run: bool,
    ) -> Result<LocalFileIndex, AppError> {
        let mut files = Vec::new();
        for root in [
            storage_root.join("cargo"),
            storage_root.join("rustup").join("dist-cache"),
            storage_root.join("rustup").join("uploads"),
        ] {
            if root.is_dir() {
                collect_regular_files(&root, &mut files);
            }
        }
        files.retain(|path| is_indexable_file(path));
        files.sort();
        let digests = self.sha256.index_files_by_sha256(&files, !dry_run).await?;
        Ok(LocalFileIndex::from_digests(digests))
    }
    /// 对账 Cargo 正式存储。
    async fn reconcile_cargo_storage(
        &self,
        storage_root: &Path,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        let cargo_root = storage_root.join("cargo");
        if !cargo_root.is_dir() {
            return Ok(());
        }
        let mut files = Vec::new();
        collect_crate_files_recursive(&cargo_root, &mut files);
        files.sort();
        for file in files {
            accumulator.increment_scanned();
            let relative = match file.strip_prefix(storage_root) {
                Ok(value) => value.to_string_lossy().replace('\\', "/"),
                Err(_) => {
                    accumulator.record_failed(
                        to_slash_path(&file),
                        LocalScanFileType::CargoCrate,
                        "文件不在存储根目录内",
                    );
                    continue;
                }
            };
            if let Err(error) = self
                .reconcile_cargo_crate(&file, &relative, accumulator)
                .await
            {
                accumulator.record_failed(relative, LocalScanFileType::CargoCrate, error.message());
            }
        }
        Ok(())
    }

    /// 对账单条 Cargo crate 文件。
    async fn reconcile_cargo_crate(
        &self,
        file: &Path,
        relative: &str,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        let write_cache = !accumulator.dry_run;
        let sha256 = self.sha256.sha256(file, write_cache).await?;
        let size_bytes = file_size(file);
        let existing = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
            .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if let Some(artifact) = existing {
            let differs = artifact.size_bytes != size_bytes
                || artifact.storage_path != relative
                || !artifact.sha256.eq_ignore_ascii_case(&sha256);
            if differs && !accumulator.dry_run {
                artifact::ActiveModel {
                    id: sea_orm::ActiveValue::Unchanged(artifact.id),
                    storage_path: Set(relative.to_owned()),
                    size_bytes: Set(size_bytes),
                    sha256: Set(sha256.clone()),
                    updated_at: Set(Utc::now().fixed_offset()),
                    ..Default::default()
                }
                .update(&self.db)
                .await
                .map_err(map_db_error)?;
                accumulator.record_imported(
                    relative,
                    LocalScanFileType::CargoCrate,
                    1,
                    "已按本地磁盘刷新制品记录",
                );
            } else {
                accumulator.record_skipped(
                    relative,
                    LocalScanFileType::CargoCrate,
                    1,
                    "制品已按本地磁盘登记",
                );
            }
            self.ensure_crate_version_for_path(&artifact, file, relative, &sha256, accumulator)
                .await?;
            self.sync_crate_version_storage_path(&artifact, file, relative, accumulator)
                .await?;
            return Ok(());
        }
        let metadata = manifest::read_metadata(file)?;
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let source = crate::rebuild::infer_artifact_source(relative);
        let crate_name = CargoIndexPath::normalize_crate_name(&metadata.name);
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        if accumulator.dry_run {
            accumulator.record_imported(
                relative,
                LocalScanFileType::CargoCrate,
                1,
                "预检: 将补登记直接拷贝的 crate 文件",
            );
            return Ok(());
        }
        let now = Utc::now().fixed_offset();
        let inserted = artifact::ActiveModel {
            kind: Set(ARTIFACT_KIND_CARGO_CRATE),
            source: Set(source),
            package_name: Set(Some(crate_name.clone())),
            package_version: Set(Some(metadata.version.clone())),
            file_name: Set(file_name),
            storage_path: Set(relative.to_owned()),
            size_bytes: Set(size_bytes),
            sha256: Set(sha256.clone()),
            content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&self.db)
        .await
        .map_err(map_db_error)?;
        let existing =
            find_crate_version(&self.db, &registry, &crate_name, &metadata.version).await?;
        if existing.is_none() {
            version_active_model(
                &registry,
                &crate_name,
                &metadata,
                &inserted,
                &sha256,
                CRATE_VERSION_SOURCE_LOCAL_SCAN,
                now,
            )?
            .insert(&self.db)
            .await
            .map_err(map_db_error)?;
        }
        accumulator.record_imported(
            relative,
            LocalScanFileType::CargoCrate,
            1,
            "已补登记直接拷贝的 crate 文件",
        );
        Ok(())
    }

    /// 按已存在 artifact 补齐版本元数据。
    async fn ensure_crate_version_for_path(
        &self,
        artifact: &artifact::Model,
        file: &Path,
        relative: &str,
        sha256: &str,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        let metadata = match manifest::read_metadata(file) {
            Ok(value) => value,
            Err(error) => {
                accumulator.record_failed(
                    relative.to_owned(),
                    LocalScanFileType::CargoCrate,
                    error.message(),
                );
                return Ok(());
            }
        };
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let crate_name = CargoIndexPath::normalize_crate_name(&metadata.name);
        let existing =
            find_crate_version(&self.db, &registry, &crate_name, &metadata.version).await?;
        if existing.is_none() {
            if !accumulator.dry_run {
                version_active_model(
                    &registry,
                    &crate_name,
                    &metadata,
                    artifact,
                    sha256,
                    CRATE_VERSION_SOURCE_LOCAL_SCAN,
                    Utc::now().fixed_offset(),
                )?
                .insert(&self.db)
                .await
                .map_err(map_db_error)?;
            }
            accumulator.record_imported(
                relative.to_owned(),
                LocalScanFileType::CargoCrate,
                1,
                "已补齐 Cargo registry 版本元数据",
            );
        }
        Ok(())
    }
}

/// 导入结果。
#[derive(Debug, Clone)]
struct ImportOutcome {
    imported: i64,
    skipped: i64,
    message: String,
    registry_code: Option<String>,
}

/// 归档结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveOutcome {
    /// 原子移动成功。
    Moved,
    /// 复制后删除原文件。
    Copied,
}

/// 存储根目录绝对路径。
fn storage_root_path(storage: &LocalStorage) -> Result<PathBuf, AppError> {
    std::path::absolute(storage.root()).map_err(io_error)
}

/// 解析扫描根目录。
fn resolve_scan_root(request: &LocalScanRequest, default_root: &Path) -> Result<PathBuf, AppError> {
    match request.root_path.as_deref() {
        Some(value) if !value.trim().is_empty() => {
            std::path::absolute(Path::new(value.trim())).map_err(io_error)
        }
        _ => std::path::absolute(default_root).map_err(io_error),
    }
}

/// 创建收件箱目录结构。
fn create_inbox_directories(root: &Path) -> Result<(), AppError> {
    for child in [
        CARGO_CRATES_DIR,
        CARGO_BUNDLES_DIR,
        RUSTUP_FILES_DIR,
        RUSTUP_SNAPSHOTS_DIR,
        PROCESSED_DIR,
        FAILED_DIR,
    ] {
        std::fs::create_dir_all(root.join(child)).map_err(io_error)?;
    }
    Ok(())
}

/// 递归收集普通文件。
fn collect_regular_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_regular_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// 统计目录下 .crate 文件数量。
fn count_crate_files(root: &Path) -> i64 {
    let mut files = Vec::new();
    collect_crate_files_recursive(root, &mut files);
    files.len() as i64
}

/// 递归收集 .crate 文件。
fn collect_crate_files_recursive(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_crate_files_recursive(&path, out);
        } else if path.is_file()
            && path.extension().and_then(|value| value.to_str()) == Some("crate")
        {
            out.push(path);
        }
    }
}

/// 校验路径位于根目录内。
fn ensure_under_root(root: &Path, path: &Path) -> Result<(), AppError> {
    let root = std::path::absolute(root).map_err(io_error)?;
    let target = std::path::absolute(path).map_err(io_error)?;
    if target.starts_with(&root) {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::LocalScanPathEscape))
    }
}

/// 生成相对根目录的文本路径。
fn relative_text(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(value) => to_slash_path(value),
        Err(_) => to_slash_path(path),
    }
}

/// 把路径转换为斜杠分隔文本。
fn to_slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 文件修改时间毫秒。
fn modified_millis(path: &Path) -> Option<i64> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(duration.as_millis() as i64)
}

/// 文件字节数。
fn file_size(path: &Path) -> i64 {
    std::fs::metadata(path)
        .map(|value| value.len() as i64)
        .unwrap_or(0)
}

/// 计算文件 SHA-256。
fn file_digest(path: &Path) -> Result<String, AppError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_BUFFER_SIZE];
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 判断文件是否为收件箱期望的类型。
fn is_expected_inbox_file(file_type: LocalScanFileType, file: &Path) -> bool {
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match file_type {
        LocalScanFileType::CargoCrate => name.ends_with(".crate"),
        LocalScanFileType::CargoRepositoryBundle => name.ends_with(".zip"),
        LocalScanFileType::RustupRepositoryBundle => name.ends_with(".tar"),
        LocalScanFileType::RustupFile => RUSTUP_FILE_EXTENSIONS
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        LocalScanFileType::MetadataRecord => false,
    }
}

/// 归档收件箱文件。
fn archive_inbox_file(
    root: &Path,
    file: &Path,
    archive_dir: &str,
) -> Result<ArchiveOutcome, AppError> {
    let relative = relative_text(root, file);
    let day = Utc::now().format("%Y%m%d").to_string();
    let target = root.join(archive_dir).join(day).join(&relative);
    ensure_under_root(root, &target)?;
    let target = unique_archive_target(target)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    match std::fs::rename(file, &target) {
        Ok(()) => Ok(ArchiveOutcome::Moved),
        Err(_) => {
            std::fs::copy(file, &target).map_err(io_error)?;
            std::fs::remove_file(file).map_err(io_error)?;
            Ok(ArchiveOutcome::Copied)
        }
    }
}

/// 生成不冲突的归档目标路径。
fn unique_archive_target(target: PathBuf) -> Result<PathBuf, AppError> {
    if !target.exists() {
        return Ok(target);
    }
    let parent = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    let (stem, extension) = match name.rfind('.') {
        Some(index) if index > 0 => (name[..index].to_owned(), name[index..].to_owned()),
        _ => (name.clone(), String::new()),
    };
    for index in 1..=ARCHIVE_TARGET_RETRY {
        let candidate = parent.join(format!("{stem}-{index}{extension}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(AppError::new(ErrorCode::LocalScanArchiveTargetExhausted))
}

/// 规整单次扫描文件数上限。
fn normalize_max_files(value: i64) -> i64 {
    if value < 0 {
        -1
    } else if value == 0 {
        DEFAULT_MAX_FILES_PER_RUN
    } else {
        value
    }
}

/// 生成 ISO-8601 时长文本。
fn iso_duration(millis: u64) -> String {
    let seconds = millis / 1000;
    let remainder = millis % 1000;
    if remainder == 0 {
        format!("PT{seconds}S")
    } else {
        format!("PT{seconds}.{remainder:03}S")
    }
}

/// 规整任务请求。
fn normalize_task_request(
    request: Option<CreateLocalScanTaskRequest>,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let request = request.ok_or_else(|| {
        AppError::with_message(
            ErrorCode::LocalScanTaskRequestInvalid,
            "本地扫描任务请求不能为空",
        )
    })?;
    let root_path = request.root_path.as_deref().and_then(|value| {
        let trimmed = value.trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });
    Ok(CreateLocalScanTaskRequest {
        scan_type: request.scan_type,
        root_path,
        dry_run: Some(request.dry_run()),
    })
}

/// 构造任务标题。
fn build_task_title(scan_type: LocalScanType, dry_run: bool) -> String {
    if dry_run {
        format!("{}（预检）", scan_type.action())
    } else {
        scan_type.action().to_owned()
    }
}

/// 读取任务请求。
fn read_task_request(
    job: &rsp_infra::entity::job::Model,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))
}

/// 校验任务类型属于本地扫描。
fn require_local_scan_job(job: &rsp_infra::entity::job::Model) -> Result<(), AppError> {
    match JobType::from_code(job.job_type) {
        Ok(JobType::LocalImportScan | JobType::MetadataRebuild | JobType::StorageReconcile) => {
            Ok(())
        }
        _ => Err(AppError::new(ErrorCode::LocalScanTaskTypeInvalid)),
    }
}

/// 查询已存在的 crate 版本。
async fn find_crate_version(
    db: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    crate_version: &str,
) -> Result<Option<crate_version::Model>, AppError> {
    let exact = VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::CrateVersion.eq(crate_version))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if exact.is_some() {
        return Ok(exact);
    }
    let Ok(key) = uniqueness_key(crate_version) else {
        return Ok(None);
    };
    VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::SemverKey.eq(key))
        .one(db)
        .await
        .map_err(map_db_error)
}

/// 本地文件索引：按 SHA-256 与文件名建立倒排，避免逐条记录重复扫描全盘。
#[derive(Debug, Default)]
struct LocalFileIndex {
    by_sha256: HashMap<String, PathBuf>,
    by_file_name: HashMap<String, Vec<PathBuf>>,
}

impl LocalFileIndex {
    /// 由 `sha256 -> 路径` 映射反建文件名索引。
    fn from_digests(digests: HashMap<String, PathBuf>) -> Self {
        let mut by_file_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for file in digests.values() {
            if let Some(name) = file.file_name().and_then(|value| value.to_str()) {
                by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(file.clone());
            }
        }
        Self {
            by_sha256: digests,
            by_file_name,
        }
    }

    /// 按摘要查找文件。
    fn find_by_sha256(&self, sha256: &str) -> Option<&PathBuf> {
        let value = sha256.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        self.by_sha256.get(&value)
    }

    /// 按文件名查找候选文件。
    fn find_by_file_name(&self, file_name: &str) -> &[PathBuf] {
        self.by_file_name
            .get(file_name)
            .map(|value| value.as_slice())
            .unwrap_or(&[])
    }

    /// 仅在文件名唯一时返回该文件。
    fn find_unique_by_file_name(&self, file_name: &str, storage_root: &Path) -> Option<&PathBuf> {
        let mut candidates = self
            .find_by_file_name(file_name)
            .iter()
            .filter(|file| file.starts_with(storage_root));
        let first = candidates.next()?;
        if candidates.next().is_some() {
            None
        } else {
            Some(first)
        }
    }
}

/// 元数据条目展示路径。
fn metadata_record_path(artifact: &artifact::Model) -> String {
    format!("artifact/{}:{}", artifact.id, artifact.storage_path)
}

/// 是否参与本地文件索引：排除 rustup manifest 与 sha256 侧车文件。
fn is_indexable_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    !name.ends_with(".sha256") && !(name.starts_with("channel-rust-") && name.ends_with(".toml"))
}

/// 按 sha256 或文件名查找本地文件。
fn find_local_artifact_file(
    storage_root: &Path,
    artifact: &artifact::Model,
    index: Option<&LocalFileIndex>,
) -> Option<String> {
    if let Some(index) = index {
        if let Some(found) = index.find_by_sha256(&artifact.sha256) {
            return found
                .strip_prefix(storage_root)
                .ok()
                .map(|value| value.to_string_lossy().replace('\\', "/"));
        }
        return index
            .find_unique_by_file_name(&artifact.file_name, storage_root)
            .and_then(|found| found.strip_prefix(storage_root).ok())
            .map(|value| value.to_string_lossy().replace('\\', "/"));
    }
    let mut files = Vec::new();
    collect_regular_files(storage_root, &mut files);
    let mut name_match: Option<String> = None;
    let mut name_matches = 0_usize;
    for file in files {
        let Ok(relative) = file.strip_prefix(storage_root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if file_digest(&file)
            .map(|digest| digest.eq_ignore_ascii_case(&artifact.sha256))
            .unwrap_or(false)
        {
            return Some(relative);
        }
        if file
            .file_name()
            .and_then(|value| value.to_str())
            .map(|value| value == artifact.file_name)
            .unwrap_or(false)
        {
            name_matches += 1;
            name_match = Some(relative);
        }
    }
    if name_matches == 1 { name_match } else { None }
}
/// 构造版本 ActiveModel。
fn version_active_model(
    registry: &str,
    crate_name: &str,
    metadata: &CrateMetadata,
    artifact: &artifact::Model,
    sha256: &str,
    source: i32,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<crate_version::ActiveModel, AppError> {
    let display_name = CargoIndexPath::normalize_crate_display_name(&metadata.name)?;
    let semver_key = uniqueness_key(&metadata.version)?;
    Ok(crate_version::ActiveModel {
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(display_name)),
        crate_version: Set(metadata.version.clone()),
        semver_key: Set(Some(semver_key)),
        dependencies_json: Set(default_text(&metadata.dependencies_json, "[]")),
        features_json: Set(default_text(&metadata.features_json, "{}")),
        features2_json: Set(metadata.features2_json.clone()),
        links: Set(metadata.links.clone()),
        rust_version: Set(metadata.rust_version.clone()),
        description: Set(normalize_optional(metadata.description.as_deref())),
        yanked: Set(false),
        size_bytes: Set(artifact.size_bytes),
        sha256: Set(sha256.to_owned()),
        file_name: Set(artifact.file_name.clone()),
        storage_path: Set(artifact.storage_path.clone()),
        source: Set(source),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
}

/// 空文本回退默认值。
fn default_text(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

/// 空白可选文本转 None。
fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 安全错误文案。
fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        "本地扫描失败".to_owned()
    } else {
        message.to_owned()
    }
}

/// JSON 序列化错误。
fn json_error(error: serde_json::Error) -> AppError {
    AppError::new(ErrorCode::LocalScanJobJsonInvalid).with_source(error)
}

/// IO 错误。
fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "本地扫描文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 阻塞任务错误。
fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 数据库错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 事务错误。
fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_type_codes_are_stable() {
        assert_eq!(LocalScanType::ImportInbox.code(), 1);
        assert_eq!(LocalScanType::RebuildMetadata.code(), 2);
        assert_eq!(LocalScanType::StorageReconcile.code(), 3);
    }

    #[test]
    fn item_and_file_type_codes_are_stable() {
        assert_eq!(LocalScanItemStatus::Imported.code(), 1);
        assert_eq!(LocalScanItemStatus::Deleted.code(), 6);
        assert_eq!(LocalScanFileType::CargoCrate.code(), 1);
        assert_eq!(LocalScanFileType::MetadataRecord.code(), 5);
    }

    #[test]
    fn max_files_per_run_normalizes_zero_and_negative() {
        assert_eq!(normalize_max_files(-1), -1);
        assert_eq!(normalize_max_files(0), DEFAULT_MAX_FILES_PER_RUN);
        assert_eq!(normalize_max_files(10), 10);
    }

    #[test]
    fn iso_duration_renders_seconds() {
        assert_eq!(iso_duration(3_600_000), "PT3600S");
        assert_eq!(iso_duration(1_500), "PT1.500S");
    }

    #[test]
    fn inbox_file_suffix_matching() {
        assert!(is_expected_inbox_file(
            LocalScanFileType::CargoCrate,
            Path::new("a.crate")
        ));
        assert!(!is_expected_inbox_file(
            LocalScanFileType::CargoCrate,
            Path::new("a.zip")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::CargoRepositoryBundle,
            Path::new("a.zip")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::RustupFile,
            Path::new("rust-1.80.tar.xz")
        ));
        assert!(!is_expected_inbox_file(
            LocalScanFileType::MetadataRecord,
            Path::new("a.crate")
        ));
    }

    #[test]
    fn dry_run_defaults_to_true() {
        let request = LocalScanRequest {
            root_path: None,
            dry_run: None,
        };
        assert!(request.dry_run());
        let request = LocalScanRequest {
            root_path: None,
            dry_run: Some(false),
        };
        assert!(!request.dry_run());
    }

    #[test]
    fn task_title_marks_dry_run() {
        assert_eq!(
            build_task_title(LocalScanType::ImportInbox, true),
            "本地导入目录扫描（预检）"
        );
        assert_eq!(
            build_task_title(LocalScanType::StorageReconcile, false),
            "手动对齐 Cargo/rustup 存储"
        );
    }

    #[test]
    fn accumulator_keeps_first_items_and_counts_total() {
        let mut accumulator = LocalScanAccumulator::new(LocalScanType::ImportInbox, "/tmp", false);
        for index in 0..(MAX_ITEMS + 5) {
            accumulator.record_skipped(
                format!("file-{index}"),
                LocalScanFileType::CargoCrate,
                1,
                "skipped",
            );
        }
        let response = accumulator.finish();
        assert_eq!(response.items.len(), MAX_ITEMS);
        assert_eq!(response.total_items, (MAX_ITEMS + 5) as i64);
        assert!(response.items_truncated);
        assert_eq!(response.skipped, (MAX_ITEMS + 5) as i64);
    }

    #[test]
    fn unique_archive_target_appends_index() {
        let dir = std::env::temp_dir().join(format!("rsp-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let target = dir.join("a.crate");
        std::fs::write(&target, b"x").expect("write");
        let next = unique_archive_target(target.clone()).expect("next");
        assert_eq!(next, dir.join("a-1.crate"));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn ensure_under_root_rejects_escape() {
        let dir = std::env::temp_dir();
        assert!(ensure_under_root(&dir, &dir.join("child")).is_ok());
        assert!(ensure_under_root(&dir, Path::new("/")).is_err());
    }
}
