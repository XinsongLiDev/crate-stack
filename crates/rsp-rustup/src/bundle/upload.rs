//! rustup 多卷上传会话：分卷落盘、会话查询、完成导入与过期清理。
//!
//! 对齐 Java 版 RustupMultiVolumeUploadServiceImpl：
//!
//! - 会话目录 tmp/rustup-multivolume-upload/{uploadId}，清单 manifest.json、筛选条件 selection.json、分卷 volumes/{index}.tar；
//! - uploadId = SHA-256(manifest.json 字节 + selection.json 字节) 的十六进制；
//! - 上传分卷先写 .part 再原子改名，大小与 SHA-256 校验失败即删除并报错；
//! - 完成后调用多卷导入，成功后删除会话目录；
//! - 过期会话按 manifest.json 的修改时间清理，默认 24 小时。

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sea_orm::DatabaseConnection;
use sha2::{Digest, Sha256};

use rsp_common::{AppError, ErrorCode};
use rsp_config::ChunkUploadConfig;
use rsp_infra::storage::LocalStorage;

use super::importer::RustupRepositoryV2Importer;
use super::{
    MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION, RustupMultiVolumeUploadSessionRequest,
    RustupMultiVolumeUploadSessionResponse, RustupRepositoryImportSelection,
    RustupRepositoryV2MultiVolumeManifest, RustupSnapshotImportResponse, is_safe_export_file_name,
    is_sha256_hex,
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

/// rustup 多卷上传服务。
#[derive(Debug, Clone)]
pub struct RustupMultiVolumeUploadService {
    storage: LocalStorage,
    importer: RustupRepositoryV2Importer,
    session_ttl_ms: u64,
}

impl RustupMultiVolumeUploadService {
    /// 构造多卷上传服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: ChunkUploadConfig) -> Self {
        Self {
            importer: RustupRepositoryV2Importer::new(db, storage.clone()),
            storage,
            session_ttl_ms: config.session_ttl_ms,
        }
    }

    /// 会话空闲过期时间。
    pub fn session_ttl(&self) -> Duration {
        Duration::from_millis(self.session_ttl_ms)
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

    /// 上传单个分卷。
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

    /// 提交会话，执行多卷导入并清理会话目录。
    pub async fn complete(
        &self,
        upload_id: &str,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        validate_upload_id(upload_id)?;
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        let prepared =
            tokio::task::spawn_blocking(move || prepare_complete(&storage, &upload_id_owned))
                .await
                .map_err(join_error)??;
        let responses = self
            .importer
            .import_multi_volume(
                prepared.manifest_path,
                prepared.volume_paths,
                prepared.selection,
            )
            .await?;
        let storage = self.storage.clone();
        let upload_id_owned = upload_id.to_owned();
        let cleanup =
            tokio::task::spawn_blocking(move || remove_session(&storage, &upload_id_owned))
                .await
                .map_err(join_error)?;
        if let Err(error) = cleanup {
            tracing::warn!(upload_id, error = %error, "清理 rustup 多卷上传会话失败");
        }
        Ok(responses)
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

/// 校验多卷清单，语义对齐 Java 版 validateManifest。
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

/// 流式复制时同步计算 SHA-256 与字节数的写入器，避免落盘后再二次扫描。
struct HashingWriter {
    file: fs::File,
    hasher: Sha256,
    size: i64,
}

impl HashingWriter {
    fn create(path: &Path) -> Result<Self, AppError> {
        let file = fs::File::create(path).map_err(|error| io_error(path, error))?;
        Ok(Self {
            file,
            hasher: Sha256::new(),
            size: 0,
        })
    }

    fn finish(self) -> Result<(i64, String), AppError> {
        self.file
            .sync_all()
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        Ok((self.size, hex::encode(self.hasher.finalize())))
    }
}

impl Write for HashingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.size += written as i64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

fn store_volume(
    storage: &LocalStorage,
    upload_id: &str,
    volume_index: i32,
    file_name: &str,
    source: &Path,
) -> Result<RustupMultiVolumeUploadSessionResponse, AppError> {
    let manifest = read_session_manifest(storage, upload_id)?;
    let expected = manifest
        .volumes
        .iter()
        .find(|volume| volume.volume_index == volume_index)
        .ok_or_else(|| {
            AppError::with_message(ErrorCode::RustupUploadVolumeInvalid, "卷索引不合法")
        })?;
    let source_metadata = fs::metadata(source).map_err(|error| io_error(source, error))?;
    if source_metadata.len() == 0 || file_name.trim() != expected.file_name {
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeInvalid,
            "卷文件名或内容不合法",
        ));
    }
    let directory = session_dir(storage, upload_id)?.join(VOLUMES_DIR);
    fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    let target = directory.join(format!("{volume_index}{VOLUME_SUFFIX}"));
    let part = directory.join(format!("{volume_index}{VOLUME_SUFFIX}.part"));
    let mut source_file = match fs::File::open(source) {
        Ok(file) => file,
        Err(error) => {
            let _ = fs::remove_file(&part);
            return Err(io_error(source, error));
        }
    };
    let mut hashing_writer = match HashingWriter::create(&part) {
        Ok(writer) => writer,
        Err(error) => {
            let _ = fs::remove_file(&part);
            return Err(error);
        }
    };
    if let Err(error) = std::io::copy(&mut source_file, &mut hashing_writer) {
        let _ = fs::remove_file(&part);
        return Err(io_error(&part, error));
    }
    let (size, sha256) = match hashing_writer.finish() {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(&part);
            return Err(error);
        }
    };
    if size != expected.size_bytes || !sha256.eq_ignore_ascii_case(expected.sha256.trim()) {
        let _ = fs::remove_file(&part);
        return Err(AppError::with_message(
            ErrorCode::RustupUploadVolumeChecksumMismatch,
            "分卷大小或 SHA-256 校验失败",
        ));
    }
    if let Err(error) = fs::rename(&part, &target) {
        let _ = fs::remove_file(&part);
        return Err(io_error(&target, error));
    }
    touch_session(storage, upload_id, &manifest)?;
    let uploaded_volumes = uploaded_volumes(storage, upload_id, &manifest)?;
    Ok(RustupMultiVolumeUploadSessionResponse {
        upload_id: upload_id.to_owned(),
        uploaded_volumes,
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
