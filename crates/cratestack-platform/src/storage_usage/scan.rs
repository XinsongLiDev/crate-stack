//! 深度扫描：逐目录递归统计并映射为响应条目（阻塞 IO，由调用方放进 `spawn_blocking`）。

use std::path::PathBuf;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::{DirectoryUsage, UsageLimits, scan_directory};

use super::StorageUsageEntry;
use super::layout::{LayoutDir, display_path};

/// 逐个目录递归统计；顺序与 `layout.dirs` 一致。
pub(super) fn scan_paths(
    paths: &[PathBuf],
    limits: UsageLimits,
) -> Result<Vec<DirectoryUsage>, AppError> {
    let mut usages = Vec::with_capacity(paths.len());
    for path in paths {
        usages.push(scan_directory(path, limits).map_err(map_scan_error)?);
    }
    Ok(usages)
}

/// 把目录信息与扫描结果映射为响应条目。
pub(super) fn to_entry(
    dir: &LayoutDir,
    usage: Option<&DirectoryUsage>,
    database: Option<(u64, u64)>,
) -> StorageUsageEntry {
    let (database_bytes, database_files) = database.unwrap_or((0, 0));
    let database_bytes = i64::try_from(database_bytes).unwrap_or(i64::MAX);
    match usage {
        Some(usage) => StorageUsageEntry {
            key: dir.key.clone(),
            path: display_path(&dir.path),
            exists: dir.exists,
            bytes: usage.bytes,
            file_count: usage.file_count,
            directory_count: usage.directory_count,
            skipped_count: usage.skipped_count,
            truncated: usage.truncated,
            external: dir.external,
            database_bytes,
            scanned: true,
        },
        None => StorageUsageEntry {
            key: dir.key.clone(),
            path: display_path(&dir.path),
            exists: dir.exists,
            bytes: 0,
            file_count: database_files,
            directory_count: 0,
            skipped_count: 0,
            truncated: false,
            external: dir.external,
            database_bytes,
            scanned: false,
        },
    }
}

/// 按条件累加字节数。
pub(super) fn sum_where<F: Fn(&StorageUsageEntry) -> bool>(
    entries: &[StorageUsageEntry],
    filter: F,
) -> u64 {
    entries
        .iter()
        .filter(|entry| filter(entry))
        .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes))
}

/// 目录遍历失败统一转换为内部错误，附带路径便于排查。
fn map_scan_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "统计存储目录占用失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}
