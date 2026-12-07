//! 存储占用统计：把「数据库登记字节」与「磁盘实际占用」并列给出。
//!
//! 数据库里的 `size_bytes` 只是登记值，孤儿文件、清单、索引、临时目录与日志都不会计入；
//! 本模块遍历 `storage.root` 下的一级目录，按文件系统元数据累加真实字节数，
//! 再与登记值比较，暴露「磁盘上多出来的部分」。

use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::{DirectoryUsage, FilesystemSpace, UsageLimits, filesystem_space, scan_directory};
use sea_orm::DatabaseConnection;
use serde::Serialize;

use crate::dashboard::distinct_storage_bytes;

/// Cargo 数据目录名。
const CARGO_DIRECTORY: &str = "cargo";
/// rustup 数据目录名。
const RUSTUP_DIRECTORY: &str = "rustup";
/// 导出包目录名。
const EXPORT_DIRECTORY: &str = "exports";
/// 导入暂存目录名。
const IMPORT_DIRECTORY: &str = "imports";
/// 临时目录名。
const TMP_DIRECTORY: &str = "tmp";
/// 收件箱默认目录名。
const INBOX_DIRECTORY: &str = "import-inbox";
/// 日志目录展示键名。
const LOGS_KEY: &str = "logs";

/// 单个目录的实际占用。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageEntry {
    /// 目录键名，固定取值：`cargo` / `rustup` / `exports` / `imports` / `import-inbox` / `tmp` / `logs`。
    pub key: String,
    /// 目录绝对路径。
    pub path: String,
    /// 目录是否存在。
    pub exists: bool,
    /// 普通文件字节数之和。
    pub bytes: u64,
    /// 普通文件数。
    pub file_count: u64,
    /// 子目录数。
    pub directory_count: u64,
    /// 未计入的条目数（符号链接、特殊文件、超深度目录、读取失败项）。
    pub skipped_count: u64,
    /// 是否因遍历预算耗尽而提前结束。
    pub truncated: bool,
    /// 是否位于存储根目录之外（日志目录与外部配置的收件箱）。
    pub external: bool,
}

/// 文件系统容量。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageFilesystemView {
    /// 总容量字节数，0 表示平台不支持探测。
    pub total_bytes: u64,
    /// 已占用字节数。
    pub used_bytes: u64,
    /// 可写入余量字节数。
    pub available_bytes: u64,
    /// 已用占比（0..100）。
    pub usage_percent: f32,
}

/// 存储占用统计响应。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageView {
    /// 存储根目录绝对路径。
    pub storage_root: String,
    /// 存储根目录所在文件系统的容量。
    pub filesystem: StorageFilesystemView,
    /// 各一级目录的实际占用，按 `bytes` 降序。
    pub entries: Vec<StorageUsageEntry>,
    /// 存储根目录下各目录字节数之和。
    pub total_bytes: u64,
    /// 位于存储根目录之外的目录字节数之和（日志目录等）。
    pub external_bytes: u64,
    /// 数据库登记的制品去重字节数。
    pub database_bytes: i64,
    /// `cargo` + `rustup` 的实际字节数。
    pub managed_bytes: u64,
    /// 实际字节数与登记字节数之差，正数表示磁盘上存在未被登记的文件。
    pub unregistered_bytes: i64,
    /// 是否有目录因遍历预算耗尽被截断。
    pub truncated: bool,
    /// 扫描耗时（毫秒）。
    pub duration_ms: u64,
    /// 扫描完成时间。
    pub scanned_at: DateTime<Utc>,
}

/// 存储占用统计服务。
#[derive(Debug, Clone)]
pub struct StorageUsageService {
    config: Config,
    db: DatabaseConnection,
}

impl StorageUsageService {
    /// 构造服务。
    pub fn new(config: Config, db: DatabaseConnection) -> Self {
        Self { config, db }
    }

    /// 采集一次存储占用快照。
    ///
    /// 目录遍历是阻塞 IO，统一放到 `spawn_blocking` 中执行；数据库统计与遍历串行，
    /// 避免同时给磁盘与数据库施压。单个目录读取失败不会让整体失败，只会体现在
    /// `skipped_count` 上。
    pub async fn snapshot(&self) -> Result<StorageUsageView, AppError> {
        let database_bytes = distinct_storage_bytes(&self.db).await?;
        let root = self.config.storage.root.clone();
        let inbox = self.config.local_scan.effective_import_inbox_root(&root);
        let logs = self.config.logging.directory.clone();
        let scanned = tokio::task::spawn_blocking(move || scan_all(&root, &inbox, &logs))
            .await
            .map_err(|error| {
                AppError::with_source(
                    AppError::new(ErrorCode::InternalError),
                    std::io::Error::other(error.to_string()),
                )
            })??;

        let mut entries = scanned.entries;
        entries.sort_by(|left, right| right.bytes.cmp(&left.bytes).then(left.key.cmp(&right.key)));
        let total_bytes = entries
            .iter()
            .filter(|entry| !entry.external)
            .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes));
        let external_bytes = entries
            .iter()
            .filter(|entry| entry.external)
            .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes));
        let managed_bytes = entries
            .iter()
            .filter(|entry| entry.key == CARGO_DIRECTORY || entry.key == RUSTUP_DIRECTORY)
            .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes));
        let unregistered_bytes = i64::try_from(managed_bytes)
            .unwrap_or(i64::MAX)
            .saturating_sub(database_bytes);
        let truncated = entries.iter().any(|entry| entry.truncated);

        Ok(StorageUsageView {
            storage_root: display_path(&scanned.root),
            filesystem: StorageFilesystemView {
                total_bytes: scanned.filesystem.total_bytes,
                used_bytes: scanned.filesystem.used_bytes,
                available_bytes: scanned.filesystem.available_bytes,
                usage_percent: scanned.filesystem.usage_percent(),
            },
            entries,
            total_bytes,
            external_bytes,
            database_bytes,
            managed_bytes,
            unregistered_bytes,
            truncated,
            duration_ms: scanned.duration_ms,
            scanned_at: Utc::now(),
        })
    }
}

/// 阻塞扫描的结果。
struct ScanResult {
    root: PathBuf,
    filesystem: FilesystemSpace,
    entries: Vec<StorageUsageEntry>,
    duration_ms: u64,
}

/// 遍历全部候选目录，并顺带读取文件系统容量。
fn scan_all(root: &Path, inbox: &Path, logs: &Path) -> Result<ScanResult, AppError> {
    let started = Instant::now();
    let filesystem = if root.is_dir() {
        filesystem_space(root)?
    } else {
        FilesystemSpace {
            total_bytes: 0,
            available_bytes: 0,
            used_bytes: 0,
        }
    };
    let limits = UsageLimits::default();
    let mut candidates: Vec<(&str, PathBuf)> = vec![
        (CARGO_DIRECTORY, root.join(CARGO_DIRECTORY)),
        (RUSTUP_DIRECTORY, root.join(RUSTUP_DIRECTORY)),
        (EXPORT_DIRECTORY, root.join(EXPORT_DIRECTORY)),
        (IMPORT_DIRECTORY, root.join(IMPORT_DIRECTORY)),
        (INBOX_DIRECTORY, inbox.to_path_buf()),
        (TMP_DIRECTORY, root.join(TMP_DIRECTORY)),
        (LOGS_KEY, logs.to_path_buf()),
    ];
    candidates.dedup_by(|left, right| left.1 == right.1);

    let mut entries = Vec::with_capacity(candidates.len());
    let mut seen: Vec<PathBuf> = Vec::with_capacity(candidates.len());
    for (key, path) in candidates {
        if seen.iter().any(|existing| existing == &path) {
            continue;
        }
        let usage = scan_directory(&path, limits).map_err(map_scan_error)?;
        entries.push(to_entry(key, &path, root, &usage));
        seen.push(path);
    }

    Ok(ScanResult {
        root: root.to_path_buf(),
        filesystem,
        entries,
        duration_ms: elapsed_millis(started),
    })
}

/// 把目录扫描结果映射为响应条目。
fn to_entry(key: &str, path: &Path, root: &Path, usage: &DirectoryUsage) -> StorageUsageEntry {
    StorageUsageEntry {
        key: key.to_owned(),
        path: display_path(path),
        exists: usage.exists,
        bytes: usage.bytes,
        file_count: usage.file_count,
        directory_count: usage.directory_count,
        skipped_count: usage.skipped_count,
        truncated: usage.truncated,
        external: !path.starts_with(root),
    }
}

/// 目录遍历失败统一转换为内部错误，附带路径便于排查。
fn map_scan_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "统计存储目录占用失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 路径转展示字符串，保留原始绝对路径，非 UTF-8 时退回 `display`。
fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 毫秒耗时，超出 u64 时饱和。
fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
