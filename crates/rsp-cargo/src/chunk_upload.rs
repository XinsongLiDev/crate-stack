//! 分片上传：会话清单、分片落盘与仓库离线包导入编排。
//!
//!
//! - 会话清单落在 `tmp/chunk-upload/{uploadId}/manifest.json`，分片落在同目录 `chunks/{index}.part`；
//! - 分片大小必须与会话声明的切片大小一致，最后一片按剩余字节数计算；
//! - 全部上传完成后创建 `IMPORT` 任务，后台合并分片、校验大小与 SHA-256 后调用 Cargo 仓库包导入；
//! - 过期会话由服务端定时清理，默认 24 小时未活动即删除。
//!
//! 所有文件读写都是阻塞调用，统一在 `tokio::task::spawn_blocking` 中执行。

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use rsp_common::{AppError, ErrorCode};
use rsp_config::{CargoImportConfig, ChunkUploadConfig};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

use crate::import::{CargoRepositoryImportService, RepositoryImportResult};

/// 默认分片大小，64 MiB。
pub const DEFAULT_CHUNK_SIZE: u64 = 64 * 1024 * 1024;
/// 最小分片大小，1 MiB。
pub const MIN_CHUNK_SIZE: u64 = 1024 * 1024;
/// 最大分片大小，512 MiB。
pub const MAX_CHUNK_SIZE: u64 = 512 * 1024 * 1024;
/// 单次上传最大总大小，256 GiB。
pub const MAX_UPLOAD_SIZE: u64 = 256 * 1024 * 1024 * 1024;
/// 分片上传会话根目录（相对存储根）。
pub const CHUNK_UPLOAD_ROOT: &str = "tmp/chunk-upload";
/// 仓库级离线包上传类型。
pub const REPOSITORY_BUNDLE_UPLOAD_TYPE: i32 = 5;

/// 会话清单文件名。
const MANIFEST_FILE: &str = "manifest.json";
/// 分片子目录名。
const CHUNKS_DIR: &str = "chunks";
/// 合并后的离线包文件名。
const MERGED_FILE: &str = "bundle.zip";
/// 摘要计算缓冲区，1 MiB。
const DIGEST_BUFFER_SIZE: usize = 1024 * 1024;

/// 进程内正在完成的会话集合，防止同一会话并发提交。
fn completing_uploads() -> &'static Mutex<HashSet<String>> {
    static COMPLETING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    COMPLETING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 创建分片上传会话请求。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChunkUploadRequest {
    /// 上传类型，当前仅支持 5（仓库级离线包）。
    pub upload_type: Option<i32>,
    /// 原始文件名。
    pub file_name: Option<String>,
    /// 文件总字节数。
    pub total_size: Option<u64>,
    /// 期望的整包 SHA-256，可选。
    pub sha256: Option<String>,
    /// 分片大小，缺省 64 MiB。
    pub chunk_size: Option<u64>,
    /// rustup 工具链，仓库级离线包场景为空。
    pub toolchain: Option<String>,
    /// rustup 目标平台，仓库级离线包场景为空。
    pub target: Option<String>,
    /// 仓库类型，仓库级离线包必须指定。
    pub repository_kind: Option<i32>,
    /// registry 编码，可选。
    pub registry_code: Option<String>,
    /// rustup 版本选择，仓库级离线包场景为空。
    pub selection: Option<serde_json::Value>,
}

/// 分片上传会话清单，持久化为 `manifest.json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkUploadSessionManifest {
    /// 会话 ID。
    pub upload_id: String,
    /// 上传类型。
    pub upload_type: i32,
    /// 原始文件名。
    pub file_name: String,
    /// 文件总字节数。
    pub total_size: u64,
    /// 期望的整包 SHA-256。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// 分片大小。
    pub chunk_size: u64,
    /// 分片总数。
    pub total_chunks: i32,
    /// rustup 工具链。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolchain: Option<String>,
    /// rustup 目标平台。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 仓库类型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_kind: Option<i32>,
    /// registry 编码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_code: Option<String>,
    /// rustup 版本选择。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<serde_json::Value>,
    /// 已上传分片索引（升序去重）。
    ///
    /// 分片写入走「临时文件 + rename」，rename 成功即代表该分片已完整落盘，
    /// 因此这里记录的就是权威进度，查询与完成校验都不必再逐分片 stat，
    /// 避免 N 个分片带来 O(N²) 次文件系统调用。
    ///
    /// `None` 表示清单由旧版本写入、尚未跟踪进度，读取时会一次性扫描目录重建。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploaded_chunks: Option<Vec<i32>>,
    /// 是否已完成合并与导入。
    pub completed: bool,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 最近活动时间。
    pub updated_at: DateTime<Utc>,
}

/// 分片上传会话视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChunkUploadSessionResponse {
    /// 会话 ID。
    pub upload_id: String,
    /// 上传类型。
    pub upload_type: i32,
    /// 原始文件名。
    pub file_name: String,
    /// 文件总字节数。
    pub total_size: u64,
    /// 期望的整包 SHA-256。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// 分片大小。
    pub chunk_size: u64,
    /// 分片总数。
    pub total_chunks: i32,
    /// 已上传分片索引。
    pub uploaded_chunks: Vec<i32>,
    /// 已上传字节数。
    pub uploaded_bytes: u64,
    /// 是否已完成。
    pub completed: bool,
}

/// 分片上传结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChunkUploadPartResponse {
    /// 会话 ID。
    pub upload_id: String,
    /// 本次上传的分片索引。
    pub chunk_index: i32,
    /// 本次分片字节数。
    pub chunk_size: u64,
    /// 已上传分片数量。
    pub uploaded_chunks: i32,
    /// 分片总数。
    pub total_chunks: i32,
}

/// 完成分片上传后的响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteChunkUploadResponse {
    /// 会话 ID。
    pub upload_id: String,
    /// 上传类型。
    pub upload_type: i32,
    /// 单制品上传结果，当前恒为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<serde_json::Value>,
    /// 单制品导入结果，当前恒为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_result: Option<serde_json::Value>,
    /// rustup 快照导入结果，当前恒为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rustup_snapshot_import_result: Option<serde_json::Value>,
    /// 仓库级离线包导入结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_import_result: Option<RepositoryImportResult>,
}

/// 分片上传服务。
#[derive(Debug, Clone)]
pub struct ChunkUploadService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: ChunkUploadConfig,
    import: CargoImportConfig,
    queue: Option<std::sync::Arc<JobQueue>>,
}

impl ChunkUploadService {
    /// 构造分片上传服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        config: ChunkUploadConfig,
        import: CargoImportConfig,
    ) -> Self {
        Self {
            db,
            storage,
            config,
            import,
            queue: None,
        }
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 会话空闲过期时间。
    pub fn session_ttl(&self) -> Duration {
        Duration::from_millis(self.config.session_ttl_ms)
    }

    /// 会话缺省分片大小；请求未显式指定时使用。
    pub fn default_chunk_size(&self) -> u64 {
        self.config.default_chunk_size
    }

    /// 创建或复用分片上传会话。
    pub async fn create_session(
        &self,
        request: CreateChunkUploadRequest,
    ) -> Result<ChunkUploadSessionResponse, AppError> {
        let upload_type = request
            .upload_type
            .ok_or_else(|| AppError::new(ErrorCode::ChunkUploadTypeMissing))?;
        if upload_type != REPOSITORY_BUNDLE_UPLOAD_TYPE {
            return Err(AppError::with_message(
                ErrorCode::ChunkUploadTypeInvalid,
                "分片上传类型不支持",
            ));
        }
        let file_name = normalize_file_name(request.file_name.as_deref())?;
        let total_size = match request.total_size {
            Some(value) if value > 0 && value <= MAX_UPLOAD_SIZE => value,
            _ => return Err(AppError::new(ErrorCode::ChunkUploadSizeInvalid)),
        };
        let chunk_size = request.chunk_size.unwrap_or(self.config.default_chunk_size);
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(AppError::with_message(
                ErrorCode::ChunkSizeInvalid,
                "分片大小超出允许范围",
            ));
        }
        let total_chunks = total_size.div_ceil(chunk_size);
        if total_chunks > i32::MAX as u64 {
            return Err(AppError::new(ErrorCode::ChunkCountInvalid));
        }
        let sha256 = normalize_sha256(request.sha256.as_deref())?;
        let repository_kind = normalize_repository_kind(request.repository_kind)?;
        let registry_code = normalize_registry_code(request.registry_code.as_deref())?;
        let upload_id = build_upload_id(
            upload_type,
            &file_name,
            total_size,
            chunk_size,
            sha256.as_deref(),
            repository_kind,
            registry_code.as_deref(),
        );
        let now = Utc::now();
        let manifest = ChunkUploadSessionManifest {
            upload_id,
            upload_type,
            file_name,
            total_size,
            sha256,
            chunk_size,
            total_chunks: total_chunks as i32,
            toolchain: normalize_optional(request.toolchain.as_deref()),
            target: normalize_optional(request.target.as_deref()),
            repository_kind: Some(repository_kind),
            registry_code,
            selection: request.selection,
            uploaded_chunks: Some(Vec::new()),
            completed: false,
            created_at: now,
            updated_at: now,
        };
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || {
            let manifest = create_or_reuse_session(&storage, manifest)?;
            let manifest = ensure_progress_tracked(&storage, manifest)?;
            to_response(&manifest)
        })
        .await
        .map_err(join_error)?
    }

    /// 查询会话状态。
    pub async fn get_session(
        &self,
        upload_id: &str,
    ) -> Result<ChunkUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let manifest = read_manifest(&storage, &upload_id)?;
            let manifest = ensure_progress_tracked(&storage, manifest)?;
            to_response(&manifest)
        })
        .await
        .map_err(join_error)?
    }

    /// 为某个分片准备落盘路径：`chunks/{index}.part.tmp-{uuid}`。
    ///
    /// 路由层把 multipart 字段直接流式写到这里，随后 `upload_chunk` 在同一目录内
    /// rename 成最终文件名，全程只写一遍字节；中途失败留下的临时文件随会话 TTL 一起清理。
    pub fn chunk_staging_path(
        &self,
        upload_id: &str,
        chunk_index: i32,
    ) -> Result<PathBuf, AppError> {
        validate_upload_id(upload_id)?;
        if chunk_index < 0 {
            return Err(AppError::new(ErrorCode::ChunkIndexInvalid));
        }
        let path = chunk_path(&self.storage, upload_id, chunk_index)?
            .with_extension(format!("part.tmp-{}", uuid::Uuid::new_v4()));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
        }
        Ok(path)
    }

    /// 上传单个分片，落盘完成后源文件即被删除。
    ///
    /// `source` 通常是路由层刚流式写好的 multipart 临时文件：这里直接把该文件
    /// 移动到 `chunks/{index}.part`，不再拷贝一次，避免每个分片写两倍字节。
    pub async fn upload_chunk(
        &self,
        upload_id: &str,
        chunk_index: i32,
        source: std::path::PathBuf,
    ) -> Result<ChunkUploadPartResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let result = store_chunk(&storage, &upload_id, chunk_index, &source);
            // 临时文件无论成功与否都不再保留。
            let _ = fs::remove_file(&source);
            result
        })
        .await
        .map_err(join_error)?
    }

    /// 提交完成请求，创建后台导入任务。
    pub async fn complete(&self, upload_id: &str) -> Result<JobView, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        let manifest = tokio::task::spawn_blocking(move || {
            let manifest = read_manifest(&storage, &upload_id_owned)?;
            ensure_not_completed(&manifest)?;
            let manifest = ensure_progress_tracked(&storage, manifest)?;
            ensure_all_chunks_uploaded(&manifest)?;
            touch_activity(&storage, manifest)
        })
        .await
        .map_err(join_error)??;

        {
            let mut completing = lock_completing();
            if !completing.insert(manifest.upload_id.clone()) {
                return Err(AppError::with_message(
                    ErrorCode::ChunkUploadCompleted,
                    "分片上传正在完成，请查询任务状态",
                ));
            }
        }

        let lifecycle = JobLifecycle::new(self.db.clone());
        let request_json = json!({ "uploadId": manifest.upload_id }).to_string();
        let title = format!("导入仓库离线包 {}", manifest.file_name);
        let job = match lifecycle
            .create(JobType::Import, &title, Some(&request_json))
            .await
        {
            Ok(job) => job,
            Err(error) => {
                remove_completing(&manifest.upload_id);
                tracing::error!(%error, "创建仓库导入任务失败");
                return Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "提交仓库导入任务失败，请重试",
                ));
            }
        };

        self.dispatch(job.id, manifest.upload_id.clone()).await;
        Ok(JobView::from_model(&job))
    }

    /// 提交后台导入任务：优先投递到任务队列，队列不可用时回退直接 spawn。
    async fn dispatch(&self, job_id: i64, upload_id: String) {
        if let Some(queue) = self.queue.as_ref()
            && queue.submit(JobTask::new(job_id, JobType::Import)).is_ok()
        {
            return;
        }
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    service.run_complete(job_id, upload_id).await;
                });
            }
            Err(error) => {
                tracing::error!(%error, job_id, "后台导入任务无法提交");
                remove_completing(&upload_id);
                if let Err(failure) = JobLifecycle::new(self.db.clone())
                    .mark_pending_failed(job_id, "提交仓库导入任务失败，请重试")
                    .await
                {
                    tracing::error!(%failure, job_id, "标记任务失败状态失败");
                }
            }
        }
    }

    /// 队列入口：从任务请求反查 uploadId 后执行导入。
    pub async fn run_queued_job(&self, job_id: i64) {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let Ok(job) = lifecycle.require_job(job_id).await else {
            return;
        };
        let upload_id = job
            .request_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|value| {
                value
                    .get("uploadId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            });
        let Some(upload_id) = upload_id else {
            let _ = lifecycle
                .mark_pending_failed(job_id, "仓库导入任务缺少 uploadId")
                .await;
            return;
        };
        self.run_complete(job_id, upload_id).await;
    }

    /// 后台执行仓库离线包导入。
    pub async fn run_complete(&self, job_id: i64, upload_id: String) {
        let result = self.run_complete_inner(job_id, &upload_id).await;
        remove_completing(&upload_id);
        if let Err(error) = result {
            tracing::error!(%error, job_id, "仓库离线包导入失败");
            let lifecycle = JobLifecycle::new(self.db.clone());
            let message = safe_message(&error);
            if let Err(failure) = lifecycle.mark_failed(job_id, &message, None).await {
                tracing::error!(%failure, job_id, "标记任务失败状态失败");
            }
        }
    }

    async fn run_complete_inner(&self, job_id: i64, upload_id: &str) -> Result<(), AppError> {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let job = lifecycle.require_job(job_id).await?;
        if job.status != JobStatus::Pending.code() {
            return Ok(());
        }
        if !lifecycle.mark_running(job_id, 5).await? {
            return Ok(());
        }
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        let manifest =
            tokio::task::spawn_blocking(move || read_manifest(&storage, &upload_id_owned))
                .await
                .map_err(join_error)??;
        if manifest.completed {
            lifecycle.mark_success(job_id, None).await?;
            return Ok(());
        }
        if manifest.upload_type != REPOSITORY_BUNDLE_UPLOAD_TYPE {
            return Err(AppError::with_message(
                ErrorCode::ChunkUploadTypeInvalid,
                "仅支持仓库级离线包上传",
            ));
        }
        lifecycle.update_progress(job_id, 10).await?;
        let response = self.complete_repository_bundle(job_id, manifest).await?;
        let result_json = serde_json::to_string(&response).map_err(json_error)?;
        lifecycle.mark_success(job_id, Some(&result_json)).await?;
        Ok(())
    }

    /// 合并分片、校验摘要并导入仓库离线包。
    async fn complete_repository_bundle(
        &self,
        job_id: i64,
        manifest: ChunkUploadSessionManifest,
    ) -> Result<CompleteChunkUploadResponse, AppError> {
        let storage = self.storage.clone();
        let merge_manifest = manifest.clone();
        let merged = tokio::task::spawn_blocking(move || merge_chunks(&storage, &merge_manifest))
            .await
            .map_err(join_error)?;

        let merged = match merged {
            Ok(path) => path,
            Err(error) => {
                let storage = self.storage.clone();
                let upload_id = manifest.upload_id.clone();
                let _ =
                    tokio::task::spawn_blocking(move || cleanup_chunks(&storage, &upload_id)).await;
                return Err(error);
            }
        };

        let lifecycle = JobLifecycle::new(self.db.clone());
        if let Err(error) = lifecycle.update_progress(job_id, 20).await {
            tracing::warn!(%error, job_id, "更新仓库导入进度失败");
        }
        let import = CargoRepositoryImportService::new(
            self.db.clone(),
            self.storage.clone(),
            self.import.clone(),
        )
        .with_progress(Some(import_progress_reporter(self.db.clone(), job_id)));
        let registry_code = manifest.registry_code.clone().unwrap_or_default();
        let import_result = import
            .import_bundle_from_path(merged.clone(), &registry_code)
            .await;

        let storage = self.storage.clone();
        let upload_id = manifest.upload_id.clone();
        let merged_for_cleanup = merged.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = fs::remove_file(&merged_for_cleanup);
            cleanup_chunks(&storage, &upload_id)
        })
        .await;

        let response = import_result?;
        let storage = self.storage.clone();
        let mut completed = manifest.clone();
        completed.completed = true;
        completed.updated_at = Utc::now();
        tokio::task::spawn_blocking(move || write_manifest(&storage, &completed))
            .await
            .map_err(join_error)??;

        Ok(CompleteChunkUploadResponse {
            upload_id: manifest.upload_id,
            upload_type: manifest.upload_type,
            artifact: None,
            import_result: None,
            rustup_snapshot_import_result: None,
            repository_import_result: Some(RepositoryImportResult::from_cargo(response)),
        })
    }

    /// 清理过期会话，返回删除的会话数量。
    pub async fn cleanup_expired_sessions(&self) -> Result<usize, AppError> {
        let storage = self.storage.clone();
        let ttl = self.session_ttl();
        tokio::task::spawn_blocking(move || cleanup_expired(&storage, ttl))
            .await
            .map_err(join_error)?
    }
}

/// 构造导入进度上报闭包：把「已完成条目数 / 总条目数」映射到任务进度 20..=95。
///
/// 导入本身是同步阻塞调用，回调里只做一次 `try_current().spawn`，
/// 并用 `AtomicI32` 按 3% 节流，避免大包频繁写库。
pub(crate) fn import_progress_reporter(
    db: DatabaseConnection,
    job_id: i64,
) -> crate::import::ImportProgressFn {
    let last = Arc::new(AtomicI32::new(20));
    Arc::new(move |completed: i64, total: i64| {
        if total <= 0 {
            return;
        }
        let ratio = (completed as f64 / total as f64).clamp(0.0, 1.0);
        let progress = 20 + (ratio * 75.0) as i32;
        let previous = last.load(Ordering::Relaxed);
        if progress < previous + 3 {
            return;
        }
        last.store(progress, Ordering::Relaxed);
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let db = db.clone();
        handle.spawn(async move {
            let lifecycle = JobLifecycle::new(db);
            if let Err(error) = lifecycle.update_progress(job_id, progress).await {
                tracing::warn!(%error, job_id, "更新仓库导入进度失败");
            }
        });
    })
}

/// 清单写入锁：并发分片会同时读写同一份 manifest.json。
///
/// 用全局锁而非按会话加锁：临界区只是「读 JSON + 插入索引 + 原子 rename」，
/// 微秒级，且分片拷贝与摘要计算都在锁外，不会互相拖慢。
fn lock_manifest() -> std::sync::MutexGuard<'static, ()> {
    static MANIFEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    MANIFEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn lock_completing() -> std::sync::MutexGuard<'static, HashSet<String>> {
    match completing_uploads().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn remove_completing(upload_id: &str) {
    lock_completing().remove(upload_id);
}

/// 校验会话 ID 只包含安全字符。
fn validate_upload_id(upload_id: &str) -> Result<(), AppError> {
    if upload_id.is_empty()
        || !upload_id
            .chars()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-'))
    {
        return Err(AppError::new(ErrorCode::ChunkUploadIdInvalid));
    }
    Ok(())
}

fn normalize_file_name(value: Option<&str>) -> Result<String, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Err(AppError::new(ErrorCode::ChunkUploadFilenameMissing));
    }
    let name = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err(AppError::new(ErrorCode::ChunkUploadFilenameMissing));
    }
    Ok(name.to_owned())
}

fn normalize_sha256(value: Option<&str>) -> Result<Option<String>, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Ok(None);
    }
    let lowered = raw.to_ascii_lowercase();
    if lowered.len() != 64 || !lowered.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AppError::new(ErrorCode::ChunkUploadSha256Invalid));
    }
    Ok(Some(lowered))
}

fn normalize_repository_kind(value: Option<i32>) -> Result<i32, AppError> {
    let kind = value.ok_or_else(|| AppError::new(ErrorCode::ChunkUploadRepositoryKindMissing))?;
    if !matches!(kind, 1 | 2) {
        return Err(AppError::new(ErrorCode::ChunkUploadRepositoryKindInvalid));
    }
    Ok(kind)
}

fn normalize_registry_code(value: Option<&str>) -> Result<Option<String>, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Ok(None);
    }
    let lowered = raw.to_ascii_lowercase();
    if lowered.len() > 64
        || !lowered.chars().all(|value| {
            value.is_ascii_lowercase() || value.is_ascii_digit() || matches!(value, '_' | '-')
        })
    {
        return Err(AppError::new(ErrorCode::ChunkUploadRegistryInvalid));
    }
    Ok(Some(lowered))
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 由请求参数生成确定性会话 ID。
#[allow(clippy::too_many_arguments)]
fn build_upload_id(
    upload_type: i32,
    file_name: &str,
    total_size: u64,
    chunk_size: u64,
    sha256: Option<&str>,
    repository_kind: i32,
    registry_code: Option<&str>,
) -> String {
    let sanitized: String = file_name
        .chars()
        .map(|value| {
            if value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-') {
                value
            } else {
                '_'
            }
        })
        .collect();
    let registry_key = registry_code.unwrap_or_default();
    let key = match sha256 {
        Some(digest) => format!("{upload_type}|{repository_kind}|{registry_key}|{digest}"),
        None => format!(
            "{upload_type}|{repository_kind}|{registry_key}|{file_name}|{total_size}|{chunk_size}"
        ),
    };
    // 用 SHA-256 派生确定性后缀，等价于 nameUUIDFromBytes 的用途（仅需同请求同 ID）。
    let generated = hex::encode(Sha256::digest(key.as_bytes()));
    let suffix = if sha256.is_some() {
        generated[..16].to_owned()
    } else {
        generated
    };
    format!("{upload_type}-{total_size}-{sanitized}-{suffix}")
}

/// 单分片期望字节数。
fn expected_chunk_size(manifest: &ChunkUploadSessionManifest, index: i32) -> u64 {
    let offset = u64::from(index as u32) * manifest.chunk_size;
    manifest.chunk_size.min(manifest.total_size - offset)
}

fn session_dir(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    storage.resolve(&Path::new(CHUNK_UPLOAD_ROOT).join(upload_id))
}

fn manifest_path(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?.join(MANIFEST_FILE))
}

fn chunk_path(storage: &LocalStorage, upload_id: &str, index: i32) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?
        .join(CHUNKS_DIR)
        .join(format!("{index}.part")))
}

fn create_or_reuse_session(
    storage: &LocalStorage,
    manifest: ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionManifest, AppError> {
    let path = manifest_path(storage, &manifest.upload_id)?;
    if path.is_file() {
        let existing = read_manifest(storage, &manifest.upload_id)?;
        validate_compatible_request(&existing, &manifest)?;
        if existing.completed {
            cleanup_session(storage, &manifest.upload_id)?;
            write_manifest(storage, &manifest)?;
            return Ok(manifest);
        }
        return Ok(existing);
    }
    write_manifest(storage, &manifest)?;
    Ok(manifest)
}

fn validate_compatible_request(
    existing: &ChunkUploadSessionManifest,
    incoming: &ChunkUploadSessionManifest,
) -> Result<(), AppError> {
    let same_sha = match (&existing.sha256, &incoming.sha256) {
        (None, None) => true,
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        _ => false,
    };
    let compatible = existing.upload_type == incoming.upload_type
        && existing.repository_kind == incoming.repository_kind
        && existing.registry_code == incoming.registry_code
        && existing.selection == incoming.selection
        && existing.file_name == incoming.file_name
        && existing.total_size == incoming.total_size
        && existing.chunk_size == incoming.chunk_size
        && same_sha;
    if !compatible {
        return Err(AppError::new(ErrorCode::ChunkUploadSessionConflict));
    }
    Ok(())
}

fn read_manifest(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<ChunkUploadSessionManifest, AppError> {
    validate_upload_id(upload_id)?;
    let path = manifest_path(storage, upload_id)?;
    if !path.is_file() {
        return Err(AppError::new(ErrorCode::ChunkUploadNotFound));
    }
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    serde_json::from_slice(&bytes).map_err(|error| {
        tracing::error!(%error, upload_id, "分片上传会话清单无法解析");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })
}

fn write_manifest(
    storage: &LocalStorage,
    manifest: &ChunkUploadSessionManifest,
) -> Result<(), AppError> {
    let path = manifest_path(storage, &manifest.upload_id)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    }
    let payload = serde_json::to_vec(manifest).map_err(json_error)?;
    let temp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4()));
    let result = fs::write(&temp, &payload)
        .and_then(|()| fs::rename(&temp, &path))
        .map_err(|error| io_error(&path, error));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn touch_activity(
    storage: &LocalStorage,
    mut manifest: ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionManifest, AppError> {
    manifest.updated_at = Utc::now();
    write_manifest(storage, &manifest)?;
    Ok(manifest)
}

fn ensure_not_completed(manifest: &ChunkUploadSessionManifest) -> Result<(), AppError> {
    if manifest.completed {
        return Err(AppError::with_message(
            ErrorCode::ChunkUploadCompleted,
            "分片上传已完成",
        ));
    }
    Ok(())
}

/// 已上传分片索引，直接取清单记录（写入时已保证 rename 成功即完整）。
fn uploaded_chunks(manifest: &ChunkUploadSessionManifest) -> Vec<i32> {
    manifest.uploaded_chunks.clone().unwrap_or_default()
}

/// 把分片索引并入清单的有序集合。
fn mark_uploaded(manifest: &mut ChunkUploadSessionManifest, chunk_index: i32) {
    let uploaded = manifest.uploaded_chunks.get_or_insert_with(Vec::new);
    if let Err(position) = uploaded.binary_search(&chunk_index) {
        uploaded.insert(position, chunk_index);
    }
}

/// 旧版清单没有进度记录时，按分片目录扫描一次并回写。
fn ensure_progress_tracked(
    storage: &LocalStorage,
    mut manifest: ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionManifest, AppError> {
    if manifest.uploaded_chunks.is_some() {
        return Ok(manifest);
    }
    manifest.uploaded_chunks = Some(scan_uploaded_chunks(storage, &manifest)?);
    write_manifest(storage, &manifest)?;
    Ok(manifest)
}

/// 逐分片 stat 重建进度，仅用于兼容旧清单。
fn scan_uploaded_chunks(
    storage: &LocalStorage,
    manifest: &ChunkUploadSessionManifest,
) -> Result<Vec<i32>, AppError> {
    let mut uploaded = Vec::new();
    for index in 0..manifest.total_chunks {
        let path = chunk_path(storage, &manifest.upload_id, index)?;
        let expected = expected_chunk_size(manifest, index);
        if let Ok(metadata) = fs::metadata(&path)
            && metadata.is_file()
            && metadata.len() == expected
        {
            uploaded.push(index);
        }
    }
    Ok(uploaded)
}

fn ensure_all_chunks_uploaded(manifest: &ChunkUploadSessionManifest) -> Result<(), AppError> {
    if uploaded_chunks(manifest).len() != manifest.total_chunks as usize {
        return Err(AppError::with_message(
            ErrorCode::ChunkUploadIncomplete,
            "分片未全部上传",
        ));
    }
    Ok(())
}

fn to_response(
    manifest: &ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionResponse, AppError> {
    let uploaded_chunks = uploaded_chunks(manifest);
    let uploaded_bytes = uploaded_chunks
        .iter()
        .map(|index| expected_chunk_size(manifest, *index))
        .sum();
    Ok(ChunkUploadSessionResponse {
        upload_id: manifest.upload_id.clone(),
        upload_type: manifest.upload_type,
        file_name: manifest.file_name.clone(),
        total_size: manifest.total_size,
        sha256: manifest.sha256.clone(),
        chunk_size: manifest.chunk_size,
        total_chunks: manifest.total_chunks,
        uploaded_chunks,
        uploaded_bytes,
        completed: manifest.completed,
    })
}

fn store_chunk(
    storage: &LocalStorage,
    upload_id: &str,
    chunk_index: i32,
    source: &std::path::Path,
) -> Result<ChunkUploadPartResponse, AppError> {
    let manifest = read_manifest(storage, upload_id)?;
    ensure_not_completed(&manifest)?;
    if chunk_index < 0 || chunk_index >= manifest.total_chunks {
        return Err(AppError::new(ErrorCode::ChunkIndexInvalid));
    }
    let source_len = std::fs::metadata(source)
        .map_err(|error| io_error(source, error))?
        .len();
    if source_len == 0 {
        return Err(AppError::new(ErrorCode::ChunkFileEmpty));
    }
    let expected = expected_chunk_size(&manifest, chunk_index);
    if source_len != expected {
        return Err(AppError::with_message(
            ErrorCode::ChunkSizeInvalid,
            "分片大小与会话不匹配",
        ));
    }
    let path = chunk_path(storage, upload_id, chunk_index)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    }
    move_chunk_into_place(source, &path)?;
    // 并发上传时各分片会同时改同一份清单：重读 + 合并 + 原子写必须在锁内完成，
    // 否则后写的会话会用旧进度覆盖前面的分片记录。拷贝已在锁外完成，临界区只有毫秒级。
    let manifest = {
        let _guard = lock_manifest();
        let mut manifest = read_manifest(storage, upload_id)?;
        mark_uploaded(&mut manifest, chunk_index);
        touch_activity(storage, manifest)?
    };
    let uploaded = uploaded_chunks(&manifest).len();
    Ok(ChunkUploadPartResponse {
        upload_id: upload_id.to_owned(),
        chunk_index,
        chunk_size: expected,
        uploaded_chunks: uploaded as i32,
        total_chunks: manifest.total_chunks,
    })
}

/// 把已写完的分片文件放到最终位置。
///
/// 同一文件系统内直接 rename（O(1)，不产生额外写入）；跨文件系统时 rename 返回
/// `EXDEV`，退化为「拷到目标目录下的临时文件 + rename」，保证目标路径仍是原子出现。
fn move_chunk_into_place(source: &Path, path: &Path) -> Result<(), AppError> {
    match fs::rename(source, path) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {}
        Err(error) => return Err(io_error(path, error)),
    }
    let temp = path.with_extension(format!("part.tmp-{}", uuid::Uuid::new_v4()));
    let result = std::io::copy(
        &mut std::fs::File::open(source).map_err(|error| io_error(source, error))?,
        &mut std::fs::File::create(&temp).map_err(|error| io_error(&temp, error))?,
    )
    .map(|_| ())
    .and_then(|()| fs::rename(&temp, path))
    .map_err(|error| io_error(path, error));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 合并阶段并发读取的分片数。
const MERGE_WORKERS: usize = 4;

/// 合并分片为单个离线包并校验大小与摘要。
///
/// 每个分片按自身在输出文件中的偏移并发拷贝（`MERGE_WORKERS` 路），
/// 不再用单线程 1 MiB 缓冲串行搬运。摘要只在请求声明了 `sha256` 时对合并结果再顺序读一遍：
/// SHA-256 无法分段并行，与其在拷贝循环里串行喂哈希拖慢整条流水线，不如让拷贝先跑满磁盘带宽。
fn merge_chunks(
    storage: &LocalStorage,
    manifest: &ChunkUploadSessionManifest,
) -> Result<PathBuf, AppError> {
    ensure_all_chunks_uploaded(manifest)?;
    let dir = session_dir(storage, &manifest.upload_id)?;
    fs::create_dir_all(&dir).map_err(|error| io_error(&dir, error))?;
    let merged = dir.join(MERGED_FILE);
    // 先建空文件：并发工作者各自以独立句柄打开同一路径写入，
    // 句柄各自持有游标，因此能用 seek 精确落到自己的区段。
    fs::File::create(&merged)
        .map_err(|error| io_error(&merged, error))?
        .sync_all()
        .map_err(|error| io_error(&merged, error))?;
    let mut total: u64 = 0;
    let mut index = 0_i32;
    while index < manifest.total_chunks {
        let end = (index + MERGE_WORKERS as i32).min(manifest.total_chunks);
        let batch = (index..end)
            .map(|value| {
                Ok((
                    chunk_path(storage, &manifest.upload_id, value)?,
                    u64::from(value as u32) * manifest.chunk_size,
                ))
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let written = std::thread::scope(|scope| -> Result<u64, AppError> {
            let handles = batch
                .iter()
                .map(|(path, offset)| {
                    let merged = merged.clone();
                    scope.spawn(move || copy_chunk_to(path, &merged, *offset))
                })
                .collect::<Vec<_>>();
            let mut written = 0_u64;
            for handle in handles {
                written += handle
                    .join()
                    .map_err(|_| AppError::new(ErrorCode::InternalError))??;
            }
            Ok(written)
        })?;
        total += written;
        index = end;
    }
    if total != manifest.total_size {
        let _ = fs::remove_file(&merged);
        return Err(AppError::new(ErrorCode::ChunkUploadSizeMismatch));
    }
    if let Some(expected) = manifest.sha256.as_deref() {
        let actual = digest_file(&merged)?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&merged);
            return Err(AppError::new(ErrorCode::ChunkUploadSha256Mismatch));
        }
    }
    fs::OpenOptions::new()
        .write(true)
        .open(&merged)
        .and_then(|file| file.sync_all())
        .map_err(|error| io_error(&merged, error))?;
    Ok(merged)
}

/// 把单个分片写入合并文件的指定偏移，返回写入字节数。
///
/// 同一文件系统内 `std::io::copy` 会走内核的 copy_file_range / sendfile，不经过用户态缓冲。
fn copy_chunk_to(source: &Path, target: &Path, offset: u64) -> Result<u64, AppError> {
    use std::io::{Seek, SeekFrom};
    let mut input = fs::File::open(source).map_err(|error| io_error(source, error))?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .open(target)
        .map_err(|error| io_error(target, error))?;
    output
        .seek(SeekFrom::Start(offset))
        .map_err(|error| io_error(target, error))?;
    std::io::copy(&mut input, &mut output).map_err(|error| io_error(target, error))
}

/// 顺序计算整个文件的 SHA-256（小写十六进制）。
fn digest_file(path: &Path) -> Result<String, AppError> {
    let mut file = fs::File::open(path).map_err(|error| io_error(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_BUFFER_SIZE];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| io_error(path, error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn cleanup_chunks(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let dir = session_dir(storage, upload_id)?.join(CHUNKS_DIR);
    match fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&dir, error)),
    }
}

fn cleanup_session(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let dir = session_dir(storage, upload_id)?;
    match fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&dir, error)),
    }
}

fn cleanup_expired(storage: &LocalStorage, ttl: Duration) -> Result<usize, AppError> {
    let root = storage.resolve(Path::new(CHUNK_UPLOAD_ROOT))?;
    if !root.is_dir() {
        return Ok(0);
    }
    let now = SystemTime::now();
    let mut removed = 0;
    let entries = fs::read_dir(&root).map_err(|error| io_error(&root, error))?;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!(%error, "读取分片上传会话目录失败");
                continue;
            }
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest = path.join(MANIFEST_FILE);
        let metadata = match fs::metadata(&manifest) {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => continue,
        };
        let modified = match metadata.modified() {
            Ok(modified) => modified,
            Err(error) => {
                tracing::warn!(%error, "读取会话清单修改时间失败");
                continue;
            }
        };
        let expired = match now.duration_since(modified) {
            Ok(age) => age > ttl,
            Err(_) => false,
        };
        if !expired {
            continue;
        }
        match fs::remove_dir_all(&path) {
            Ok(()) => removed += 1,
            Err(error) => tracing::warn!(%error, "删除过期分片上传会话失败"),
        }
    }
    Ok(removed)
}

fn safe_message(error: &AppError) -> String {
    let message = error.message().to_owned();
    if error.code() == ErrorCode::InternalError {
        format!("仓库导入失败：{message}")
    } else {
        message
    }
}

fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(%error, "分片上传 JSON 序列化失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(%error, "分片上传后台任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(%error, path = %path.display(), "分片上传文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(total_size: u64, chunk_size: u64) -> ChunkUploadSessionManifest {
        ChunkUploadSessionManifest {
            upload_id: "5-1-a-abc".to_owned(),
            upload_type: REPOSITORY_BUNDLE_UPLOAD_TYPE,
            file_name: "bundle.zip".to_owned(),
            total_size,
            sha256: None,
            chunk_size,
            total_chunks: total_size.div_ceil(chunk_size) as i32,
            toolchain: None,
            target: None,
            repository_kind: Some(1),
            registry_code: Some("hosted".to_owned()),
            selection: None,
            uploaded_chunks: Some(Vec::new()),
            completed: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn temp_storage(name: &str) -> (LocalStorage, PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        let root = std::env::temp_dir().join(format!("rsp-chunk-{name}-{nanos}"));
        fs::create_dir_all(&root).expect("创建临时存储根失败");
        (LocalStorage::new(&root, false), root)
    }

    #[test]
    fn merge_joins_chunks_in_order_and_verifies_digest() {
        let (storage, root) = temp_storage("merge");
        let mut session = manifest(10, 4);
        session.uploaded_chunks = Some(vec![0, 1, 2]);
        session.sha256 = Some(hex::encode(Sha256::digest(b"0123456789")));
        session_dir(&storage, &session.upload_id).expect("会话目录");
        let chunks = session_dir(&storage, &session.upload_id)
            .expect("会话目录")
            .join(CHUNKS_DIR);
        fs::create_dir_all(&chunks).expect("创建分片目录");
        for (index, bytes) in [&b"0123"[..], b"4567", b"89"].iter().enumerate() {
            fs::write(chunks.join(format!("{index}.part")), bytes).expect("写入分片");
        }
        let merged = merge_chunks(&storage, &session).expect("合并失败");
        assert_eq!(fs::read(&merged).expect("读取合并结果"), b"0123456789");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn merge_reports_digest_mismatch_and_removes_output() {
        let (storage, root) = temp_storage("merge-bad");
        let mut session = manifest(4, 4);
        session.uploaded_chunks = Some(vec![0]);
        session.sha256 = Some("0".repeat(64));
        let dir = session_dir(&storage, &session.upload_id).expect("会话目录");
        fs::create_dir_all(dir.join(CHUNKS_DIR)).expect("创建分片目录");
        fs::write(dir.join(CHUNKS_DIR).join("0.part"), b"abcd").expect("写入分片");
        let error = merge_chunks(&storage, &session).expect_err("摘要应校验失败");
        assert_eq!(error.code(), ErrorCode::ChunkUploadSha256Mismatch);
        assert!(!dir.join(MERGED_FILE).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn upload_id_is_deterministic_for_same_request() {
        let first = build_upload_id(5, "bundle.zip", 1024, 512, None, 1, Some("hosted"));
        let second = build_upload_id(5, "bundle.zip", 1024, 512, None, 1, Some("hosted"));
        assert_eq!(first, second);
        assert!(first.starts_with("5-1024-bundle.zip-"));
    }

    #[test]
    fn upload_id_differs_when_total_size_changes() {
        let first = build_upload_id(5, "bundle.zip", 1024, 512, None, 1, Some("hosted"));
        let second = build_upload_id(5, "bundle.zip", 2048, 512, None, 1, Some("hosted"));
        assert_ne!(first, second);
    }

    #[test]
    fn mark_uploaded_keeps_indexes_sorted_and_unique() {
        let mut value = manifest(1000, 300);
        mark_uploaded(&mut value, 2);
        mark_uploaded(&mut value, 0);
        mark_uploaded(&mut value, 2);
        assert_eq!(uploaded_chunks(&value), vec![0, 2]);
    }

    #[test]
    fn legacy_manifest_without_progress_reads_as_empty() {
        let value: ChunkUploadSessionManifest = serde_json::from_str(
            r#"{"uploadId":"5-1-a-abc","uploadType":5,"fileName":"bundle.zip","totalSize":1000,
                "chunkSize":300,"totalChunks":4,"completed":false,
                "createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(value.uploaded_chunks.is_none());
        assert!(uploaded_chunks(&value).is_empty());
    }

    #[test]
    fn expected_chunk_size_handles_last_chunk() {
        let value = manifest(1000, 300);
        assert_eq!(expected_chunk_size(&value, 0), 300);
        assert_eq!(expected_chunk_size(&value, 2), 300);
        assert_eq!(expected_chunk_size(&value, 3), 100);
    }

    #[test]
    fn sha256_requires_lowercase_hex() {
        let digest = "A".repeat(64);
        assert_eq!(
            normalize_sha256(Some(&digest)).unwrap(),
            Some("a".repeat(64))
        );
        assert!(normalize_sha256(Some("xyz")).is_err());
        assert_eq!(normalize_sha256(Some("   ")).unwrap(), None);
    }

    #[test]
    fn registry_code_is_normalized_to_lowercase() {
        assert_eq!(
            normalize_registry_code(Some(" Hosted ")).unwrap(),
            Some("hosted".to_owned())
        );
        assert!(normalize_registry_code(Some("bad code")).is_err());
        assert_eq!(normalize_registry_code(None).unwrap(), None);
    }

    #[test]
    fn upload_id_rejects_unsafe_characters() {
        assert!(validate_upload_id("abc-123_a.b").is_ok());
        assert!(validate_upload_id("abc/123").is_err());
        assert!(validate_upload_id("").is_err());
    }
}
