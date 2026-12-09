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
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use sea_orm::DatabaseConnection;
use serde_json::json;
use sha2::{Digest, Sha256};

use rsp_common::{AppError, ErrorCode};
use rsp_config::{ChunkUploadConfig, ImportCapacityConfig};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

use super::importer::RustupRepositoryV2Importer;
use super::{
    MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION, RustupMultiVolumeUploadSessionRequest,
    RustupMultiVolumeUploadSessionResponse, RustupRepositoryImportSelection,
    RustupRepositoryV2MultiVolumeManifest, RustupVolumeChunkProgressResponse,
    is_safe_export_file_name, is_sha256_hex,
};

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

/// 完成导入的会话集合，防止同一会话并发提交两次导入。
fn completing_sessions() -> &'static Mutex<HashSet<String>> {
    static COMPLETING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    COMPLETING.get_or_init(|| Mutex::new(HashSet::new()))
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
        }
    }

    /// 注入导入磁盘预检配置。
    pub fn with_capacity(mut self, capacity: Option<ImportCapacityConfig>) -> Self {
        self.capacity = capacity.clone();
        self.importer = self.importer.with_capacity(capacity);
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
    pub fn volume_staging_path(
        &self,
        upload_id: &str,
        volume_index: i32,
    ) -> Result<PathBuf, AppError> {
        validate_upload_id(upload_id)?;
        if volume_index < 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadVolumeInvalid,
                "卷索引不合法",
            ));
        }
        volume_staging_file(&self.storage, upload_id, volume_index)
    }

    /// 创建或复用多卷上传会话。
    pub async fn create_session(
        &self,
        request: Option<RustupMultiVolumeUploadSessionRequest>,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        let request = request.unwrap_or_default();
        let manifest = request.manifest.ok_or_else(|| {
            AppError::with_message(
                ErrorCode::RustupUploadManifestInvalid,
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
            })
        })
        .await
        .map_err(join_error)?
    }

    /// 分配某卷某个分片的暂存路径，供路由层把请求体直接流式写进会话目录。
    pub fn volume_chunk_staging_path(
        &self,
        upload_id: &str,
        volume_index: i32,
        chunk_index: i32,
    ) -> Result<PathBuf, AppError> {
        validate_upload_id(upload_id)?;
        if volume_index < 0 || chunk_index < 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadVolumeInvalid,
                "分片索引不合法",
            ));
        }
        let directory = session_dir(&self.storage, upload_id)?.join(VOLUMES_DIR);
        fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
        // 暂存名后缀不是纯数字，uploaded_volume_chunks 会把它当成本卷分片之外的文件忽略。
        Ok(directory.join(format!(
            "{volume_index}{VOLUME_SUFFIX}.{VOLUME_PART_SUFFIX}.{chunk_index}.tmp-{}",
            uuid::Uuid::new_v4()
        )))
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
                ErrorCode::RustupUploadVolumeInvalid,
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
                let _ = fs::remove_file(&source);
                return Err(AppError::with_message(
                    ErrorCode::RustupUploadVolumeInvalid,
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
    /// 该文件都会被删除或改名为最终文件。
    pub async fn upload_volume(
        &self,
        upload_id: &str,
        volume_index: i32,
        file_name: &str,
        source: std::path::PathBuf,
    ) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id = upload_id.to_owned();
        let file_name = file_name.to_owned();
        tokio::task::spawn_blocking(move || {
            store_volume(&storage, &upload_id, volume_index, &file_name, &source)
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
        if !completing_sessions()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(upload_id.to_owned())
        {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadIncomplete,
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
                remove_completing(upload_id);
                tracing::error!(%error, upload_id, "创建 rustup 导入任务失败");
                return Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "提交 rustup 导入任务失败，请重试",
                ));
            }
        };
        self.dispatch(job.id, upload_id.to_owned()).await;
        Ok(JobView::from_model(&job))
    }

    /// 后台执行会话导入任务，从任务参数里取 uploadId。
    pub async fn run_queued_job(&self, job_id: i64) {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let job = match lifecycle.require_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::error!(%error, job_id, "查询 rustup 导入任务失败");
                return;
            }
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
                .mark_pending_failed(job_id, "rustup 导入任务缺少 uploadId")
                .await;
            return;
        };
        self.run_complete(job_id, upload_id).await;
    }

    /// 执行导入并落地任务状态。
    pub async fn run_complete(&self, job_id: i64, upload_id: String) {
        let result = self.run_complete_inner(job_id, &upload_id).await;
        remove_completing(&upload_id);
        if let Err(error) = result {
            tracing::error!(%error, job_id, upload_id, "rustup 仓库多卷包导入失败");
            let lifecycle = JobLifecycle::new(self.db.clone());
            let message = error.message().to_owned();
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

    /// 投递后台任务：优先走任务队列，未启用时直接 spawn。
    async fn dispatch(&self, job_id: i64, upload_id: String) {
        if let Some(queue) = self.queue.as_ref()
            && queue
                .submit(JobTask::new(job_id, JobType::RustupImport))
                .is_ok()
        {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                let service = self.clone();
                handle.spawn(async move { service.run_complete(job_id, upload_id).await });
            }
            Err(error) => {
                tracing::error!(%error, job_id, "后台 rustup 导入任务无法提交");
                remove_completing(&upload_id);
                let lifecycle = JobLifecycle::new(self.db.clone());
                let _ = lifecycle
                    .mark_pending_failed(job_id, "提交 rustup 导入任务失败，请重试")
                    .await;
            }
        }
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

/// 校验多卷清单，语义。
pub fn validate_upload_manifest(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<(), AppError> {
    if manifest.format != MULTIVOLUME_FORMAT || manifest.version != MULTIVOLUME_VERSION {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadManifestInvalid,
            "多卷 manifest 不合法",
        ));
    }
    if manifest.max_volume_size_bytes <= 0
        || manifest.total_volumes <= 0
        || manifest.volumes.is_empty()
        || manifest.total_volumes as usize != manifest.volumes.len()
    {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadManifestInvalid,
            "多卷 manifest 不合法",
        ));
    }
    let mut indexes: BTreeSet<i32> = BTreeSet::new();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for volume in &manifest.volumes {
        let valid = volume.volume_index >= 0
            && volume.volume_index < manifest.total_volumes
            && is_safe_export_file_name(&volume.file_name)
            && volume.size_bytes > 0
            && is_sha256_hex(&volume.sha256);
        if !valid {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadManifestInvalid,
                "多卷 manifest 条目不合法",
            ));
        }
        if !indexes.insert(volume.volume_index) || !names.insert(volume.file_name.as_str()) {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadManifestInvalid,
                "多卷 manifest 条目不合法",
            ));
        }
    }
    if indexes.len() != manifest.total_volumes as usize {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadManifestInvalid,
            "多卷 manifest 卷索引不连续",
        ));
    }
    Ok(())
}

fn create_session_files(
    storage: &LocalStorage,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    selection: Option<&RustupRepositoryImportSelection>,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest_bytes = serde_json::to_vec(manifest).map_err(json_error)?;
    let selection_bytes = match selection {
        Some(value) => serde_json::to_vec(value).map_err(json_error)?,
        None => Vec::new(),
    };
    let upload_id = build_upload_id(&manifest_bytes, &selection_bytes);
    let directory = session_dir(storage, &upload_id)?;
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    let manifest_path = directory.join(SESSION_MANIFEST_FILE);
    if !manifest_path.is_file() {
        write_atomic(&manifest_path, &manifest_bytes)?;
    }
    if selection.is_some() {
        let selection_path = directory.join(SESSION_SELECTION_FILE);
        if !selection_path.is_file() {
            write_atomic(&selection_path, &selection_bytes)?;
        }
    }
    let uploaded_volumes = uploaded_volumes(storage, &upload_id, manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id,
        uploaded_volumes,
    })
}

fn store_volume(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    file_name: &str,
    source: &Path,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let expected = expected_volume(&manifest, volume_index)?;
    if file_name.trim() != expected.file_name {
        let _ = fs::remove_file(source);
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeInvalid,
            "卷文件名或内容不合法",
        ));
    }
    // 路由层已把请求体直接流式写进会话目录，这里只剩「校验 + 改名」，
    // 不会再像临时目录方案那样把整卷复制第二遍。
    commit_volume(storage, upload_id, &manifest, volume_index, source)
}

/// 校验暂存卷并原子改名就位，整卷直传与分片合并共用。
fn commit_volume(
    storage: &LocalStorage,
    upload_id: &str,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    volume_index: i32,
    source: &Path,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let expected = expected_volume(manifest, volume_index)?;
    let metadata = match fs::metadata(source) {
        Ok(value) => value,
        Err(error) => return Err(io_error(source, error)),
    };
    if metadata.len() == 0 || metadata.len() as i64 != expected.size_bytes {
        let _ = fs::remove_file(source);
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeChecksumMismatch,
            "分卷大小或 SHA-256 校验失败",
        ));
    }
    let sha256 = match digest_file(source) {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(source);
            return Err(error);
        }
    };
    if !sha256.eq_ignore_ascii_case(expected.sha256.trim()) {
        let _ = fs::remove_file(source);
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeChecksumMismatch,
            "分卷大小或 SHA-256 校验失败",
        ));
    }
    let target = volume_path(storage, upload_id, volume_index)?;
    let source_file = match fs::File::open(source) {
        Ok(file) => file,
        Err(error) => {
            let _ = fs::remove_file(source);
            return Err(io_error(source, error));
        }
    };
    // 落盘数据可能还在页缓存里，改名之前先 fsync，避免断电后得到一个长度对、
    // 内容为空洞的 "已上传" 分卷。
    if let Err(error) = source_file.sync_all() {
        let _ = fs::remove_file(source);
        return Err(io_error(source, error));
    }
    drop(source_file);
    if let Err(error) = fs::rename(source, &target) {
        let _ = fs::remove_file(source);
        return Err(io_error(&target, error));
    }
    touch_session(storage, upload_id, manifest)?;
    let uploaded_volumes = uploaded_volumes(storage, upload_id, manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id: upload_id.to_owned(),
        uploaded_volumes,
    })
}

/// 落定单个分片：`volumes/{index}.tar.part.{chunkIndex}`。
fn store_volume_chunk(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    chunk_index: i32,
    source: &Path,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    if chunk_index < 0 {
        let _ = fs::remove_file(source);
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeInvalid,
            "分片索引不合法",
        ));
    }
    let manifest = read_session_manifest(storage, upload_id)?;
    expected_volume(&manifest, volume_index)?;
    let target = volume_chunk_path(storage, upload_id, volume_index, chunk_index)?;
    if let Err(error) = move_file_into_place(source, &target) {
        let _ = fs::remove_file(source);
        return Err(error);
    }
    touch_session(storage, upload_id, &manifest)?;
    let uploaded_volumes = uploaded_volumes(storage, upload_id, &manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id: upload_id.to_owned(),
        uploaded_volumes,
    })
}

/// 合并某卷的全部分片：写入暂存名后走统一的校验与就位流程。
fn merge_volume_chunks(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let expected = expected_volume(&manifest, volume_index)?;
    let chunks = uploaded_volume_chunks(storage, upload_id, volume_index)?;
    if chunks.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadIncomplete,
            "分卷分片未上传完整",
        ));
    }
    for (position, chunk) in chunks.iter().enumerate() {
        if chunk.index != position as i32 {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadIncomplete,
                "分卷分片未上传完整",
            ));
        }
    }
    let total: i64 = chunks.iter().map(|chunk| chunk.size_bytes).sum();
    if total != expected.size_bytes {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadIncomplete,
            "分卷分片未上传完整",
        ));
    }
    let staging = volume_staging_file(storage, upload_id, volume_index)?;
    let merged = (|| -> Result<(), AppError> {
        let mut target = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&staging)
            .map_err(|error| io_error(&staging, error))?;
        for chunk in &chunks {
            let mut source =
                fs::File::open(&chunk.path).map_err(|error| io_error(&chunk.path, error))?;
            std::io::copy(&mut source, &mut target).map_err(|error| io_error(&staging, error))?;
        }
        target.sync_all().map_err(|error| io_error(&staging, error))
    })();
    if let Err(error) = merged {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    let response = match commit_volume(storage, upload_id, &manifest, volume_index, &staging) {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(&staging);
            return Err(error);
        }
    };
    discard_volume_chunks(storage, upload_id, volume_index)?;
    Ok(response)
}

/// 删除某卷的全部分片文件，返回会话的最新状态。
fn discard_volume_chunks(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    expected_volume(&manifest, volume_index)?;
    for chunk in uploaded_volume_chunks(storage, upload_id, volume_index)? {
        let _ = fs::remove_file(&chunk.path);
    }
    let uploaded_volumes = uploaded_volumes(storage, upload_id, &manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id: upload_id.to_owned(),
        uploaded_volumes,
    })
}

/// 已落盘分片及其字节数。
struct VolumeChunk {
    index: i32,
    path: PathBuf,
    size_bytes: i64,
}

/// 列出某卷已落盘的分片，按索引升序；暂存名 `part.tmp-*` 不算分片。
fn uploaded_volume_chunks(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<Vec<VolumeChunk>, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let prefix = format!("{volume_index}{VOLUME_SUFFIX}.{VOLUME_PART_SUFFIX}.");
    let mut chunks = Vec::new();
    let entries = fs::read_dir(&directory).map_err(|error| io_error(&directory, error))?;
    for entry in entries {
        let entry = match entry {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "读取 rustup 分卷分片目录失败");
                continue;
            }
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Ok(index) = suffix.parse::<i32>() else {
            continue;
        };
        let path = entry.path();
        let metadata = match fs::metadata(&path) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if !metadata.is_file() {
            continue;
        }
        chunks.push(VolumeChunk {
            index,
            path,
            size_bytes: metadata.len() as i64,
        });
    }
    chunks.sort_by_key(|chunk| chunk.index);
    Ok(chunks)
}

/// 某卷某个分片的落盘路径。
fn volume_chunk_path(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    chunk_index: i32,
) -> Result<PathBuf, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    Ok(directory.join(format!(
        "{volume_index}{VOLUME_SUFFIX}.{VOLUME_PART_SUFFIX}.{chunk_index}"
    )))
}

/// 分配整卷暂存文件名，`part.tmp-` 后缀不会被分片列表误识别。
fn volume_staging_file(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<PathBuf, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    Ok(directory.join(format!(
        "{volume_index}{VOLUME_SUFFIX}.{VOLUME_PART_SUFFIX}.tmp-{}",
        uuid::Uuid::new_v4()
    )))
}

/// 把上传落盘的临时文件移动到目标位置；跨文件系统时退化为复制后删除。
fn move_file_into_place(source: &Path, target: &Path) -> Result<(), AppError> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            let staging = target.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
            let copied = fs::copy(source, &staging)
                .map_err(|error| io_error(&staging, error))
                .and_then(|_| {
                    fs::rename(&staging, target).map_err(|error| io_error(target, error))
                });
            let _ = fs::remove_file(source);
            if let Err(error) = copied {
                let _ = fs::remove_file(&staging);
                return Err(error);
            }
            Ok(())
        }
        Err(error) => Err(io_error(target, error)),
    }
}

/// 取清单中指定索引的卷元数据。
fn expected_volume(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    volume_index: i32,
) -> Result<&super::RustupRepositoryV2VolumeMetadata, AppError> {
    manifest
        .volumes
        .iter()
        .find(|volume| volume.volume_index == volume_index)
        .ok_or_else(|| AppError::with_message(ErrorCode::RustupUploadVolumeInvalid, "卷索引不合法"))
}

/// 顺序读取文件计算 SHA-256。
///
/// 上传已经由路由层流式落盘，若在写入时顺带摘要就必须把写入器下沉到 rsp-api；
/// 这里改为对落盘结果顺序读一遍，代价是一次顺序读，换掉的是整卷第二遍写盘。
fn digest_file(path: &Path) -> Result<String, AppError> {
    const BUFFER_SIZE: usize = 1024 * 1024;
    let mut file = fs::File::open(path).map_err(|error| io_error(path, error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; BUFFER_SIZE];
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

/// 会话内某卷的最终落盘路径。
fn volume_path(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<PathBuf, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    Ok(directory.join(format!("{volume_index}{VOLUME_SUFFIX}")))
}

/// 从会话集合里移除完成标记。
fn remove_completing(upload_id: &str) {
    completing_sessions()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(upload_id);
}

/// 任务标题里展示的短会话 ID。
fn short_upload_id(upload_id: &str) -> &str {
    upload_id.get(..12).unwrap_or(upload_id)
}

/// 构造导入进度上报闭包：把「已完成卷数 / 总卷数」映射到任务进度 20..=95。
///
/// 导入主体是阻塞解析，回调只做一次 spawn，并用 `AtomicI32` 按 3% 节流。
fn import_progress_reporter(
    db: DatabaseConnection,
    job_id: i64,
) -> super::importer::ImportProgressFn {
    let last = Arc::new(AtomicI32::new(20));
    Arc::new(move |completed: i64, total: i64| {
        if total <= 0 {
            return;
        }
        let ratio = (completed as f64 / total as f64).clamp(0.0, 1.0);
        let progress = 20 + (ratio * 75.0) as i32;
        if progress < last.load(Ordering::Relaxed) + 3 {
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
                tracing::warn!(%error, job_id, "更新 rustup 导入进度失败");
            }
        });
    })
}

/// 提交阶段从会话目录整理出的导入入参。
struct PreparedComplete {
    /// 多卷清单路径。
    manifest_path: PathBuf,
    /// 分卷清单：含 manifest 记录的文件名与本地落盘路径。
    volume_paths: Vec<(String, PathBuf)>,
    /// 可选导入筛选条件。
    selection: Option<RustupRepositoryImportSelection>,
}

fn prepare_complete(storage: &LocalStorage, upload_id: &str) -> Result<PreparedComplete, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let manifest_path = session_manifest_path(storage, upload_id)?;
    let mut volume_paths = Vec::with_capacity(manifest.volumes.len());
    for volume in &manifest.volumes {
        let path = session_dir(storage, upload_id)?
            .join(VOLUMES_DIR)
            .join(format!("{}{VOLUME_SUFFIX}", volume.volume_index));
        if !path.is_file() {
            return Err(AppError::with_message(
                ErrorCode::RustupUploadIncomplete,
                "分卷未全部上传",
            ));
        }
        // 会话落盘名是 index.tar，导入侧按 manifest 记录的文件名匹配分卷，
        // 因此这里必须把原始文件名一并带回。
        volume_paths.push((volume.file_name.trim().to_owned(), path));
    }
    touch_session(storage, upload_id, &manifest)?;
    let selection = read_session_selection(storage, upload_id)?;
    Ok(PreparedComplete {
        manifest_path,
        volume_paths,
        selection,
    })
}

fn read_session_manifest(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<RustupRepositoryV2MultiVolumeManifest, AppError> {
    validate_upload_id(upload_id)?;
    let path = session_manifest_path(storage, upload_id)?;
    if !path.is_file() {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadNotFound,
            "多卷上传会话不存在",
        ));
    }
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    serde_json::from_slice(&bytes).map_err(|error| {
        tracing::error!(%error, upload_id, "多卷上传会话清单无法解析");
        AppError::with_message(
            ErrorCode::RustupUploadManifestInvalid,
            "多卷 manifest 不合法",
        )
        .with_source(error)
    })
}

fn read_session_selection(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<Option<RustupRepositoryImportSelection>, AppError> {
    let path = session_dir(storage, upload_id)?.join(SESSION_SELECTION_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        tracing::error!(%error, upload_id, "多卷上传会话筛选条件无法解析");
        AppError::with_message(
            ErrorCode::RustupUploadManifestInvalid,
            "多卷 manifest 不合法",
        )
        .with_source(error)
    })
}

fn touch_session(
    storage: &LocalStorage,
    upload_id: &str,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(manifest).map_err(json_error)?;
    write_atomic(&session_manifest_path(storage, upload_id)?, &bytes)
}

fn uploaded_volumes(
    storage: &LocalStorage,
    upload_id: &str,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<Vec<i32>, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    let mut uploaded = Vec::new();
    for volume in &manifest.volumes {
        let path = directory.join(format!("{}{VOLUME_SUFFIX}", volume.volume_index));
        if let Ok(metadata) = fs::metadata(&path)
            && metadata.is_file()
            && metadata.len() as i64 == volume.size_bytes
        {
            uploaded.push(volume.volume_index);
        }
    }
    Ok(uploaded)
}

fn remove_session(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let directory = session_dir(storage, upload_id)?;
    if !directory.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&directory).map_err(|error| io_error(&directory, error))
}

fn cleanup_expired(storage: &LocalStorage, ttl: Duration) -> Result<usize, AppError> {
    let root = storage.resolve(Path::new(MULTIVOLUME_UPLOAD_ROOT))?;
    if !root.is_dir() {
        return Ok(0);
    }
    let now = SystemTime::now();
    let mut removed = 0usize;
    let entries = fs::read_dir(&root).map_err(|error| io_error(&root, error))?;
    for entry in entries {
        let entry = match entry {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "读取 rustup 多卷上传会话目录失败");
                continue;
            }
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest_path = path.join(SESSION_MANIFEST_FILE);
        let modified = match fs::metadata(&manifest_path).and_then(|meta| meta.modified()) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let expired = match now.duration_since(modified) {
            Ok(elapsed) => elapsed > ttl,
            Err(_) => false,
        };
        if !expired {
            continue;
        }
        match fs::remove_dir_all(&path) {
            Ok(()) => removed += 1,
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "删除过期多卷上传会话失败")
            }
        }
    }
    Ok(removed)
}

fn session_dir(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    storage.resolve(&Path::new(MULTIVOLUME_UPLOAD_ROOT).join(upload_id))
}

fn session_manifest_path(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?.join(SESSION_MANIFEST_FILE))
}

/// 校验上传会话 ID 必须是 64 位小写十六进制。
fn validate_upload_id(upload_id: &str) -> Result<(), AppError> {
    if !is_sha256_hex(upload_id) || upload_id.chars().any(|value| value.is_ascii_uppercase()) {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadIdInvalid,
            "多卷上传会话 ID 不合法",
        ));
    }
    Ok(())
}

fn build_upload_id(manifest_bytes: &[u8], selection_bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(manifest_bytes);
    digest.update(selection_bytes);
    hex::encode(digest.finalize())
}

fn write_atomic(path: &Path, body: &[u8]) -> Result<(), AppError> {
    let temp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4()));
    if let Err(error) = fs::write(&temp, body) {
        let _ = fs::remove_file(&temp);
        return Err(io_error(&temp, error));
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(io_error(path, error));
    }
    Ok(())
}

fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(path = %path.display(), %error, "rustup 多卷上传文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(%error, "rustup 多卷上传 JSON 序列化失败");
    AppError::with_message(
        ErrorCode::RustupUploadManifestInvalid,
        "多卷 manifest 不合法",
    )
    .with_source(error)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(%error, "rustup 多卷上传阻塞任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
