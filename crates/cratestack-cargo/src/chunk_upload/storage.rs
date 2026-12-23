//! 分片上传的清单、分片落盘、合并与清理等纯文件操作。
//!
//! 全部为阻塞调用，由 `mod.rs` 的异步方法包在 `tokio::task::spawn_blocking` 中执行。

use super::*;

/// 清单写入锁：并发分片会同时读写同一份 manifest.json。
///
/// 用全局锁而非按会话加锁：临界区只是「读 JSON + 插入索引 + 原子 rename」，
/// 微秒级，且分片拷贝与摘要计算都在锁外，不会互相拖慢。
pub(super) fn lock_manifest() -> std::sync::MutexGuard<'static, ()> {
    static MANIFEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    MANIFEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

pub(super) fn lock_completing() -> std::sync::MutexGuard<'static, HashSet<String>> {
    match completing_uploads().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(super) fn remove_completing(upload_id: &str) {
    lock_completing().remove(upload_id);
}

/// 校验会话 ID 只包含安全字符。
pub(super) fn validate_upload_id(upload_id: &str) -> Result<(), AppError> {
    if upload_id.is_empty()
        || !upload_id
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'.' | b'_' | b'-'))
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(())
}

pub(super) fn normalize_file_name(value: Option<&str>) -> Result<String, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
    }
    let name = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
    }
    Ok(name.to_owned())
}

pub(super) fn normalize_sha256(value: Option<&str>) -> Result<Option<String>, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Ok(None);
    }
    let lowered = raw.to_ascii_lowercase();
    if !hex::decode(&lowered).is_ok_and(|bytes| bytes.len() == 32) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(Some(lowered))
}

pub(super) fn normalize_repository_kind(value: Option<i32>) -> Result<i32, AppError> {
    let kind = value.ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?;
    if !matches!(kind, 1 | 2) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(kind)
}

pub(super) fn normalize_registry_code(value: Option<&str>) -> Result<Option<String>, AppError> {
    let raw = value.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Ok(None);
    }
    let lowered = raw.to_ascii_lowercase();
    if lowered.len() > 64
        || !lowered.bytes().all(|value| {
            value.is_ascii_lowercase() || value.is_ascii_digit() || matches!(value, b'_' | b'-')
        })
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(Some(lowered))
}

pub(super) fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 由请求参数生成确定性会话 ID。
// 会话 ID 由创建请求的全部关键字段直接决定，签名与请求参数保持一一对应。
#[allow(clippy::too_many_arguments)]
pub(super) fn build_upload_id(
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

/// 分片在合并文件中的起始偏移。
pub(super) fn chunk_offset(
    manifest: &ChunkUploadSessionManifest,
    index: i32,
) -> Result<u64, AppError> {
    let index = u64::try_from(index).map_err(|_| {
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "分片序号不能为负")
    })?;
    index.checked_mul(manifest.chunk_size).ok_or_else(|| {
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "分片偏移超出范围")
    })
}

/// 单分片期望字节数。
pub(super) fn expected_chunk_size(
    manifest: &ChunkUploadSessionManifest,
    index: i32,
) -> Result<u64, AppError> {
    let offset = chunk_offset(manifest, index)?;
    manifest
        .total_size
        .checked_sub(offset)
        .map(|remaining| manifest.chunk_size.min(remaining))
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "分片偏移超出会话大小",
            )
        })
}

pub(super) fn session_dir(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    storage.resolve(&Path::new(CHUNK_UPLOAD_ROOT).join(upload_id))
}

pub(super) fn manifest_path(storage: &LocalStorage, upload_id: &str) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?.join(MANIFEST_FILE))
}

pub(super) fn chunk_path(
    storage: &LocalStorage,
    upload_id: &str,
    index: i32,
) -> Result<PathBuf, AppError> {
    Ok(session_dir(storage, upload_id)?
        .join(CHUNKS_DIR)
        .join(format!("{index}.part")))
}

pub(super) fn create_or_reuse_session(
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

pub(super) fn validate_compatible_request(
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
        return Err(AppError::new(ErrorCode::ArtifactDuplicate));
    }
    Ok(())
}

pub(super) fn read_manifest(
    storage: &LocalStorage,
    upload_id: &str,
) -> Result<ChunkUploadSessionManifest, AppError> {
    validate_upload_id(upload_id)?;
    let path = manifest_path(storage, upload_id)?;
    if !path.is_file() {
        return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
    }
    let bytes = fs::read(&path).map_err(|error| io_error(&path, error))?;
    let manifest: ChunkUploadSessionManifest = serde_json::from_slice(&bytes).map_err(|error| {
        tracing::error!(%error, upload_id, "分片上传会话清单无法解析");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })?;
    if manifest.format != CHUNK_UPLOAD_SESSION_FORMAT
        || manifest.version != CHUNK_UPLOAD_SESSION_VERSION
    {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分片上传会话清单格式不受支持",
        ));
    }
    Ok(manifest)
}

pub(super) fn write_manifest(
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
    if result.is_err()
        && let Err(cleanup) = fs::remove_file(&temp)
        && cleanup.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %temp.display(), error = %cleanup, "清理分片上传清单临时文件失败");
    }
    result
}

pub(super) fn touch_activity(
    storage: &LocalStorage,
    mut manifest: ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionManifest, AppError> {
    manifest.updated_at = cratestack_common::time::now();
    write_manifest(storage, &manifest)?;
    Ok(manifest)
}

pub(super) fn ensure_not_completed(manifest: &ChunkUploadSessionManifest) -> Result<(), AppError> {
    if manifest.completed {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "分片上传已完成",
        ));
    }
    Ok(())
}

/// 已上传分片索引，直接取清单记录（写入时已保证 rename 成功即完整）。
pub(super) fn uploaded_chunks(manifest: &ChunkUploadSessionManifest) -> &[i32] {
    &manifest.uploaded_chunks
}

/// 分片总数，转为 `usize` 供集合长度比较。
fn chunk_count(manifest: &ChunkUploadSessionManifest) -> Result<usize, AppError> {
    usize::try_from(manifest.total_chunks)
        .map_err(|_| AppError::new(ErrorCode::CargoExportFileNameInvalid))
}

/// 把分片索引并入清单的有序集合。
pub(super) fn mark_uploaded(manifest: &mut ChunkUploadSessionManifest, chunk_index: i32) {
    if let Err(position) = manifest.uploaded_chunks.binary_search(&chunk_index) {
        manifest.uploaded_chunks.insert(position, chunk_index);
    }
}

pub(super) fn ensure_all_chunks_uploaded(
    manifest: &ChunkUploadSessionManifest,
) -> Result<(), AppError> {
    if uploaded_chunks(manifest).len() != chunk_count(manifest)? {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "分片未全部上传",
        ));
    }
    Ok(())
}

pub(super) fn to_response(
    manifest: &ChunkUploadSessionManifest,
) -> Result<ChunkUploadSessionResponse, AppError> {
    let uploaded_chunks = uploaded_chunks(manifest).to_vec();
    let uploaded_bytes = uploaded_chunks
        .iter()
        .map(|index| expected_chunk_size(manifest, *index))
        .sum::<Result<u64, AppError>>()?;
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

pub(super) fn store_chunk(
    storage: &LocalStorage,
    upload_id: &str,
    chunk_index: i32,
    source: &std::path::Path,
) -> Result<ChunkUploadPartResponse, AppError> {
    let manifest = read_manifest(storage, upload_id)?;
    ensure_not_completed(&manifest)?;
    if chunk_index < 0 || chunk_index >= manifest.total_chunks {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let source_len = std::fs::metadata(source)
        .map_err(|error| io_error(source, error))?
        .len();
    if source_len == 0 {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let expected = expected_chunk_size(&manifest, chunk_index)?;
    if source_len != expected {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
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
        uploaded_chunks: i32::try_from(uploaded)
            .map_err(|_| AppError::new(ErrorCode::CargoExportFileNameInvalid))?,
        total_chunks: manifest.total_chunks,
    })
}

/// 把已写完的分片文件放到最终位置。
///
/// 同一文件系统内直接 rename（O(1)，不产生额外写入）；跨文件系统时 rename 返回
/// `EXDEV`，退化为「拷到目标目录下的临时文件 + rename」，保证目标路径仍是原子出现。
pub(super) fn move_chunk_into_place(source: &Path, path: &Path) -> Result<(), AppError> {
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
    if result.is_err()
        && let Err(error) = fs::remove_file(&temp)
    {
        tracing::warn!(path = %temp.display(), %error, "清理分片临时文件失败");
    }
    result
}

/// 合并阶段并发读取的分片数。
pub(super) const MERGE_WORKERS: usize = 4;

/// 合并分片为单个离线包并校验大小与摘要。
///
/// 每个分片按自身在输出文件中的偏移并发拷贝（`MERGE_WORKERS` 路），
/// 不再用单线程 1 MiB 缓冲串行搬运。摘要只在请求声明了 `sha256` 时对合并结果再顺序读一遍：
/// SHA-256 无法分段并行，与其在拷贝循环里串行喂哈希拖慢整条流水线，不如让拷贝先跑满磁盘带宽。
pub(super) fn merge_chunks(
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
        let workers =
            i32::try_from(MERGE_WORKERS).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let end = index.saturating_add(workers).min(manifest.total_chunks);
        let batch = (index..end)
            .map(|value| {
                Ok((
                    chunk_path(storage, &manifest.upload_id, value)?,
                    chunk_offset(manifest, value)?,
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
        if let Err(error) = fs::remove_file(&merged) {
            tracing::warn!(path = %merged.display(), %error, "清理合并文件失败");
        }
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "分片合并大小不一致",
        ));
    }
    if let Some(expected) = manifest.sha256.as_deref() {
        let actual = digest_file(&merged)?;
        if !actual.eq_ignore_ascii_case(expected) {
            if let Err(error) = fs::remove_file(&merged) {
                tracing::warn!(path = %merged.display(), %error, "清理摘要校验失败的合并文件失败");
            }
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "合并文件 SHA-256 不一致",
            ));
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
pub(super) fn copy_chunk_to(source: &Path, target: &Path, offset: u64) -> Result<u64, AppError> {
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
pub(super) fn digest_file(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

pub(super) fn cleanup_chunks(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let dir = session_dir(storage, upload_id)?.join(CHUNKS_DIR);
    match fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&dir, error)),
    }
}

pub(super) fn cleanup_session(storage: &LocalStorage, upload_id: &str) -> Result<(), AppError> {
    let dir = session_dir(storage, upload_id)?;
    match fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(&dir, error)),
    }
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
    let root = storage.resolve(Path::new(CHUNK_UPLOAD_ROOT))?;
    if !root.is_dir() {
        return Ok(0);
    }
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
        let expired = session_expired(modified, now, ttl);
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

/// 会话清单修改时间早于当前时间超过 ttl 即视为过期；时间倒退按未过期处理。
fn session_expired(modified: SystemTime, now: DateTime<Utc>, ttl: Duration) -> bool {
    now.signed_duration_since(DateTime::<Utc>::from(modified))
        .to_std()
        .is_ok_and(|age| age > ttl)
}

/// 安全错误文案：内部错误统一加「仓库导入失败」前缀，避免把驱动细节直接暴露给用户。
pub(super) fn safe_message(error: &AppError) -> String {
    let message = task::safe_message(error, "仓库导入失败");
    if error.code() == ErrorCode::InternalError && !error.message().trim().is_empty() {
        format!("仓库导入失败：{message}")
    } else {
        message
    }
}

pub(super) fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(%error, "分片上传 JSON 序列化失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(%error, "分片上传后台任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

pub(super) fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(%error, path = %path.display(), "分片上传文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_storage(name: &str) -> (LocalStorage, PathBuf) {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "cratestack-chunk-cleanup-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("创建临时存储根失败");
        (LocalStorage::new(&root, false), root)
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

    #[test]
    fn cleanup_expired_at_removes_only_old_sessions() {
        let (storage, root) = temp_storage("cleanup-clock");
        let old_id = "a".repeat(64);
        let fresh_id = "b".repeat(64);
        let old_dir = session_dir(&storage, &old_id).expect("旧会话目录");
        let fresh_dir = session_dir(&storage, &fresh_id).expect("新会话目录");
        fs::create_dir_all(old_dir.join("chunks")).expect("创建旧会话目录");
        fs::create_dir_all(fresh_dir.join("chunks")).expect("创建新会话目录");
        fs::write(old_dir.join(MANIFEST_FILE), b"{}").expect("写入旧清单");
        fs::write(fresh_dir.join(MANIFEST_FILE), b"{}").expect("写入新清单");
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let set_modified = |path: &Path, modified: SystemTime| {
            fs::File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(modified))
                .expect("设置清单修改时间");
        };
        set_modified(&old_dir.join(MANIFEST_FILE), base);
        set_modified(
            &fresh_dir.join(MANIFEST_FILE),
            base + Duration::from_secs(30),
        );
        let ttl = Duration::from_secs(60);
        let now = DateTime::from_timestamp(1_700_000_061, 0).expect("测试时间戳应有效");
        let removed = cleanup_expired_at(&storage, ttl, now).expect("清理过期会话");
        assert_eq!(removed, 1);
        assert!(!old_dir.exists());
        assert!(fresh_dir.join(MANIFEST_FILE).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
