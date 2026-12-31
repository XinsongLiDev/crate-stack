//! rustup 多卷上传会话：分卷落盘、会话查询、完成导入与过期清理。
//!
//!
//! - 会话目录 tmp/rustup-multivolume-upload/{uploadId}，清单 manifest.json、筛选条件 selection.json、分卷 volumes/{index}.tar；
//! - uploadId = SHA-256(manifest.json 字节 + selection.json 字节) 的十六进制；
//! - 整卷可一次性上传（路由层直接流式写入暂存名 volumes/{index}.tar.part.tmp-{uuid}），
//!   也可按分片上传（切片落 volumes/{index}.part.{chunk}，再合并到同一个暂存名）；
//!   两条路径最后都对暂存文件校验大小与 SHA-256，通过后原子改名为 volumes/{index}.tar，全程只写一遍；
//! - 提交会话只创建 `RustupImport` 后台任务，导入成功后删除会话目录；
//! - 过期会话按 manifest.json 的修改时间清理，默认 24 小时。

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use sea_orm::DatabaseConnection;
use serde_json::json;
use sha2::{Digest, Sha256};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{ChunkUploadConfig, ImportCapacityConfig};
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

use super::importer::RustupRepositoryV2Importer;
use super::{
    MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION, RustupMultiVolumeUploadSessionRequest,
    RustupMultiVolumeUploadSessionResponse, RustupRepositoryImportSelection,
    RustupRepositoryV2MultiVolumeManifest, RustupRepositoryV2VolumeMetadata,
    RustupVolumeChunkProgressResponse, is_safe_export_file_name, is_sha256_hex,
};

/// rustup 导入后台任务参数；只读取 uploadId，忽略其它附加字段。
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RustupImportTaskRequest {
    upload_id: String,
}

/// 多卷上传会话根目录（相对存储根）。
pub const MULTIVOLUME_UPLOAD_ROOT: &str = "tmp/rustup-multivolume-upload";

/// 会话清单文件名。
const SESSION_MANIFEST_FILE: &str = "manifest.json";
/// 会话筛选条件文件名。
const SESSION_SELECTION_FILE: &str = "selection.json";
/// 分卷目录名。
const VOLUMES_DIR: &str = "volumes";
/// 分卷后缀。
const VOLUME_SUFFIX: &str = ".tar";
/// 卷内分片暂存后缀：分片落盘为 `{index}.tar.part.{chunk}`，整卷暂存名为 `{index}.tar.part.tmp-{uuid}`。
const VOLUME_PART_SUFFIX: &str = "part";

/// 多卷上传在进程内共享的完成协调状态。
///
/// 默认随服务私有；应用通过 [`RustupMultiVolumeUploadService::with_shared_state`]
/// 注入同一实例，防止不同请求实例并发提交同一会话。
#[derive(Debug, Default)]
pub struct RustupUploadSharedState {
    completing: Mutex<HashSet<String>>,
}

impl RustupUploadSharedState {
    /// 登记正在导入的会话；已存在时返回 false。
    pub(super) fn insert_completing(&self, upload_id: &str) -> bool {
        self.completing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(upload_id.to_owned())
    }

    /// 移除正在导入的会话标记。
    pub(super) fn remove_completing(&self, upload_id: &str) {
        self.completing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(upload_id);
    }
}

/// rustup 多卷上传服务。
#[derive(Debug, Clone)]
pub struct RustupMultiVolumeUploadService {
    db: DatabaseConnection,
    storage: LocalStorage,
    importer: RustupRepositoryV2Importer,
    session_ttl_ms: u64,
    /// 卷内分片大小，取自 `[chunk_upload] default_chunk_size`。
    chunk_size: i64,
    capacity: Option<ImportCapacityConfig>,
    queue: Option<Arc<JobQueue>>,
    shared: Arc<RustupUploadSharedState>,
}

impl RustupMultiVolumeUploadService {
    /// 构造多卷上传服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: ChunkUploadConfig) -> Self {
        Self {
            importer: RustupRepositoryV2Importer::new(db.clone(), storage.clone()),
            db,
            storage,
            session_ttl_ms: config.session_ttl_ms,
            chunk_size: i64::try_from(config.default_chunk_size).unwrap_or(i64::MAX),
            capacity: None,
            queue: None,
            shared: Arc::new(RustupUploadSharedState::default()),
        }
    }

    /// 注入进程内共享的完成协调状态。
    pub fn with_shared_state(mut self, shared: Arc<RustupUploadSharedState>) -> Self {
        self.shared = shared;
        self
    }

    /// 注入导入磁盘预检配置。
    pub fn with_capacity(mut self, capacity: Option<ImportCapacityConfig>) -> Self {
        self.capacity = capacity.clone();
        self.importer = self.importer.with_capacity(capacity);
        self
    }

    /// 按配置注入 SHA-256 摘要缓存，供导入复用判定使用。
    pub fn with_config(mut self, config: &cratestack_config::Config) -> Self {
        self.importer = self.importer.with_config(config);
        self
    }

    /// 注入共享的 SHA-256 摘要缓存。
    #[must_use]
    pub fn with_sha256_cache(
        mut self,
        cache: cratestack_platform::sha256_cache::Sha256MtimeCache,
    ) -> Self {
        self.importer = self.importer.with_sha256_cache(cache);
        self
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 会话空闲过期时间。
    pub fn session_ttl(&self) -> Duration {
        Duration::from_millis(self.session_ttl_ms)
    }

    /// 卷内分片大小；客户端据此切片，路由层据此推断分片总数。
    pub fn chunk_size(&self) -> i64 {
        self.chunk_size.max(1)
    }

    /// 分配本卷的暂存路径，供路由层把请求体直接流式写到会话目录。
    ///
    /// 返回 `volumes/{index}.tar.part.tmp-{uuid}`：与最终文件名同目录，因此
    /// `upload_volume` 校验通过后只需一次原子改名即可就位，不必先落临时目录再整卷复制。
    pub async fn volume_staging_path(
        &self,
        upload_id: &str,
        volume_index: i32,
    ) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            validate_upload_id(&upload_id)?;
            if volume_index < 0 {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "卷索引不合法",
                ));
            }
            volume_staging_file(&storage, &upload_id, volume_index)
        })
        .await
        .map_err(join_error)?
    }

    /// 创建或复用多卷上传会话。
    pub async fn create_session(
        &self,
        request: Option<RustupMultiVolumeUploadSessionRequest>,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        let request = request.unwrap_or_default();
        let manifest = request.manifest.ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "多卷 manifest 不合法",
            )
        })?;
        validate_upload_manifest(&manifest)?;
        let storage = self.storage.clone();
        let selection = request.selection;
        tokio::task::spawn_blocking(move || {
            create_session_files(&storage, &manifest, selection.as_ref())
        })
        .await
        .map_err(join_error)?
    }

    /// 清理某卷残留的分片文件，用于重新开始一次分片上传。
    pub async fn discard_volume_chunks(
        &self,
        upload_id: &str,
        volume_index: i32,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            discard_volume_chunks(&storage, &upload_id, volume_index)
        })
        .await
        .map_err(join_error)?
    }

    /// 查询某卷已上传的分片进度，供前端断点续传跳过已完成分片。
    pub async fn volume_chunk_progress(
        &self,
        upload_id: &str,
        volume_index: i32,
    ) -> Result<RustupVolumeChunkProgressResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        let chunk_size = self.chunk_size();
        tokio::task::spawn_blocking(move || {
            let manifest = read_session_manifest(&storage, &upload_id)?;
            let volume = expected_volume(&manifest, volume_index)?;
            let chunks = uploaded_volume_chunks(&storage, &upload_id, volume_index)?;
            Ok(RustupVolumeChunkProgressResponse {
                uploaded_bytes: chunks.iter().map(|chunk| chunk.size_bytes).sum(),
                uploaded_chunks: chunks.iter().map(|chunk| chunk.index).collect(),
                total_chunks: i32::try_from((volume.size_bytes + chunk_size - 1) / chunk_size)
                    .unwrap_or(i32::MAX),
                total_bytes: volume.size_bytes,
                chunk_size,
            })
        })
        .await
        .map_err(join_error)?
    }

    /// 查询会话状态。
    pub async fn get_session(
        &self,
        upload_id: &str,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let manifest = read_session_manifest(&storage, &upload_id)?;
            let uploaded = uploaded_volumes(&storage, &upload_id, &manifest)?;
            Ok(RustupMultiVolumeUploadSessionResponse {
                upload_id,
                uploaded_volumes: uploaded,
                manifest,
            })
        })
        .await
        .map_err(join_error)?
    }

    /// 分配某卷某个分片的暂存路径，供路由层把请求体直接流式写进会话目录。
    pub async fn volume_chunk_staging_path(
        &self,
        upload_id: &str,
        volume_index: i32,
        chunk_index: i32,
    ) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || {
            validate_upload_id(&upload_id)?;
            if volume_index < 0 || chunk_index < 0 {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "分片索引不合法",
                ));
            }
            let directory = session_dir(&storage, &upload_id)?.join(VOLUMES_DIR);
            fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
            // 暂存名后缀不是纯数字，uploaded_volume_chunks 会把它当成本卷分片之外的文件忽略。
            Ok(directory.join(format!(
                "{volume_index}{VOLUME_SUFFIX}.{VOLUME_PART_SUFFIX}.{chunk_index}.tmp-{}",
                uuid::Uuid::new_v4()
            )))
        })
        .await
        .map_err(join_error)?
    }

    /// 上传单个分片，用于单卷超过分片阈值、需要断点续传的场景。
    ///
    /// 每个分片落到 `volumes/{index}.tar.part.{chunkIndex}`，重复上传同一分片直接覆盖；
    /// 返回已落盘的分片索引（升序去重），供前端断点续传时跳过。
    pub async fn upload_volume_chunk(
        &self,
        upload_id: &str,
        volume_index: i32,
        chunk_index: i32,
        source: PathBuf,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        if volume_index < 0 || chunk_index < 0 {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "分片索引不合法",
            ));
        }
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        let chunk_size = self.chunk_size();
        tokio::task::spawn_blocking(move || {
            let manifest = read_session_manifest(&storage, &upload_id)?;
            let volume = expected_volume(&manifest, volume_index)?;
            // 分片号必须落在本卷范围内，否则合并阶段永远等不到末尾分片才会报不完整。
            let total_chunks = (volume.size_bytes + chunk_size - 1) / chunk_size;
            if i64::from(chunk_index) >= total_chunks {
                if let Err(error) = fs::remove_file(&source)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(path = %source.display(), %error, "清理超出范围的上传分片失败");
                }
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "分片索引超出本卷范围",
                ));
            }
            store_volume_chunk(&storage, &upload_id, volume_index, chunk_index, &source)
        })
        .await
        .map_err(join_error)?
    }

    /// 把已上传的分片按索引顺序合并为整卷，并校验大小与 SHA-256 后就位。
    ///
    /// 合并先写 `volumes/{index}.tar.part.tmp-{uuid}`，与整卷直传共用同一套校验与改名逻辑；
    /// 合并完成后删除 `volumes/{index}.tar.part.*` 分片残留。
    pub async fn complete_volume_chunks(
        &self,
        upload_id: &str,
        volume_index: i32,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        tokio::task::spawn_blocking(move || merge_volume_chunks(&storage, &upload_id, volume_index))
            .await
            .map_err(join_error)?
    }

    /// 落定单个分卷：校验大小与 SHA-256 后原子改名到 `volumes/{index}.tar`。
    ///
    /// `source` 必须是 {@link volume_staging_path} 分配的暂存文件；无论校验成败，
    /// 该文件都会被删除或改名为最终文件。`known_sha256` 是落盘时顺带算出的摘要，
    /// 传 `Some` 时直接比对，省掉对整卷的第二遍全量读。
    pub async fn upload_volume(
        &self,
        upload_id: &str,
        volume_index: i32,
        file_name: &str,
        source: std::path::PathBuf,
        known_sha256: Option<String>,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        let file_name = file_name.to_owned();
        tokio::task::spawn_blocking(move || {
            store_volume(
                &storage,
                &upload_id,
                volume_index,
                &file_name,
                &source,
                known_sha256.as_deref(),
            )
        })
        .await
        .map_err(join_error)?
    }

    /// 提交会话：校验分卷齐全后创建后台导入任务。
    ///
    /// 多卷包动辄数十 GB，同步执行会撞 HTTP 超时，因此这里只做提交，
    /// 实际导入由 `JobType::RustupImport` 任务在后台完成，进度可查 `/api/jobs/{id}`。
    pub async fn complete(&self, upload_id: &str) -> Result<JobView, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        tokio::task::spawn_blocking(move || prepare_complete(&storage, &upload_id_owned))
            .await
            .map_err(join_error)??;
        if !self.shared.insert_completing(upload_id) {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "多卷上传会话正在导入，请查询任务状态",
            ));
        }
        let lifecycle = JobLifecycle::new(self.db.clone());
        let title = format!("导入 rustup 仓库多卷包 {}", short_upload_id(upload_id));
        let request_json = json!({ "uploadId": upload_id }).to_string();
        let job = match lifecycle
            .create(JobType::RustupImport, &title, Some(&request_json))
            .await
        {
            Ok(job) => job,
            Err(error) => {
                self.shared.remove_completing(upload_id);
                tracing::error!(%error, upload_id, "创建 rustup 导入任务失败");
                return Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "提交 rustup 导入任务失败，请重试",
                ));
            }
        };
        self.dispatch(job.id, upload_id.to_owned()).await?;
        Ok(JobView::from_model(&job))
    }

    /// 后台执行会话导入任务，从任务参数里取 uploadId。
    pub async fn run_queued_job(&self, job_id: i64) -> Result<(), AppError> {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let job = match lifecycle.require_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::error!(%error, job_id, "查询 rustup 导入任务失败");
                return Err(error);
            }
        };
        let upload_id = job
            .request_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<RustupImportTaskRequest>(raw).ok())
            .map(|request| request.upload_id);
        let Some(upload_id) = upload_id else {
            let message = "rustup 导入任务缺少 uploadId";
            if let Err(error) = lifecycle.mark_pending_failed(job_id, message).await {
                tracing::warn!(job_id, %error, "写入 rustup 导入任务失败终态失败");
            }
            return Err(AppError::with_message(ErrorCode::InternalError, message));
        };
        self.run_complete(job_id, upload_id).await
    }

    /// 执行导入并落地任务状态。
    ///
    /// 无论成功或失败都释放完成态占位；失败时返回 Err 交给队列按重试预算重投。
    pub async fn run_complete(&self, job_id: i64, upload_id: String) -> Result<(), AppError> {
        let result = self.run_complete_inner(job_id, &upload_id).await;
        self.shared.remove_completing(&upload_id);
        if let Err(error) = &result {
            tracing::error!(%error, job_id, upload_id, "rustup 仓库多卷包导入失败");
            let message = error.message().to_owned();
            if let Err(mark_error) = JobLifecycle::new(self.db.clone())
                .mark_failed(job_id, &message, None)
                .await
            {
                tracing::warn!(job_id, error = %mark_error, "写入 rustup 导入任务失败终态失败");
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
        let prepared =
            tokio::task::spawn_blocking(move || prepare_complete(&storage, &upload_id_owned))
                .await
                .map_err(join_error)??;
        let importer = self
            .importer
            .clone()
            .with_progress(Some(import_progress_reporter(self.db.clone(), job_id)));
        let responses = importer
            .import_upload_session_volumes(
                prepared.manifest_path,
                prepared.volume_paths,
                prepared.selection,
            )
            .await?;
        let result_json = serde_json::to_string(&responses)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        lifecycle.mark_success(job_id, Some(&result_json)).await?;
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        let cleanup =
            tokio::task::spawn_blocking(move || remove_session(&storage, &upload_id_owned))
                .await
                .map_err(join_error)?;
        if let Err(error) = cleanup {
            tracing::warn!(upload_id, error = %error, "清理 rustup 多卷上传会话失败");
        }
        Ok(())
    }

    /// 投递后台任务。
    ///
    /// 只允许经任务队列派发：队列未启用或已满时释放完成态占位、把任务标记为失败并返回错误，
    /// 不回退 tokio::spawn，避免绕过 worker 数与并发上限。
    async fn dispatch(&self, job_id: i64, upload_id: String) -> Result<(), AppError> {
        let Some(queue) = self.queue.as_ref() else {
            self.shared.remove_completing(&upload_id);
            let message = "提交 rustup 导入任务失败：任务队列未启用，请重试";
            mark_dispatch_failed(&self.db, job_id, message).await;
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                message,
            ));
        };
        if let Err(error) = queue.submit(JobTask::new(job_id, JobType::RustupImport)) {
            tracing::error!(%error, job_id, "后台 rustup 导入任务无法提交");
            self.shared.remove_completing(&upload_id);
            let message = "提交 rustup 导入任务失败，请重试";
            mark_dispatch_failed(&self.db, job_id, message).await;
            return Err(AppError::with_message(
                ErrorCode::JobQueueUnavailable,
                message,
            ));
        }
        Ok(())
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
/// 提交后台任务失败时把任务写成失败终态，写入失败只记日志。
async fn mark_dispatch_failed(db: &DatabaseConnection, job_id: i64, message: &str) {
    if let Err(error) = JobLifecycle::new(db.clone())
        .mark_pending_failed(job_id, message)
        .await
    {
        tracing::error!(%error, job_id, "标记任务失败状态失败");
    }
}

mod session;

use session::*;

pub use session::validate_upload_manifest;
