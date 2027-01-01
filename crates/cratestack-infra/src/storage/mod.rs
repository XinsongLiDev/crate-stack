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

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use cratestack_common::validate_path_segment;
use cratestack_common::{
    AppError, ErrorCode, PathValidationError, StorageRelativePath, normalize_platform_slash_path,
};
use tempfile::{NamedTempFile, TempPath};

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
        let relative = StorageRelativePath::from_path(&relative_path).map_err(path_error)?;
        let relative_path = relative.to_path(Path::new(""));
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
    ///
    /// 存储根目录在构造时绝对化并做词法归一（不访问文件系统），避免运行期
    /// 工作目录变化导致 `root()` 与解析结果不一致。
    pub fn new(root: impl Into<PathBuf>, fsync: bool) -> Self {
        let root = root.into();
        Self {
            root: absolutize_lossy(&root),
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
        let relative = StorageRelativePath::from_path(relative_path).map_err(path_error)?;
        let target = normalize(&relative.to_path(&root));
        if !target.starts_with(&root) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "存储路径不能逃逸根目录",
            ));
        }
        verify_no_symlink_escape(&root, &target)?;
        Ok(io_path(&target))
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
        write_and_move(
            self,
            tmp,
            relative_path,
            &target,
            reader,
            expected_size,
            expected_sha256,
        )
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
        let size =
            u64::try_from(known.size).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let sha256 = known.sha256.clone();
        verify(Some(size), expected_sha256, size, &sha256)?;
        let target = self.resolve(relative_path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
        }
        let tmp_dir = self.resolve(Path::new(TMP_DIR))?;
        fs::create_dir_all(&tmp_dir).map_err(|error| io_error(&tmp_dir, error))?;
        let tmp = create_temp_file(&tmp_dir)?;
        copy_and_move(tmp, &target, &mut file, size, self.fsync)?;
        StoredObject::new(relative_path, size, sha256)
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
    tmp: NamedTempFile,
    relative_path: &Path,
    target: &Path,
    reader: &mut dyn Read,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
) -> Result<StoredObject, AppError> {
    let tmp_path = tmp.path().to_path_buf();
    let (file, temp_path) = tmp.into_parts();
    let (mut file, size, sha256) =
        digest::copy_with_digest(reader, BufWriter::with_capacity(WRITE_BUFFER_SIZE, file))
            .map_err(|error| io_error(&tmp_path, error))?;
    file.flush().map_err(|error| io_error(&tmp_path, error))?;
    if storage.fsync {
        let file = file
            .into_inner()
            .map_err(|error| io_error(&tmp_path, error.into_error()))?;
        file.sync_all()
            .map_err(|error| io_error(&tmp_path, error))?;
    }
    let size = u64::try_from(size).map_err(|_| AppError::new(ErrorCode::InternalError))?;
    verify(expected_size, expected_sha256, size, &sha256)?;
    move_into_place(temp_path, target)?;
    StoredObject::new(relative_path, size, sha256)
}

/// 把已存在的源文件按 size 字节复制到临时文件，再原子移动到目标位置。
///
/// 摘要已由调用方算好（见 [LocalStorage::save_file_verified]），这里只做搬运，
/// 因此不再重复读取源文件。
fn copy_and_move(
    tmp: NamedTempFile,
    target: &Path,
    reader: &mut File,
    size: u64,
    fsync: bool,
) -> Result<(), AppError> {
    let tmp_path = tmp.path().to_path_buf();
    let (file, temp_path) = tmp.into_parts();
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_SIZE, file);
    let copied =
        digest::copy_stream(reader, &mut writer).map_err(|error| io_error(&tmp_path, error))?;
    if copied != size {
        return Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            format!("文件大小校验失败，期望 {size} 字节，实际 {copied} 字节"),
        ));
    }
    writer.flush().map_err(|error| io_error(&tmp_path, error))?;
    let file = writer
        .into_inner()
        .map_err(|error| io_error(&tmp_path, error.into_error()))?;
    if fsync {
        file.sync_all()
            .map_err(|error| io_error(&tmp_path, error))?;
    }
    drop(file);
    move_into_place(temp_path, target)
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
    let valid = hex::decode(&normalized).is_ok_and(|bytes| bytes.len() == 32);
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
fn move_into_place(temp_path: TempPath, target: &Path) -> Result<(), AppError> {
    match temp_path.persist(target) {
        Ok(()) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::CrossesDevices => {
            tracing::warn!(target = %target.display(), "文件系统不支持原子移动，退回同目录暂存后重命名");
            copy_across_devices(error.path, target)
        }
        Err(error) => Err(io_error(target, error.error)),
    }
}

/// 跨设备回退：在目标目录内创建唯一临时文件，复制内容并 fsync 后原子 rename。
fn copy_across_devices(source: TempPath, target: &Path) -> Result<(), AppError> {
    let target_dir = target
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
    let mut staging = create_temp_file(target_dir)?;
    copy_and_sync(source.as_ref(), &mut staging)?;
    staging
        .persist(target)
        .map_err(|error| io_error(target, error.error))?;
    drop(source);
    Ok(())
}

fn copy_and_sync(tmp_file: &Path, staging: &mut NamedTempFile) -> Result<(), AppError> {
    let staging_path = staging.path().to_path_buf();
    let mut source = File::open(tmp_file).map_err(|error| io_error(tmp_file, error))?;
    let file = staging.as_file_mut();
    std::io::copy(&mut source, file).map_err(|error| io_error(&staging_path, error))?;
    file.flush()
        .map_err(|error| io_error(&staging_path, error))?;
    file.sync_all()
        .map_err(|error| io_error(&staging_path, error))
}

/// 在指定目录创建随机名的唯一临时文件；文件句柄关闭时或未被持久化时自动清理。
fn create_temp_file(dir: &Path) -> Result<NamedTempFile, AppError> {
    tempfile::Builder::new()
        .prefix("upload-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|error| io_error(dir, error))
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

/// 构造期把根目录绝对化并做词法归一；无法读取当前目录时保留相对形式，
/// 由后续的 `resolve` 返回明确错误。
fn absolutize_lossy(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return normalize(path);
    }
    match std::env::current_dir() {
        Ok(cwd) => normalize(&cwd.join(path)),
        Err(_) => normalize(path),
    }
}

/// 去掉 `.` 与 `..` 段的纯路径规范化，不访问文件系统。
fn normalize(path: &Path) -> PathBuf {
    path_clean::clean(path)
}

fn path_error(error: PathValidationError) -> AppError {
    AppError::with_message(
        ErrorCode::CargoExportFileNameInvalid,
        format!("存储路径不合法: {error}"),
    )
    .with_source(error)
}

/// 计算文件相对存储根的斜杠路径，供持久化到数据库。
///
/// 路径与存储根都会绝对化、词法归一并在 Windows 上统一为不带 `\\?\` 前缀的
/// 形式；Windows 盘符与目录大小写不敏感。越界、非 UTF-8 或包含 Windows 不安全
/// 路径段时返回 `None`，调用方不得退化为写绝对路径。
pub fn storage_relative_slash_path(path: &Path, root: &Path) -> Option<String> {
    let path = absolute_for_compare(path)?;
    let root = absolute_for_compare(root)?;
    let path_components: Vec<Component<'_>> = path.components().collect();
    let root_components: Vec<Component<'_>> = root.components().collect();
    if path_components.len() <= root_components.len() {
        return None;
    }
    for (path_component, root_component) in path_components.iter().zip(root_components.iter()) {
        if !components_equal(path_component, root_component) {
            return None;
        }
    }
    let mut segments = Vec::with_capacity(path_components.len() - root_components.len());
    for component in &path_components[root_components.len()..] {
        let Component::Normal(part) = component else {
            return None;
        };
        let text = part.to_str()?;
        validate_path_segment(text).ok()?;
        segments.push(text);
    }
    if segments.is_empty() {
        return None;
    }
    Some(normalize_platform_slash_path(&segments.join("/")))
}

/// 比较两个路径在词法归一后是否指向同一位置。
///
/// 相对路径按当前工作目录解析；Windows 下忽略盘符与目录大小写，并去除
/// `\\?\` 前缀。不访问文件系统，不解析符号链接。
pub fn paths_equal(left: &Path, right: &Path) -> bool {
    let (Some(left), Some(right)) = (absolute_for_compare(left), absolute_for_compare(right))
    else {
        return false;
    };
    let left_components: Vec<Component<'_>> = left.components().collect();
    let right_components: Vec<Component<'_>> = right.components().collect();
    left_components.len() == right_components.len()
        && left_components
            .iter()
            .zip(right_components.iter())
            .all(|(left, right)| components_equal(left, right))
}

fn absolute_for_compare(path: &Path) -> Option<PathBuf> {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let normalized = normalize(&base);
    #[cfg(windows)]
    {
        return Some(comparison_platform_path(&normalized));
    }
    #[cfg(not(windows))]
    {
        Some(normalized)
    }
}

/// 比较路径时去掉 Windows verbatim 前缀，不依赖路径长度。
///
/// `dunce::simplified` 只会在路径长度安全时去掉 `\\\\?\\`；长路径在比较时
/// 仍带前缀，会与普通形式的 `root` 被误判为不同位置，因此比较前统一剥离。
#[cfg(windows)]
fn comparison_platform_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return normalize(Path::new(&format!(r"\\{rest}")));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return normalize(Path::new(rest));
    }
    path.to_path_buf()
}

/// 把路径统一为便于跨平台比较的简化形式，不访问文件系统。
///
/// Windows 上先交给 `dunce::simplified` 去除可安全简化的 verbatim 盘符前缀；
/// `dunce 1.0.5` 不处理 `\\?\UNC\`，这里保留策略将其降为 `\\`。非 Windows 原样返回。
pub fn simplify_platform_path(path: &Path) -> PathBuf {
    let simplified = dunce::simplified(path);
    #[cfg(windows)]
    {
        let text = simplified.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
    }
    simplified.to_path_buf()
}

fn components_equal(left: &Component<'_>, right: &Component<'_>) -> bool {
    #[cfg(windows)]
    {
        return left.as_os_str().to_string_lossy().to_ascii_lowercase()
            == right.as_os_str().to_string_lossy().to_ascii_lowercase();
    }
    #[cfg(not(windows))]
    {
        left.as_os_str() == right.as_os_str()
    }
}

fn verify_no_symlink_escape(root: &Path, target: &Path) -> Result<(), AppError> {
    if !root.exists() {
        return Ok(());
    }
    let root_io = io_path(root);
    let target_io = io_path(target);
    let real_root = dunce::canonicalize(&root_io).map_err(|error| io_error(&root_io, error))?;
    let mut existing = target_io;
    while !existing.exists() {
        existing = match existing.parent() {
            Some(parent) => parent.to_path_buf(),
            None => return Ok(()),
        };
    }
    let real_existing =
        dunce::canonicalize(&existing).map_err(|error| io_error(&existing, error))?;
    if !path_is_within(&real_root, &real_existing) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "存储路径不能通过符号链接逃逸根目录",
        ));
    }
    Ok(())
}

/// 判断 `path` 是否位于 `root` 之下（允许二者相等）。
///
/// 使用与 `storage_relative_slash_path` 相同的跨平台分量比较，避免 Windows
/// 上的 verbatim 前缀与盘符大小写导致 `Path::starts_with` 误判。
pub fn path_is_within(root: &Path, path: &Path) -> bool {
    let (Some(root), Some(path)) = (absolute_for_compare(root), absolute_for_compare(path)) else {
        return false;
    };
    let root_components: Vec<Component<'_>> = root.components().collect();
    let path_components: Vec<Component<'_>> = path.components().collect();
    if path_components.len() < root_components.len() {
        return false;
    }
    root_components
        .iter()
        .zip(path_components.iter())
        .all(|(root, path)| components_equal(root, path))
}

/// 构造用于文件系统调用的路径。
///
/// Windows 普通路径上限为 260 个字符，超过安全阈值时显式加上 `\\?\` 扩展前缀
/// （UNC 路径转为 `\\?\UNC\server\share`），避免中间目录或文件名总量超限。
/// 短路径沿用 `dunce::simplified` 的普通形式，保持与用户配置、日志中的路径一致。
fn io_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::Prefix;

        const LONG_PATH_THRESHOLD: usize = 240;
        let simplified = simplify_platform_path(path);
        if simplified.as_os_str().len() <= LONG_PATH_THRESHOLD {
            return simplified;
        }
        let Some(Component::Prefix(prefix)) = simplified.components().next() else {
            return simplified;
        };
        let text = simplified.to_string_lossy();
        match prefix.kind() {
            Prefix::Verbatim(_) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _) => simplified,
            Prefix::Disk(_) => PathBuf::from(format!(r"\\?\{text}")),
            Prefix::UNC(_, _) => {
                let rest = text.strip_prefix(r"\\").unwrap_or(text.as_ref());
                PathBuf::from(format!(r"\\?\UNC\{rest}"))
            }
            _ => simplified,
        }
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// 打开源文件，非普通文件按存储源文件非法处理。
fn open_source_file(source: &Path) -> Result<File, AppError> {
    let metadata = fs::metadata(source).map_err(|error| io_error(source, error))?;
    if !metadata.is_file() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "源文件不存在或不是普通文件",
        ));
    }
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
        let root = std::env::temp_dir().join(format!("cratestack-storage-{name}-{nanos}"));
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
    fn create_temp_file_never_truncates_existing_file() {
        let root = temp_root("unique-tmp");
        let dir = root.join(TMP_DIR);
        fs::create_dir_all(&dir).expect("创建临时目录失败");
        let existing = dir.join("upload-123.tmp");
        fs::write(&existing, b"existing").expect("写入既有文件失败");

        let first = create_temp_file(&dir).expect("应创建唯一临时文件");
        let second = create_temp_file(&dir).expect("应再次创建唯一临时文件");
        assert_ne!(first.path(), existing);
        assert_ne!(first.path(), second.path());
        assert_eq!(fs::read(&existing).expect("读取既有文件失败"), b"existing");
        assert_eq!(fs::read(first.path()).expect("读取临时文件失败"), b"");
        assert_eq!(fs::read(second.path()).expect("读取临时文件失败"), b"");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_across_devices_stages_target_and_removes_source() {
        let root = temp_root("cross-device");
        let tmp_dir = root.join(TMP_DIR);
        fs::create_dir_all(&tmp_dir).expect("创建临时目录失败");
        let staging_dir = root.join("cargo/hosted");
        fs::create_dir_all(&staging_dir).expect("创建目标目录失败");
        let mut source = create_temp_file(&tmp_dir).expect("创建源临时文件失败");
        source
            .as_file_mut()
            .write_all(b"payload")
            .expect("写入源临时文件失败");
        let source_path = source.path().to_path_buf();
        let target = staging_dir.join("target.bin");
        let (_, source_temp) = source.into_parts();

        copy_across_devices(source_temp, &target).expect("跨设备复制应成功");

        assert_eq!(fs::read(&target).expect("读取目标文件失败"), b"payload");
        assert!(!source_path.exists(), "迁移成功后应删除源临时文件");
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
        let mut source = create_temp_file(&tmp_dir).expect("创建源临时文件失败");
        source
            .as_file_mut()
            .write_all(b"payload")
            .expect("写入源临时文件失败");
        let source_path = source.path().to_path_buf();
        let (_, source_temp) = source.into_parts();
        let target = root.join("missing-dir/target.bin");

        let error = copy_across_devices(source_temp, &target).expect_err("目标目录不存在应失败");

        assert_eq!(error.code(), ErrorCode::InternalError);
        assert!(!target.exists(), "失败时目标路径不应出现任何文件");
        assert!(!source_path.exists(), "失败时临时源文件应自动清理");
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

    #[test]
    fn rejects_windows_unsafe_storage_paths_cross_platform() {
        let root = temp_root("windows-unsafe");
        let storage = LocalStorage::new(&root, false);
        let mut unsafe_paths = vec![
            "cargo/con/index",
            "cargo/aux/file.txt",
            "cargo/tail./a",
            "cargo/a:b",
        ];
        // Windows 上反斜杠是原生分隔符，会先被 Path 解析为多段并在 StorageRelativePath
        // 中归一为 `/`；非 Windows 上它属于单个路径段里的非法字符。
        if cfg!(not(windows)) {
            unsafe_paths.push("cargo\\hosted\\a");
        }
        for relative in unsafe_paths {
            let error = storage
                .resolve(Path::new(relative))
                .expect_err("应拒绝 Windows 不安全路径");
            assert_eq!(
                error.code(),
                ErrorCode::CargoExportFileNameInvalid,
                "{relative}"
            );
        }
        #[cfg(windows)]
        {
            let resolved = storage
                .resolve(Path::new("cargo\\hosted\\a"))
                .expect("Windows 原生分隔符路径应可解析");
            assert!(resolved.ends_with(Path::new("cargo").join("hosted").join("a")));
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn root_is_absolute_after_construction() {
        let root = temp_root("absolute-root");
        let storage = LocalStorage::new(&root, false);
        assert!(storage.root().is_absolute());
        assert_eq!(storage.root(), normalize(&root));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_normalizes_dot_segments_before_joining_root() {
        let root = temp_root("resolve-dot");
        let storage = LocalStorage::new(&root, false);
        let resolved = storage
            .resolve(Path::new("./dir/./file.txt"))
            .expect("应接受含 . 段的相对路径");
        assert_eq!(resolved, storage.root().join("dir").join("file.txt"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn storage_relative_slash_path_returns_slash_relative_path() {
        let root = temp_root("relative-slash");
        let file = root.join("cargo/hosted/demo-1.0.0.crate");
        assert_eq!(
            storage_relative_slash_path(&file, &root).as_deref(),
            Some("cargo/hosted/demo-1.0.0.crate")
        );
        assert_eq!(storage_relative_slash_path(&root, &root), None);
        assert_eq!(
            storage_relative_slash_path(Path::new("/outside/elsewhere"), &root),
            None
        );
        assert_eq!(
            storage_relative_slash_path(&root.join("cargo/con/index"), &root),
            None
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn normalize_cleans_lexical_segments_without_filesystem() {
        let root = temp_root("lexical-normalize");
        let unresolved = root.join("nested").join("..").join("file.txt");
        assert_eq!(normalize(&unresolved), root.join("file.txt"));
        assert_eq!(
            normalize(Path::new("a/./b//c")),
            Path::new("a").join("b").join("c")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_is_within_accepts_descendants_and_rejects_siblings() {
        let root = temp_root("within");
        let child = root.join("a").join("b.bin");
        let sibling = root.with_file_name("cratestack-storage-within-sibling");
        assert!(path_is_within(&root, &root));
        assert!(path_is_within(&root, &child));
        assert!(!path_is_within(&root, &sibling));
        assert!(!path_is_within(&child, &root));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(windows))]
    #[test]
    fn io_path_keeps_lexical_path_outside_windows() {
        let deep = PathBuf::from("a").join("b".repeat(300));
        assert_eq!(io_path(&deep), deep);
    }

    #[cfg(windows)]
    #[test]
    fn resolve_applies_verbatim_prefix_for_long_windows_paths() {
        let root = temp_root("long-path");
        let storage = LocalStorage::new(&root, false);
        let mut relative = PathBuf::from("cargo").join("hosted");
        for _ in 0..16 {
            relative.push("segment-abcdefghij");
        }
        relative.push("payload.bin");
        assert!(relative.as_os_str().len() > 240);
        let resolved = storage.resolve(&relative).expect("长路径应可解析");
        assert!(
            resolved.to_string_lossy().starts_with(r"\\?\"),
            "{} ",
            resolved.display()
        );
        let mut cursor = Cursor::new(b"long-path-payload".to_vec());
        let stored = storage
            .save(&relative, &mut cursor)
            .expect("长路径应可写入");
        assert_eq!(stored.relative_path, relative);
        assert_eq!(
            fs::read(&resolved).expect("读取长路径失败"),
            b"long-path-payload"
        );
        storage.remove(&relative).expect("删除长路径失败");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn paths_equal_ignores_verbatim_prefix_for_long_windows_paths() {
        let root = temp_root("compare-long");
        let mut relative = PathBuf::from("cargo").join("hosted");
        for _ in 0..16 {
            relative.push("segment-abcdefghij");
        }
        relative.push("payload.bin");
        let normal = root.join(&relative);
        let verbatim = io_path(&normal);
        assert!(normal.to_string_lossy().len() > 240);
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        assert!(paths_equal(&normal, &verbatim));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn resolve_normalizes_case_aliases_on_windows() {
        let root = temp_root("case-alias");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"alias".to_vec());
        let stored = storage
            .save(Path::new("Cargo/Hosted/Demo.Crate"), &mut cursor)
            .expect("保存失败");
        assert_eq!(
            stored.relative_path,
            PathBuf::from("cargo").join("hosted").join("demo.crate")
        );
        assert!(
            storage
                .exists(Path::new("CARGO/HOSTED/DEMO.CRATE"))
                .expect("查询失败")
        );
        storage
            .remove(Path::new("CARGO/HOSTED/DEMO.CRATE"))
            .expect("删除失败");
        assert!(
            !storage
                .exists(Path::new("cargo/hosted/demo.crate"))
                .expect("查询失败")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(windows))]
    #[test]
    fn resolve_preserves_case_outside_windows() {
        let root = temp_root("case-sensitive");
        let storage = LocalStorage::new(&root, false);
        let mut cursor = Cursor::new(b"alias".to_vec());
        let stored = storage
            .save(Path::new("Cargo/Hosted/Demo.Crate"), &mut cursor)
            .expect("保存失败");
        assert_eq!(
            stored.relative_path,
            PathBuf::from("Cargo").join("Hosted").join("Demo.Crate")
        );
        assert!(
            storage
                .exists(Path::new("Cargo/Hosted/Demo.Crate"))
                .expect("查询失败")
        );
        assert!(
            !storage
                .exists(Path::new("cargo/hosted/demo.crate"))
                .expect("查询失败")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
