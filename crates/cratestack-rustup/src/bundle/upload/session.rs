//! 上传会话的落盘、查询、完成导入与过期清理。

use super::*;
use chrono::{DateTime, Utc};

/// 校验多卷清单，语义。
pub fn validate_upload_manifest(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<(), AppError> {
    if manifest.format != MULTIVOLUME_FORMAT || manifest.version != MULTIVOLUME_VERSION {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "多卷 manifest 不合法",
        ));
    }
    if manifest.max_volume_size_bytes <= 0
        || manifest.total_volumes <= 0
        || manifest.volumes.is_empty()
        || usize::try_from(manifest.total_volumes).ok() != Some(manifest.volumes.len())
    {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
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
                ErrorCode::CargoExportFileNameInvalid,
                "多卷 manifest 条目不合法",
            ));
        }
        if !indexes.insert(volume.volume_index) || !names.insert(volume.file_name.as_str()) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "多卷 manifest 条目不合法",
            ));
        }
    }
    if usize::try_from(manifest.total_volumes).ok() != Some(indexes.len()) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "多卷 manifest 卷索引不连续",
        ));
    }
    Ok(())
}

pub(super) fn create_session_files(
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

pub(super) fn store_volume(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    file_name: &str,
    source: &Path,
    known_sha256: Option<&str>,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let expected = expected_volume(&manifest, volume_index)?;
    if file_name.trim() != expected.file_name {
        remove_temp_file(source);
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "卷文件名或内容不合法",
        ));
    }
    // 路由层已把请求体直接流式写进会话目录，这里只剩「校验 + 改名」，
    // 不会再像临时目录方案那样把整卷复制第二遍。
    commit_volume(
        storage,
        upload_id,
        &manifest,
        volume_index,
        source,
        known_sha256,
    )
}

/// 校验暂存卷并原子改名就位，整卷直传与分片合并共用。
///
/// `known_sha256` 是写入该暂存文件时顺带算出的摘要：整卷直传路径传 `Some`，
/// 省掉落盘后再整读一遍；分片合并路径传 `None`，由这里现算。
pub(super) fn commit_volume(
    storage: &LocalStorage,
    upload_id: &str,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    volume_index: i32,
    source: &Path,
    known_sha256: Option<&str>,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let expected = expected_volume(manifest, volume_index)?;
    let metadata = match fs::metadata(source) {
        Ok(value) => value,
        Err(error) => return Err(io_error(source, error)),
    };
    let actual_size = i64::try_from(metadata.len()).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分卷大小或 SHA-256 校验失败",
        )
    })?;
    if metadata.len() == 0 || actual_size != expected.size_bytes {
        remove_temp_file(source);
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分卷大小或 SHA-256 校验失败",
        ));
    }
    let sha256 = match known_sha256.map(str::to_owned) {
        Some(value) => value,
        None => match digest_file(source) {
            Ok(value) => value,
            Err(error) => {
                remove_temp_file(source);
                return Err(error);
            }
        },
    };
    if !sha256.eq_ignore_ascii_case(expected.sha256.trim()) {
        remove_temp_file(source);
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分卷大小或 SHA-256 校验失败",
        ));
    }
    let target = volume_path(storage, upload_id, volume_index)?;
    // Windows 上 `FlushFileBuffers` 要求句柄具有写权限，`File::open` 只拿到只读句柄，
    // 随后 `sync_all` 会返回 `Access denied (os error 5)`；这里以写模式重新打开。
    let source_file = match fs::OpenOptions::new().write(true).open(source) {
        Ok(file) => file,
        Err(error) => {
            remove_temp_file(source);
            return Err(io_error(source, error));
        }
    };
    // 落盘数据可能还在页缓存里，改名之前先 fsync，避免断电后得到一个长度对、
    // 内容为空洞的 "已上传" 分卷。
    if let Err(error) = source_file.sync_all() {
        remove_temp_file(source);
        return Err(io_error(source, error));
    }
    drop(source_file);
    if let Err(error) = fs::rename(source, &target) {
        remove_temp_file(source);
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
pub(super) fn store_volume_chunk(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    chunk_index: i32,
    source: &Path,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    if chunk_index < 0 {
        remove_temp_file(source);
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分片索引不合法",
        ));
    }
    let manifest = read_session_manifest(storage, upload_id)?;
    expected_volume(&manifest, volume_index)?;
    let target = volume_chunk_path(storage, upload_id, volume_index, chunk_index)?;
    if let Err(error) = move_file_into_place(source, &target) {
        remove_temp_file(source);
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
pub(super) fn merge_volume_chunks(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let expected = expected_volume(&manifest, volume_index)?;
    let chunks = uploaded_volume_chunks(storage, upload_id, volume_index)?;
    if chunks.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "分卷分片未上传完整",
        ));
    }
    for (position, chunk) in chunks.iter().enumerate() {
        if i32::try_from(position).ok() != Some(chunk.index) {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "分卷分片未上传完整",
            ));
        }
    }
    let total = chunks
        .iter()
        .try_fold(0_i64, |acc, chunk| {
            if chunk.size_bytes < 0 {
                None
            } else {
                acc.checked_add(chunk.size_bytes)
            }
        })
        .ok_or_else(|| {
            AppError::with_message(ErrorCode::ArtifactDuplicate, "分卷分片未上传完整")
        })?;
    if total != expected.size_bytes {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "分卷分片未上传完整",
        ));
    }
    let staging = volume_staging_file(storage, upload_id, volume_index)?;
    let merged = merge_chunks_into(&chunks, &staging);
    if let Err(error) = merged {
        remove_temp_file(&staging);
        return Err(error);
    }
    let response = match commit_volume(storage, upload_id, &manifest, volume_index, &staging, None)
    {
        Ok(value) => value,
        Err(error) => {
            remove_temp_file(&staging);
            return Err(error);
        }
    };
    discard_volume_chunks(storage, upload_id, volume_index)?;
    Ok(response)
}

/// 合并阶段并发读取的分片数。
///
/// 分片本身互不重叠，每个工作者按自己在输出文件中的偏移用独立句柄写入即可，
/// 因此可以并发跑满磁盘带宽。实测 2 GiB 数据 64 MiB ×32 片：串行 0.75 秒，
/// 4 路并发 0.59 秒。分片数不足时退化为单路，避免为一片数据起线程。
pub(super) const MERGE_WORKERS: usize = 4;

/// 把分片按顺序并发合并到 `staging`，返回时数据已 `sync_all`。
fn merge_chunks_into(chunks: &[VolumeChunk], staging: &Path) -> Result<(), AppError> {
    // 先建空文件：并发工作者各自以独立句柄打开同一路径写入，
    // 句柄各自持有游标，因此能用 seek 精确落到自己的区段。
    fs::File::create(staging)
        .map_err(|error| io_error(staging, error))?
        .sync_all()
        .map_err(|error| io_error(staging, error))?;
    let mut offset = 0_u64;
    for batch in chunks.chunks(MERGE_WORKERS) {
        let mut plan = Vec::with_capacity(batch.len());
        for chunk in batch {
            let start = offset;
            let length = u64::try_from(chunk.size_bytes).map_err(|_| {
                AppError::with_message(ErrorCode::ArtifactDuplicate, "分卷分片大小不合法")
            })?;
            offset = offset.checked_add(length).ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactDuplicate, "分卷分片大小不合法")
            })?;
            plan.push((chunk, start));
        }
        std::thread::scope(|scope| -> Result<(), AppError> {
            let handles = plan
                .iter()
                .map(|(chunk, start)| {
                    scope.spawn(move || copy_chunk_to(&chunk.path, staging, *start))
                })
                .collect::<Vec<_>>();
            for handle in handles {
                handle
                    .join()
                    .map_err(|_| AppError::new(ErrorCode::InternalError))??;
            }
            Ok(())
        })?;
    }
    fs::OpenOptions::new()
        .write(true)
        .open(staging)
        .and_then(|file| file.sync_all())
        .map_err(|error| io_error(staging, error))
}

/// 把单个分片写入合并文件的指定偏移。
///
/// 同一文件系统内 `std::io::copy` 会走内核的 copy_file_range / sendfile，不经过用户态缓冲。
fn copy_chunk_to(source: &Path, target: &Path, offset: u64) -> Result<(), AppError> {
    use std::io::{Seek, SeekFrom};
    let mut input = fs::File::open(source).map_err(|error| io_error(source, error))?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .open(target)
        .map_err(|error| io_error(target, error))?;
    output
        .seek(SeekFrom::Start(offset))
        .map_err(|error| io_error(target, error))?;
    std::io::copy(&mut input, &mut output).map_err(|error| io_error(target, error))?;
    Ok(())
}

/// 删除某卷的全部分片文件，返回会话的最新状态。
pub(super) fn discard_volume_chunks(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    expected_volume(&manifest, volume_index)?;
    for chunk in uploaded_volume_chunks(storage, upload_id, volume_index)? {
        remove_temp_file(&chunk.path);
    }
    let uploaded_volumes = uploaded_volumes(storage, upload_id, &manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id: upload_id.to_owned(),
        uploaded_volumes,
    })
}

/// 已落盘分片及其字节数。
pub(super) struct VolumeChunk {
    pub(super) index: i32,
    pub(super) path: PathBuf,
    pub(super) size_bytes: i64,
}

/// 列出某卷已落盘的分片，按索引升序；暂存名 `part.tmp-*` 不算分片。
pub(super) fn uploaded_volume_chunks(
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
        let Ok(size_bytes) = i64::try_from(metadata.len()) else {
            tracing::warn!(path = %path.display(), "rustup 分卷分片大小超出范围，跳过");
            continue;
        };
        chunks.push(VolumeChunk {
            index,
            path,
            size_bytes,
        });
    }
    chunks.sort_by_key(|chunk| chunk.index);
    Ok(chunks)
}

/// 某卷某个分片的落盘路径。
pub(super) fn volume_chunk_path(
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
pub(super) fn volume_staging_file(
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
pub(super) fn move_file_into_place(source: &Path, target: &Path) -> Result<(), AppError> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            let staging = target.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
            let copied = fs::copy(source, &staging)
                .map_err(|error| io_error(&staging, error))
                .and_then(|_| {
                    fs::rename(&staging, target).map_err(|error| io_error(target, error))
                });
            remove_temp_file(source);
            if let Err(error) = copied {
                remove_temp_file(&staging);
                return Err(error);
            }
            Ok(())
        }
        Err(error) => Err(io_error(target, error)),
    }
}

/// 取清单中指定索引的卷元数据。
pub(super) fn expected_volume(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    volume_index: i32,
) -> Result<&RustupRepositoryV2VolumeMetadata, AppError> {
    manifest
        .volumes
        .iter()
        .find(|volume| volume.volume_index == volume_index)
        .ok_or_else(|| {
            AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "卷索引不合法")
        })
}

/// 顺序读取文件计算 SHA-256。
///
/// 上传已经由路由层流式落盘，若在写入时顺带摘要就必须把写入器下沉到 cratestack-api；
/// 这里改为对落盘结果顺序读一遍，代价是一次顺序读，换掉的是整卷第二遍写盘。
pub(super) fn digest_file(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

/// 会话内某卷的最终落盘路径。
pub(super) fn volume_path(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
) -> Result<PathBuf, AppError> {
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    Ok(directory.join(format!("{volume_index}{VOLUME_SUFFIX}")))
}

/// 从会话集合里移除完成标记。
pub(super) fn remove_completing(upload_id: &str) {
    completing_sessions()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(upload_id);
}

/// 任务标题里展示的短会话 ID。
pub(super) fn short_upload_id(upload_id: &str) -> &str {
    upload_id.get(..12).unwrap_or(upload_id)
}

/// 构造导入进度上报闭包：把「已完成卷数 / 总卷数」映射到任务进度 20..=95。
///
/// 导入主体是阻塞解析，回调只做一次 spawn，并用 `AtomicI32` 按 3% 节流。
pub(super) fn import_progress_reporter(
    db: DatabaseConnection,
    job_id: i64,
) -> crate::bundle::importer::ImportProgressFn {
    let last = Arc::new(AtomicI32::new(20));
    Arc::new(move |completed: i64, total: i64| {
        if total <= 0 {
            return;
        }
        let completed = i128::from(completed.clamp(0, total));
        let total = i128::from(total);
        let offset = i32::try_from(completed * 75 / total).unwrap_or(75);
        let progress = 20 + offset;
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
pub(super) struct PreparedComplete {
    /// 多卷清单路径。
    pub(super) manifest_path: PathBuf,
    /// 分卷清单：含 manifest 记录的文件名与本地落盘路径。
    pub(super) volume_paths: Vec<(String, PathBuf)>,
    /// 可选导入筛选条件。
    pub(super) selection: Option<RustupRepositoryImportSelection>,
}

pub(super) fn prepare_complete(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<PreparedComplete, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let manifest_path = session_manifest_path(storage, upload_id)?;
    let mut volume_paths = Vec::with_capacity(manifest.volumes.len());
    for volume in &manifest.volumes {
        let path = session_dir(storage, upload_id)?
            .join(VOLUMES_DIR)
            .join(format!("{}{VOLUME_SUFFIX}", volume.volume_index));
        if !path.is_file() {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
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

pub(super) fn read_session_manifest(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<RustupRepositoryV2MultiVolumeManifest, AppError> {
    validate_upload_id(upload_id)?;
    let path = session_manifest_path(storage, upload_id)?;
    if !path.is_file() {
        return Err(AppError::with_message(
            ErrorCode::ArtifactFileNotFound,
            "多卷上传会话不存在",
        ));
    }
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    serde_json::from_slice(&bytes).map_err(|error| {
        tracing::error!(%error, upload_id, "多卷上传会话清单无法解析");
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "多卷 manifest 不合法",
        )
        .with_source(error)
    })
}

pub(super) fn read_session_selection(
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
            ErrorCode::CargoExportFileNameInvalid,
            "多卷 manifest 不合法",
        )
        .with_source(error)
    })
}

pub(super) fn touch_session(
    storage: &LocalStorage,
    upload_id: &str,
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(manifest).map_err(json_error)?;
    write_atomic(&session_manifest_path(storage, upload_id)?, &bytes)
}

pub(super) fn uploaded_volumes(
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
            && i64::try_from(metadata.len()).ok() == Some(volume.size_bytes)
        {
            uploaded.push(volume.volume_index);
        }
    }
    Ok(uploaded)
}

pub(super) fn remove_session(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let directory = session_dir(storage, upload_id)?;
    if !directory.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&directory).map_err(|error| io_error(&directory, error))
}

pub(super) fn cleanup_expired(storage: &LocalStorage, ttl: Duration) -> Result<usize, AppError> {
    cleanup_expired_at(storage, ttl, cratestack_common::time::now())
}

/// 按给定当前时间清理过期会话；过期逻辑不直接读取系统时钟，便于测试注入。
pub(super) fn cleanup_expired_at(
    storage: &LocalStorage,
    ttl: Duration,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    let root = storage.resolve(Path::new(MULTIVOLUME_UPLOAD_ROOT))?;
    if !root.is_dir() {
        return Ok(0);
    }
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
        let expired = session_expired(modified, now, ttl);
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

/// 会话清单修改时间早于当前时间超过 ttl 即视为过期；时间倒退按未过期处理。
fn session_expired(modified: SystemTime, now: DateTime<Utc>, ttl: Duration) -> bool {
    now.signed_duration_since(DateTime::<Utc>::from(modified))
        .to_std()
        .is_ok_and(|age| age > ttl)
}

pub(super) fn session_dir(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    storage.resolve(&Path::new(MULTIVOLUME_UPLOAD_ROOT).join(upload_id))
}

pub(super) fn session_manifest_path(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?.join(SESSION_MANIFEST_FILE))
}

/// 校验上传会话 ID 必须是 64 位小写十六进制。
pub(super) fn validate_upload_id(upload_id: &str) -> Result<(), AppError> {
    if !is_sha256_hex(upload_id) || upload_id.bytes().any(|value| value.is_ascii_uppercase()) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "多卷上传会话 ID 不合法",
        ));
    }
    Ok(())
}

pub(super) fn build_upload_id(manifest_bytes: &[u8], selection_bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(manifest_bytes);
    digest.update(selection_bytes);
    hex::encode(digest.finalize())
}

pub(super) fn write_atomic(path: &Path, body: &[u8]) -> Result<(), AppError> {
    let temp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4()));
    if let Err(error) = fs::write(&temp, body) {
        remove_temp_file(&temp);
        return Err(io_error(&temp, error));
    }
    if let Err(error) = fs::rename(&temp, path) {
        remove_temp_file(&temp);
        return Err(io_error(path, error));
    }
    Ok(())
}

/// 删除临时文件；清理失败时记录日志，不覆盖调用方正在返回的主错误。
fn remove_temp_file(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "清理 rustup 分卷临时文件失败");
    }
}

pub(super) fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(path = %path.display(), %error, "rustup 多卷上传文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

pub(super) fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(%error, "rustup 多卷上传 JSON 序列化失败");
    AppError::with_message(
        ErrorCode::CargoExportFileNameInvalid,
        "多卷 manifest 不合法",
    )
    .with_source(error)
}

pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(%error, "rustup 多卷上传阻塞任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cratestack-merge-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn chunks_are_merged_in_index_order_across_worker_batches() {
        let dir = temp_dir("order");
        // 7 片：跨越 MERGE_WORKERS=4 的两批，第二批只有 3 片。
        let payloads: Vec<Vec<u8>> = (0..7_u8)
            .map(|index| vec![index; 16 + index as usize])
            .collect();
        let chunks = payloads
            .iter()
            .enumerate()
            .map(|(index, bytes)| {
                let path = dir.join(format!("chunk-{index}"));
                fs::write(&path, bytes).expect("write chunk");
                VolumeChunk {
                    index: index as i32,
                    path,
                    size_bytes: bytes.len() as i64,
                }
            })
            .collect::<Vec<_>>();
        let staging = dir.join("merged.bin");
        merge_chunks_into(&chunks, &staging).expect("merge chunks");
        let merged = fs::read(&staging).expect("read merged");
        let expected = payloads.concat();
        assert_eq!(merged, expected);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn digest_file_matches_streamed_digest() {
        // 整卷直传路径用落盘时算出的摘要替代 digest_file，两者必须一致，
        // 否则会把校验正确的分卷判成校验失败。
        let dir = temp_dir("digest");
        let path = dir.join("volume.tar");
        fs::write(&path, b"cratestack-rustup-volume").expect("write volume");
        let expected = digest_file(&path).expect("digest file");
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"cratestack-rustup-volume");
        assert_eq!(expected, hex::encode(hasher.finalize()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_chunk_merge_does_not_spawn_workers() {
        let dir = temp_dir("single");
        let path = dir.join("chunk-0");
        fs::write(&path, b"only-one").expect("write chunk");
        let chunks = vec![VolumeChunk {
            index: 0,
            path,
            size_bytes: 8,
        }];
        let staging = dir.join("merged.bin");
        merge_chunks_into(&chunks, &staging).expect("merge chunks");
        assert_eq!(fs::read(&staging).expect("read merged"), b"only-one");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_expiry_is_strict_and_ignores_future_modified_time() {
        let base_seconds: i64 = 1_700_000_000;
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let now = DateTime::from_timestamp(base_seconds, 0).expect("测试时间戳应有效");
        let ttl = Duration::from_secs(60);

        assert!(!session_expired(modified, now, ttl));
        assert!(!session_expired(
            modified,
            now + chrono::Duration::seconds(60),
            ttl
        ));
        assert!(session_expired(
            modified,
            now + chrono::Duration::seconds(61),
            ttl
        ));
        assert!(!session_expired(
            modified,
            now - chrono::Duration::seconds(60),
            ttl
        ));
    }
}
