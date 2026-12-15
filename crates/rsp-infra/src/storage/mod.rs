//! 本地文件存储：以相对路径为键，落在 `storage.root` 之下。
//!
//! 本模块实现 LocalNioStorageService：
//!
//! - 写入先落到 `tmp/` 下的临时文件，校验大小与 SHA-256 后原子重命名到目标路径；
//! - 路径必须位于存储根目录内，且不允许通过符号链接逃逸；
//! - 失败时清理临时文件，不留下半成品。
//!
//! 所有 IO 都是阻塞调用，调用方必须在 `tokio::task::spawn_blocking` 中使用，
//! 禁止在 async 任务中直接调用。

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use rsp_common::{AppError, ErrorCode};

pub mod capacity;
pub mod digest;
pub mod retention;
pub mod usage;
pub mod walk;

pub use digest::{DIGEST_BUFFER_SIZE, FileDigest, HashingWriter, digest_file, sha256_file};

pub use capacity::{
    ExportCapacityGuard, ExportCapacityLease, FilesystemSpace, ensure_import_capacity,
    filesystem_space,
};
pub use retention::{cleanup_expired_exports, cleanup_import_staging};
pub use usage::{DirectoryUsage, UsageLimits, scan_directory};
pub use walk::{collect_files, collect_files_with_depth};

/// 写入缓冲区大小，1 MiB。
///
/// 上传与导入的数据流本身已经是 64 KiB 量级的网络分片，落盘侧再按 64 KiB
/// 写一次等于把系统调用数放大一倍；1 MiB 缓冲后单次 write 覆盖十几个分片。
const WRITE_BUFFER_SIZE: usize = 1024 * 1024;
/// 临时文件目录名，位于存储根目录下。
const TMP_DIR: &str = "tmp";

/// 已保存文件的元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObject {
    /// 存储根目录下的相对路径，可直接写库或再次交给 LocalStorage 解析。
    pub relative_path: PathBuf,
    /// 文件字节数。
    pub size: u64,
    /// 内容 SHA-256，小写十六进制。
    pub sha256: String,
}

impl StoredObject {
    /// 用存储根下的相对路径构造元数据。
    ///
    /// 绝对路径与含 `..` 的路径一律拒绝：数据库只保存相对路径，
    /// 下载与对账都依赖它按存储根重新解析。
    pub fn new(
        relative_path: impl Into<PathBuf>,
        size: u64,
        sha256: impl Into<String>,
    ) -> Result<Self, AppError> {
        let relative_path = relative_path.into();
        reject_unsafe_components(&relative_path)?;
        Ok(Self {
            relative_path: normalize(&relative_path),
            size,
            sha256: sha256.into(),
        })
    }
}

/// 本地文件存储。
#[derive(Debug, Clone)]
pub struct LocalStorage {
    root: PathBuf,
    fsync: bool,
}

impl LocalStorage {
    /// 以存储根目录与 fsync 开关构造。
    pub fn new(root: impl Into<PathBuf>, fsync: bool) -> Self {
        Self {
            root: root.into(),
            fsync,
        }
    }

    /// 存储根目录（绝对化并规范化）。
    pub fn root(&self) -> PathBuf {
        self.root.clone()
    }

    /// 解析相对路径为本地真实路径，越界时返回 `STORAGE_PATH_ESCAPE`。
    pub fn resolve(&self, relative_path: &Path) -> Result<PathBuf, AppError> {
        let root = absolute(&self.root)?;
        reject_unsafe_components(relative_path)?;
        let target = normalize(&root.join(relative_path));
        if !target.starts_with(&root) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "存储路径不能逃逸根目录",
            ));
        }
        verify_no_symlink_escape(&root, &target)?;
        Ok(target)
    }

    /// 保存数据流到相对路径，不校验期望值。
    pub fn save(
        &self,
        relative_path: &Path,
        reader: &mut dyn Read,
    ) -> Result<StoredObject, AppError> {
        self.save_verified(relative_path, reader, None, None)
    }

    /// 保存数据流并校验期望大小与 SHA-256。
    pub fn save_verified(
        &self,
        relative_path: &Path,
        reader: &mut dyn Read,
        expected_size: Option<u64>,
        expected_sha256: Option<&str>,
    ) -> Result<StoredObject, AppError> {
        let target = self.resolve(relative_path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
        }
        let tmp_dir = self.resolve(Path::new(TMP_DIR))?;
        fs::create_dir_all(&tmp_dir).map_err(|error| io_error(&tmp_dir, error))?;
        let tmp = create_temp_file(&tmp_dir)?;
        let tmp_path = tmp.path.clone();
        let result = write_and_move(
            self,
            tmp,
            relative_path,
            &target,
            reader,
            expected_size,
            expected_sha256,
        );
        if result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        result
    }

    /// 保存本地已存在的普通文件到相对路径。
    pub fn save_file(&self, relative_path: &Path, source: &Path) -> Result<StoredObject, AppError> {
        self.save_file_verified(relative_path, source, None, None)
    }

    /// 保存本地已存在的普通文件并校验期望大小与 SHA-256。
    ///
    /// 源文件只读一遍：调用方已知摘要时传 [FileDigest] 复用，否则边拷贝边计算。
    pub fn save_file_verified(
        &self,
        relative_path: &Path,
        source: &Path,
        known: Option<&digest::FileDigest>,
        expected_sha256: Option<&str>,
    ) -> Result<StoredObject, AppError> {
        let mut file = open_source_file(source)?;
        let Some(known) = known else {
            // 摘要未知时交给写入路径边写边算，避免先整读一遍源文件。
            return self.save_verified(relative_path, &mut file, None, expected_sha256);
        };
        let size = known.size;
        let sha256 = known.sha256.clone();
        verify(Some(size as u64), expected_sha256, size as u64, &sha256)?;
        let target = self.resolve(relative_path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
        }
        let tmp_dir = self.resolve(Path::new(TMP_DIR))?;
        fs::create_dir_all(&tmp_dir).map_err(|error| io_error(&tmp_dir, error))?;
        let tmp = create_temp_file(&tmp_dir)?;
        let tmp_path = tmp.path.clone();
        let result = copy_and_move(tmp, &target, &mut file, size as u64);
        if result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        result?;
        StoredObject::new(relative_path, size as u64, sha256)
    }

    /// 判断相对路径对应的文件是否存在。
    pub fn exists(&self, relative_path: &Path) -> Result<bool, AppError> {
        Ok(self.resolve(relative_path)?.is_file())
    }

    /// 删除相对路径对应的文件，文件不存在时视为成功。
    pub fn remove(&self, relative_path: &Path) -> Result<(), AppError> {
        let target = self.resolve(relative_path)?;
        match fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(&target, error)),
        }
    }
}

fn write_and_move(
    storage: &LocalStorage,
    tmp: TempFile,
    relative_path: &Path,
    target: &Path,
    reader: &mut dyn Read,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
) -> Result<StoredObject, AppError> {
    let tmp_path = tmp.path;
    let (mut file, size, sha256) = digest::copy_with_digest(
        reader,
        BufWriter::with_capacity(WRITE_BUFFER_SIZE, tmp.file),
    )
    .map_err(|error| io_error(&tmp_path, error))?;
    file.flush().map_err(|error| io_error(&tmp_path, error))?;
    if storage.fsync {
        let file = file
            .into_inner()
            .map_err(|error| io_error(&tmp_path, error.into_error()))?;
        file.sync_all()
            .map_err(|error| io_error(&tmp_path, error))?;
    }
    let size = size as u64;
    verify(expected_size, expected_sha256, size, &sha256)?;
    move_into_place(&tmp_path, target)?;
    StoredObject::new(relative_path, size, sha256)
}

/// 把已存在的源文件按 size 字节复制到临时文件，再原子移动到目标位置。
///
/// 摘要已由调用方算好（见 [LocalStorage::save_file_verified]），这里只做搬运，
/// 因此不再重复读取源文件。
fn copy_and_move(
    tmp: TempFile,
    target: &Path,
    reader: &mut File,
    size: u64,
) -> Result<(), AppError> {
    let tmp_path = tmp.path;
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_SIZE, tmp.file);
    let copied =
        digest::copy_stream(reader, &mut writer).map_err(|error| io_error(&tmp_path, error))?;
    if copied != size {
        return Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            format!("文件大小校验失败，期望 {size} 字节，实际 {copied} 字节"),
        ));
    }
    writer.flush().map_err(|error| io_error(&tmp_path, error))?;
    drop(writer);
    move_into_place(&tmp_path, target)
}

fn verify(
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
    size: u64,
    sha256: &str,
) -> Result<(), AppError> {
    if let Some(expected) = expected_size
        && expected != size
    {
        return Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            format!("文件大小校验失败，期望 {expected} 字节，实际 {size} 字节"),
        ));
    }
    let Some(expected) = expected_sha256.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(());
    };
    let normalized = expected.to_ascii_lowercase();
    let valid = normalized.len() == 64 && normalized.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid || normalized != sha256 {
        return Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "文件 SHA-256 校验失败",
        ));
    }
    Ok(())
}

/// 把 tmp 文件落到目标位置。
///
/// 同一文件系统内直接 rename；跨越文件系统时先把内容复制到目标目录内
/// 唯一的临时名并 fsync，再 rename 到目标，最后删除源临时文件。目标路径
/// 始终只会出现完整内容，不会以半成品形式暴露。
fn move_into_place(tmp_file: &Path, target: &Path) -> Result<(), AppError> {
    match fs::rename(tmp_file, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            tracing::warn!(target = %target.display(), "文件系统不支持原子移动，退回同目录暂存后重命名");
            copy_across_devices(tmp_file, target)
        }
        Err(error) => Err(io_error(target, error)),
    }
}

/// 跨设备回退：在目标目录内创建唯一临时文件，复制内容并 fsync 后原子 rename。
fn copy_across_devices(tmp_file: &Path, target: &Path) -> Result<(), AppError> {
    let target_dir = target
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let staging = create_unique_temp_file(
        target_dir,
        &format!("upload-staging-{}-{nanos}", std::process::id()),
    )?;
    let staging_path = staging.path.clone();
    let staged = copy_and_sync(tmp_file, staging)
        .and_then(|()| fs::rename(&staging_path, target).map_err(|error| io_error(target, error)));
    if let Err(error) = staged {
        if let Err(cleanup) = fs::remove_file(&staging_path)
            && cleanup.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %staging_path.display(), error = %cleanup, "清理跨设备暂存文件失败");
        }
        return Err(error);
    }
    if let Err(error) = fs::remove_file(tmp_file) {
        tracing::warn!(path = %tmp_file.display(), error = %error, "删除已迁移的临时文件失败");
    }
    Ok(())
}

fn copy_and_sync(tmp_file: &Path, mut staging: TempFile) -> Result<(), AppError> {
    let mut source = File::open(tmp_file).map_err(|error| io_error(tmp_file, error))?;
    std::io::copy(&mut source, &mut staging.file)
        .map_err(|error| io_error(&staging.path, error))?;
    staging
        .file
        .flush()
        .map_err(|error| io_error(&staging.path, error))?;
    staging
        .file
        .sync_all()
        .map_err(|error| io_error(&staging.path, error))
}

/// 由 create_new 创建、路径与句柄绑定的临时文件。
struct TempFile {
    path: PathBuf,
    file: File,
}

fn create_temp_file(dir: &Path) -> Result<TempFile, AppError> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    create_unique_temp_file(dir, &format!("upload-{}-{nanos}", std::process::id()))
}

/// 以 create_new 创建唯一临时文件；重名时换序号重试，绝不截断已有文件。
fn create_unique_temp_file(dir: &Path, base_name: &str) -> Result<TempFile, AppError> {
    const MAX_ATTEMPTS: u32 = 32;
    let mut last_error = None;
    for attempt in 0..MAX_ATTEMPTS {
        let name = if attempt == 0 {
            format!("{base_name}.tmp")
        } else {
            format!("{base_name}-{attempt}.tmp")
        };
        let candidate = dir.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                return Ok(TempFile {
                    path: candidate,
                    file,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                last_error = Some((candidate, error));
            }
            Err(error) => return Err(io_error(&candidate, error)),
        }
    }
    let (path, error) = match last_error {
        Some((path, error)) => (path, error),
        None => (
            dir.to_path_buf(),
            std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "临时文件名冲突重试次数耗尽",
            ),
        ),
    };
    Err(io_error(&path, error))
}

fn absolute(path: &Path) -> Result<PathBuf, AppError> {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| io_error(path, error))?
            .join(path)
    };
    Ok(normalize(&base))
}

/// 去掉 `.` 与 `..` 段的纯路径规范化，不访问文件系统。
fn normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(parts.last(), Some(Component::Normal(_))) {
                    parts.pop();
                } else {
                    parts.push(component);
                }
            }
            other => parts.push(other),
        }
    }
    let mut result = PathBuf::new();
    for part in parts {
        result.push(part.as_os_str());
    }
    result
}

fn reject_unsafe_components(relative_path: &Path) -> Result<(), AppError> {
    if relative_path.is_absolute() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "存储路径必须是相对路径",
        ));
    }
    for component in relative_path.components() {
        if matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "存储路径不能包含上级目录引用",
            ));
        }
    }
    Ok(())
}

fn verify_no_symlink_escape(root: &Path, target: &Path) -> Result<(), AppError> {
    if !root.exists() {
        return Ok(());
    }
    let real_root = fs::canonicalize(root).map_err(|error| io_error(root, error))?;
    let mut existing = target;
    while !existing.exists() {
        existing = match existing.parent() {
            Some(parent) => parent,
            None => return Ok(()),
        };
    }
    let real_existing = fs::canonicalize(existing).map_err(|error| io_error(existing, error))?;
    if !real_existing.starts_with(&real_root) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "存储路径不能通过符号链接逃逸根目录",
        ));
    }
    Ok(())
}

/// 打开源文件，非普通文件按存储源文件非法处理。
fn open_source_file(source: &Path) -> Result<File, AppError> {
    let file = File::open(source).map_err(|error| io_error(source, error))?;
    let metadata = file.metadata().map_err(|error| io_error(source, error))?;
    if !metadata.is_file() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "源文件不存在或不是普通文件",
        ));
    }
    Ok(file)
}

fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(path = %path.display(), error = %error, "文件存储操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn temp_root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("rsp-storage-{name}-{nanos}"));
        fs::create_dir_all(&root).expect("创建临时根目录失败");
        root
    }

    #[test]
    fn save_writes_file_and_reports_digest() {
        let root = temp_root("save");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"hello".to_vec());
        let stored = storage
            .save(Path::new("cargo/hosted/hello.txt"), &mut cursor)
            .expect("保存失败");
        assert_eq!(stored.size, 5);
        assert_eq!(
            stored.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let content = fs::read(root.join("cargo/hosted/hello.txt")).expect("读取失败");
        assert_eq!(content, b"hello");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn size_mismatch_is_rejected_and_tmp_is_cleaned() {
        let root = temp_root("size");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"hello".to_vec());
        let error = storage
            .save_verified(Path::new("a.txt"), &mut cursor, Some(9), None)
            .expect_err("应校验失败");
        assert_eq!(error.code(), ErrorCode::ProxyUpstreamInvalid);
        assert!(!root.join("a.txt").exists());
        let tmp_entries = fs::read_dir(root.join(TMP_DIR))
            .map(|dir| dir.count())
            .unwrap_or(0);
        assert_eq!(tmp_entries, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn digest_mismatch_is_rejected() {
        let root = temp_root("digest");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"hello".to_vec());
        let wrong = "0".repeat(64);
        let error = storage
            .save_verified(Path::new("a.txt"), &mut cursor, None, Some(&wrong))
            .expect_err("应校验失败");
        assert_eq!(error.code(), ErrorCode::ProxyUpstreamInvalid);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_file_without_known_digest_reads_source_once() {
        let root = temp_root("save-file");
        let storage = LocalStorage::new(&root, false);
        let source = root.join("source.bin");
        fs::write(&source, b"hello").expect("写入源文件失败");
        let stored = storage
            .save_file(Path::new("cargo/hosted/copied.txt"), &source)
            .expect("保存失败");
        assert_eq!(stored.size, 5);
        assert_eq!(
            stored.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let content = fs::read(root.join("cargo/hosted/copied.txt")).expect("读取失败");
        assert_eq!(content, b"hello");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_file_rejects_directory_source() {
        let root = temp_root("save-file-dir");
        let storage = LocalStorage::new(&root, false);
        let source = root.join("a-directory");
        fs::create_dir_all(&source).expect("创建目录失败");
        let error = storage
            .save_file(Path::new("copied.txt"), &source)
            .expect_err("应拒绝目录");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_file_reuses_known_digest_and_rejects_mismatch() {
        let root = temp_root("save-file-known");
        let storage = LocalStorage::new(&root, false);
        let source = root.join("source.bin");
        fs::write(&source, b"hello").expect("写入源文件失败");
        let digest = digest::digest_file(&source).expect("计算摘要失败");
        let stored = storage
            .save_file_verified(Path::new("copied.txt"), &source, Some(&digest), None)
            .expect("保存失败");
        assert_eq!(stored.sha256, digest.sha256);
        let wrong = "0".repeat(64);
        let error = storage
            .save_file_verified(Path::new("other.txt"), &source, Some(&digest), Some(&wrong))
            .expect_err("应校验失败");
        assert_eq!(error.code(), ErrorCode::ProxyUpstreamInvalid);
        assert!(!root.join("other.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parent_directory_reference_is_rejected() {
        let root = temp_root("escape");
        let storage = LocalStorage::new(&root, false);
        let error = storage
            .resolve(Path::new("../outside.txt"))
            .expect_err("应拒绝越界路径");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_unique_temp_file_never_truncates_existing_file() {
        let root = temp_root("unique-tmp");
        let dir = root.join(TMP_DIR);
        fs::create_dir_all(&dir).expect("创建临时目录失败");
        let existing = dir.join("upload-123.tmp");
        fs::write(&existing, b"existing").expect("写入既有文件失败");

        let first = create_unique_temp_file(&dir, "upload-123").expect("应创建唯一临时文件");
        assert_ne!(first.path, existing);
        assert_eq!(
            first.path.file_name(),
            Some(std::ffi::OsStr::new("upload-123-1.tmp"))
        );
        let second = create_unique_temp_file(&dir, "upload-123").expect("应再次创建唯一临时文件");
        assert_ne!(second.path, first.path);
        assert_eq!(fs::read(&existing).expect("读取既有文件失败"), b"existing");
        assert_eq!(fs::read(&first.path).expect("读取临时文件失败"), b"");
        assert_eq!(fs::read(&second.path).expect("读取临时文件失败"), b"");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_across_devices_stages_target_and_removes_source() {
        let root = temp_root("cross-device");
        let tmp_dir = root.join(TMP_DIR);
        fs::create_dir_all(&tmp_dir).expect("创建临时目录失败");
        let staging_dir = root.join("cargo/hosted");
        fs::create_dir_all(&staging_dir).expect("创建目标目录失败");
        let source = tmp_dir.join("source.tmp");
        fs::write(&source, b"payload").expect("写入源临时文件失败");
        let target = staging_dir.join("target.bin");

        copy_across_devices(&source, &target).expect("跨设备复制应成功");

        assert_eq!(fs::read(&target).expect("读取目标文件失败"), b"payload");
        assert!(!source.exists(), "迁移成功后应删除源临时文件");
        let leftovers: Vec<_> = fs::read_dir(&staging_dir)
            .expect("读取目标目录失败")
            .map(|entry| entry.expect("读取目录项失败").file_name())
            .filter(|name| name != std::ffi::OsStr::new("target.bin"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "目标目录不应残留暂存文件: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_across_devices_keeps_target_absent_when_target_dir_missing() {
        let root = temp_root("cross-device-missing");
        let tmp_dir = root.join(TMP_DIR);
        fs::create_dir_all(&tmp_dir).expect("创建临时目录失败");
        let source = tmp_dir.join("source.tmp");
        fs::write(&source, b"payload").expect("写入源临时文件失败");
        let target = root.join("missing-dir/target.bin");

        let error = copy_across_devices(&source, &target).expect_err("目标目录不存在应失败");

        assert_eq!(error.code(), ErrorCode::InternalError);
        assert!(!target.exists(), "失败时目标路径不应出现任何文件");
        assert!(source.exists(), "失败时不应删除源临时文件");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_is_idempotent() {
        let root = temp_root("remove");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"x".to_vec());
        storage
            .save(Path::new("dir/x.bin"), &mut cursor)
            .expect("保存失败");
        storage.remove(Path::new("dir/x.bin")).expect("删除失败");
        storage
            .remove(Path::new("dir/x.bin"))
            .expect("重复删除应成功");
        assert!(!storage.exists(Path::new("dir/x.bin")).expect("判断失败"));
        let _ = fs::remove_dir_all(&root);
    }
}
