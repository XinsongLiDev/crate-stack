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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{CargoImportConfig, ChunkUploadConfig};
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::job::task;
use cratestack_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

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
/// 仓库导入后台任务的任务参数。
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CargoImportTaskRequest {
    upload_id: String,
}

/// 仓库级离线包上传类型。
pub const REPOSITORY_BUNDLE_UPLOAD_TYPE: i32 = 5;
/// 分片上传会话清单格式标识。
pub const CHUNK_UPLOAD_SESSION_FORMAT: &str = "cratestack-chunk-upload-session-v1";
/// 分片上传会话清单格式版本。
pub const CHUNK_UPLOAD_SESSION_VERSION: u32 = 1;

/// 会话清单文件名。
const MANIFEST_FILE: &str = "manifest.json";
/// 分片子目录名。
const CHUNKS_DIR: &str = "chunks";
/// 合并后的离线包文件名。
const MERGED_FILE: &str = "bundle.zip";

/// 分片上传在进程内共享的协调状态。
///
/// 默认随服务私有；应用通过 [`ChunkUploadService::with_shared_state`] 注入同一实例，
/// 让所有请求与后台清理任务共享清单锁和正在完成集合。
#[derive(Debug, Default)]
pub struct ChunkUploadSharedState {
    manifest_lock: Mutex<()>,
    completing: Mutex<HashSet<String>>,
}

impl ChunkUploadSharedState {
    /// 取得清单写入锁，串行化同一服务进程内的 manifest 读改写入。
    pub(super) fn lock_manifest(&self) -> std::sync::MutexGuard<'_, ()> {
        self.manifest_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// 登记正在完成的会话；已存在时返回 false。
    pub(super) fn insert_completing(&self, upload_id: &str) -> bool {
        self.completing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(upload_id.to_owned())
    }

    /// 移除正在完成的会话标记。
    pub(super) fn remove_completing(&self, upload_id: &str) {
        self.completing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(upload_id);
    }
}

/// 提交后台任务失败时把任务写成失败终态，写入失败只记日志。
async fn mark_dispatch_failed(db: &DatabaseConnection, job_id: i64, message: &str) {
    if let Err(error) = JobLifecycle::new(db.clone())
        .mark_pending_failed(job_id, message)
        .await
    {
        tracing::error!(%error, job_id, "标记任务失败状态失败");
    }
}

/// 创建分片上传会话请求。
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Object>))]
    pub selection: Option<serde_json::Value>,
}

/// 分片上传会话清单，持久化为 `manifest.json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkUploadSessionManifest {
    /// 清单格式标识。
    pub format: String,
    /// 清单格式版本。
    pub version: u32,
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
    #[serde(default)]
    pub uploaded_chunks: Vec<i32>,
    /// 是否已完成合并与导入。
    pub completed: bool,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 最近活动时间。
    pub updated_at: DateTime<Utc>,
}

/// 分片上传会话视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    shared: std::sync::Arc<ChunkUploadSharedState>,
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
            shared: std::sync::Arc::new(ChunkUploadSharedState::default()),
        }
    }

    /// 注入进程内共享的上传协调状态。
    pub fn with_shared_state(mut self, shared: std::sync::Arc<ChunkUploadSharedState>) -> Self {
        self.shared = shared;
        self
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
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?;
        if upload_type != REPOSITORY_BUNDLE_UPLOAD_TYPE {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "分片上传类型不支持",
            ));
        }
        let file_name = normalize_file_name(request.file_name.as_deref())?;
        let total_size = match request.total_size {
            Some(value) if value > 0 && value <= MAX_UPLOAD_SIZE => value,
            _ => return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
        };
        let chunk_size = request.chunk_size.unwrap_or(self.config.default_chunk_size);
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "分片大小超出允许范围",
            ));
        }
        let total_chunks = i32::try_from(total_size.div_ceil(chunk_size)).map_err(|_| {
            AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "分片数量超出范围")
        })?;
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
        let now = cratestack_common::time::now();
        let manifest = ChunkUploadSessionManifest {
            format: CHUNK_UPLOAD_SESSION_FORMAT.to_owned(),
            version: CHUNK_UPLOAD_SESSION_VERSION,
            upload_id,
            upload_type,
            file_name,
            total_size,
            sha256,
            chunk_size,
            total_chunks,
            toolchain: normalize_optional(request.toolchain.as_deref()),
            target: normalize_optional(request.target.as_deref()),
            repository_kind: Some(repository_kind),
            registry_code,
            selection: request.selection,
            uploaded_chunks: Vec::new(),
            completed: false,
            created_at: now,
            updated_at: now,
        };
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || {
            let manifest = create_or_reuse_session(&storage, manifest)?;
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
            to_response(&manifest)
        })
        .await
        .map_err(join_error)?
    }

    /// 为某个分片准备落盘路径：`chunks/{index}.part.tmp-{uuid}`。
    ///
    /// 路由层把 multipart 字段直接流式写到这里，随后 `upload_chunk` 在同一目录内
    /// rename 成最终文件名，全程只写一遍字节；中途失败留下的临时文件随会话 TTL 一起清理。
    pub async fn chunk_staging_path(
        &self,
        upload_id: &str,
        chunk_index: i32,
    ) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            validate_upload_id(&upload_id)?;
            if chunk_index < 0 {
                return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
            }
            let path = chunk_path(&storage, &upload_id, chunk_index)?
                .with_extension(format!("part.tmp-{}", uuid::Uuid::new_v4()));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
            }
            Ok(path)
        })
        .await
        .map_err(join_error)?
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
        let shared = std::sync::Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || {
            let result = store_chunk(&storage, &upload_id, chunk_index, &source, &shared);
            // 临时文件无论成功与否都不再保留。
            if let Err(error) = fs::remove_file(&source)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %source.display(), %error, "清理分片临时文件失败");
            }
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
            ensure_all_chunks_uploaded(&manifest)?;
            touch_activity(&storage, manifest)
        })
        .await
        .map_err(join_error)??;

        {
            if !self.shared.insert_completing(&manifest.upload_id) {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactDuplicate,
                    "分片上传正在完成，请查询任务状态",
                ));
            }
        }

        let lifecycle = JobLifecycle::new(self.db.clone());
        let request_json = serde_json::to_string(&CargoImportTaskRequest {
            upload_id: manifest.upload_id.clone(),
        })
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let title = format!("导入仓库离线包 {}", manifest.file_name);
        let job = match lifecycle
            .create(JobType::Import, &title, Some(&request_json))
            .await
        {
            Ok(job) => job,
            Err(error) => {
                self.shared.remove_completing(&manifest.upload_id);
                tracing::error!(%error, "创建仓库导入任务失败");
                return Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "提交仓库导入任务失败，请重试",
                ));
            }
        };

        self.dispatch(job.id, manifest.upload_id.clone()).await?;
        Ok(JobView::from_model(&job))
    }

    /// 提交后台导入任务。
    ///
    /// 只允许经任务队列派发：队列未启用或已满时清理分片会话并返回错误，
    /// 不回退 tokio::spawn，避免绕过 worker 数与并发上限。
    async fn dispatch(&self, job_id: i64, upload_id: String) -> Result<(), AppError> {
        let Some(queue) = self.queue.as_ref() else {
            self.shared.remove_completing(&upload_id);
            let message = "提交仓库导入任务失败：任务队列未启用，请重试";
            mark_dispatch_failed(&self.db, job_id, message).await;
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                message,
            ));
        };
        if let Err(error) = queue.submit(JobTask::new(job_id, JobType::Import)) {
            tracing::error!(%error, job_id, "后台导入任务无法提交");
            self.shared.remove_completing(&upload_id);
            let message = "提交仓库导入任务失败，请重试";
            mark_dispatch_failed(&self.db, job_id, message).await;
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                message,
            ));
        }
        Ok(())
    }

    /// 队列入口：从任务请求反查 uploadId 后执行导入。
    pub async fn run_queued_job(&self, job_id: i64) -> Result<(), AppError> {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let job = lifecycle.require_job(job_id).await?;
        let upload_id = job
            .request_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<CargoImportTaskRequest>(raw).ok())
            .map(|request| request.upload_id);
        let Some(upload_id) = upload_id else {
            let message = "仓库导入任务缺少 uploadId";
            if let Err(error) = lifecycle.mark_pending_failed(job_id, message).await {
                tracing::warn!(job_id, %error, "写入仓库导入任务失败终态失败");
            }
            return Err(AppError::with_message(ErrorCode::InternalError, message));
        };
        self.run_complete(job_id, upload_id).await
    }

    /// 后台执行仓库离线包导入。
    ///
    /// 无论成功或失败都释放完成态占位；失败时返回 Err 交给队列按重试预算重投。
    pub async fn run_complete(&self, job_id: i64, upload_id: String) -> Result<(), AppError> {
        let result = self.run_complete_inner(job_id, &upload_id).await;
        self.shared.remove_completing(&upload_id);
        if let Err(error) = &result {
            tracing::error!(%error, job_id, "仓库离线包导入失败");
            let message = safe_message(error);
            if let Err(mark_error) = JobLifecycle::new(self.db.clone())
                .mark_failed(job_id, &message, None)
                .await
            {
                tracing::warn!(job_id, error = %mark_error, "写入仓库导入任务失败终态失败");
            }
        }
        result
    }

    async fn run_complete_inner(&self, job_id: i64, upload_id: &str) -> Result<(), AppError> {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let job = lifecycle.require_job(job_id).await?;
        if job.status != JobStatus::Pending.code() {
            return Ok(());
        }
        let lease = self.queue.as_ref().map(|queue| queue.lease_ttl());
        if lifecycle.claim(job_id, 5, lease).await?.is_none() {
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
                ErrorCode::CargoExportFileNameInvalid,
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
                let cleanup_upload_id = manifest.upload_id.clone();
                if let Err(cleanup) =
                    tokio::task::spawn_blocking(move || cleanup_chunks(&storage, &upload_id)).await
                {
                    tracing::warn!(upload_id = %cleanup_upload_id, error = %cleanup, "清理分片会话失败");
                }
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

        // 导入失败时保留分片与合并包，允许调用方用同一会话重试 complete；
        // 只有导入成功并落盘完成标记后才清理临时文件。
        let response = import_result?;
        let storage = self.storage.clone();
        let mut completed = manifest.clone();
        completed.completed = true;
        completed.updated_at = cratestack_common::time::now();
        tokio::task::spawn_blocking(move || write_manifest(&storage, &completed))
            .await
            .map_err(join_error)??;

        let storage = self.storage.clone();
        let upload_id = manifest.upload_id.clone();
        let cleanup_upload_id = manifest.upload_id.clone();
        let merged_for_cleanup = merged.clone();
        if let Err(cleanup) = tokio::task::spawn_blocking(move || {
            if let Err(error) = fs::remove_file(&merged_for_cleanup)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %merged_for_cleanup.display(), %error, "清理合并包临时文件失败");
            }
            cleanup_chunks(&storage, &upload_id)
        })
        .await
        {
            tracing::warn!(upload_id = %cleanup_upload_id, error = %cleanup, "清理合并包任务失败");
        }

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
        let bounded = completed.clamp(0, total);
        let scaled = i128::from(bounded) * 75 / i128::from(total);
        let progress = 20 + i32::try_from(scaled).unwrap_or(75);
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

mod storage;

use storage::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(total_size: u64, chunk_size: u64) -> ChunkUploadSessionManifest {
        ChunkUploadSessionManifest {
            format: CHUNK_UPLOAD_SESSION_FORMAT.to_owned(),
            version: CHUNK_UPLOAD_SESSION_VERSION,
            upload_id: "5-1-a-abc".to_owned(),
            upload_type: REPOSITORY_BUNDLE_UPLOAD_TYPE,
            file_name: "bundle.zip".to_owned(),
            total_size,
            sha256: None,
            chunk_size,
            total_chunks: i32::try_from(total_size.div_ceil(chunk_size))
                .expect("测试分片数量应在 i32 范围内"),
            toolchain: None,
            target: None,
            repository_kind: Some(1),
            registry_code: Some("hosted".to_owned()),
            selection: None,
            uploaded_chunks: Vec::new(),
            completed: false,
            created_at: cratestack_common::time::now(),
            updated_at: cratestack_common::time::now(),
        }
    }

    fn temp_storage(name: &str) -> (LocalStorage, PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        let root = std::env::temp_dir().join(format!("cratestack-chunk-{name}-{nanos}"));
        fs::create_dir_all(&root).expect("创建临时存储根失败");
        (LocalStorage::new(&root, false), root)
    }

    #[test]
    fn merge_joins_chunks_in_order_and_verifies_digest() {
        let (storage, root) = temp_storage("merge");
        let mut session = manifest(10, 4);
        session.uploaded_chunks = vec![0, 1, 2];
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
        session.uploaded_chunks = vec![0];
        session.sha256 = Some("0".repeat(64));
        let dir = session_dir(&storage, &session.upload_id).expect("会话目录");
        fs::create_dir_all(dir.join(CHUNKS_DIR)).expect("创建分片目录");
        fs::write(dir.join(CHUNKS_DIR).join("0.part"), b"abcd").expect("写入分片");
        let error = merge_chunks(&storage, &session).expect_err("摘要应校验失败");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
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
        assert_eq!(uploaded_chunks(&value), [0, 2]);
    }

    #[test]
    fn expected_chunk_size_handles_last_chunk() {
        let value = manifest(1000, 300);
        assert_eq!(expected_chunk_size(&value, 0).expect("分片大小应有效"), 300);
        assert_eq!(expected_chunk_size(&value, 2).expect("分片大小应有效"), 300);
        assert_eq!(expected_chunk_size(&value, 3).expect("分片大小应有效"), 100);
        assert!(expected_chunk_size(&value, -1).is_err());
        assert!(expected_chunk_size(&value, 4).is_err());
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

    #[test]
    fn manifest_round_trip_keeps_format_and_rejects_unknown_version() {
        let (storage, root) = temp_storage("manifest-format");
        let mut session = manifest(8, 4);
        write_manifest(&storage, &session).expect("写入清单失败");
        let loaded = read_manifest(&storage, &session.upload_id).expect("读取清单失败");
        assert_eq!(loaded.format, CHUNK_UPLOAD_SESSION_FORMAT);
        assert_eq!(loaded.version, CHUNK_UPLOAD_SESSION_VERSION);

        session.version = CHUNK_UPLOAD_SESSION_VERSION + 1;
        write_manifest(&storage, &session).expect("写入新版清单失败");
        let error = read_manifest(&storage, &session.upload_id).expect_err("未知版本应被拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        let _ = fs::remove_dir_all(&root);
    }
}
