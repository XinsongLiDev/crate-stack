//! 导出文件保留清理与导入 staging 清理。
//!
//! 本模块实现 ExportRetentionCleanupScheduler 与 `ImportStagingCleanupScheduler`：
//!
//! - 导出目录按「集合」整组清理：多卷 tar 与 Cargo 多 registry 包不能只删一部分，
//!   因此以 `*-manifest.json` 为锚点，把清单引用到的同目录文件并入同一组；
//! - 组内最新修改时间早于 TTL 时整组删除；`max_total_bytes > 0` 时再按组从旧到新
//!   整组删除，直到总量不超限，隐藏临时文件（`.` 开头）不参与容量清理；
//! - 导入 staging 只清理已知临时目录中超过 TTL 的普通文件，不触碰业务文件。
//!
//! 所有 IO 都是阻塞调用，调用方必须在 `tokio::task::spawn_blocking` 中使用。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rsp_common::{AppError, ErrorCode};
use rsp_config::ExportRetentionConfig;

use super::LocalStorage;

/// 导出目录相对路径。
pub const EXPORT_DIRECTORY: &str = "exports";
/// 直接 multipart 导入遗留文件目录。
pub const IMPORT_DIRECTORY: &str = "imports";
/// rustup 导入 staging 目录。
pub const RUSTUP_STAGING_DIRECTORY: &str = "rustup/imports/staging";
/// Cargo 仓库根目录，其下每个 registry 都有 `imports/staging`。
pub const CARGO_DIRECTORY: &str = "cargo";
/// 各 registry 下的 staging 目录名。
const STAGING_DIRECTORY_NAME: &str = "staging";
/// 多卷清单文件名后缀。
const MANIFEST_SUFFIX: &str = "-manifest.json";

/// 清理导出目录中的过期集合与超出容量上限的历史集合，返回删除的文件数。
pub fn cleanup_expired_exports(
    storage: &LocalStorage,
    config: &ExportRetentionConfig,
) -> Result<usize, AppError> {
    cleanup_expired_exports_at(storage, config, now_millis())
}

fn cleanup_expired_exports_at(
    storage: &LocalStorage,
    config: &ExportRetentionConfig,
    now_ms: i64,
) -> Result<usize, AppError> {
    let root = storage.resolve(Path::new(EXPORT_DIRECTORY))?;
    if !root.is_dir() {
        return Ok(0);
    }
    let files = list_regular_files(&root)?;
    let cutoff = now_ms.saturating_sub(i64::try_from(config.ttl_ms).unwrap_or(i64::MAX));
    let mut deleted = 0_usize;
    let mut retained: Vec<Vec<PathBuf>> = Vec::new();
    for group in build_retention_groups(&root, &files) {
        if last_modified_millis_of_group(&group) < cutoff {
            deleted += delete_group(&group)?;
        } else {
            retained.push(group);
        }
    }
    deleted += cleanup_by_total_size(retained, config.max_total_bytes)?;
    Ok(deleted)
}

/// 清理导入 staging 与直接导入遗留的过期文件，返回删除的文件数。
pub fn cleanup_import_staging(storage: &LocalStorage, ttl_ms: u64) -> Result<usize, AppError> {
    cleanup_import_staging_at(storage, ttl_ms, now_millis())
}

fn cleanup_import_staging_at(
    storage: &LocalStorage,
    ttl_ms: u64,
    now_ms: i64,
) -> Result<usize, AppError> {
    let cutoff = now_ms.saturating_sub(i64::try_from(ttl_ms).unwrap_or(i64::MAX));
    let mut deleted = 0_usize;
    for relative in [IMPORT_DIRECTORY, RUSTUP_STAGING_DIRECTORY] {
        let directory = storage.resolve(Path::new(relative))?;
        deleted += cleanup_files_in(&directory, cutoff)?;
    }
    let cargo_root = storage.resolve(Path::new(CARGO_DIRECTORY))?;
    let registries = match fs::read_dir(&cargo_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(deleted),
        Err(error) => {
            tracing::warn!(path = %cargo_root.display(), %error, "读取 Cargo 仓库目录失败");
            return Ok(deleted);
        }
    };
    for entry in registries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let staging = path.join("imports").join(STAGING_DIRECTORY_NAME);
        deleted += cleanup_files_in(&staging, cutoff)?;
    }
    Ok(deleted)
}

fn cleanup_files_in(directory: &Path, cutoff: i64) -> Result<usize, AppError> {
    if !directory.is_dir() {
        return Ok(0);
    }
    let mut deleted = 0_usize;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(path = %directory.display(), %error, "读取导入临时目录失败");
            return Ok(deleted);
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        if last_modified_millis(&path) >= cutoff {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => deleted += 1,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "删除导入临时文件失败");
            }
        }
    }
    Ok(deleted)
}

fn list_regular_files(root: &Path) -> Result<Vec<PathBuf>, AppError> {
    let mut files = Vec::new();
    let entries = fs::read_dir(root).map_err(|error| io_error(root, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| io_error(root, error))?;
        if entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            files.push(entry.path());
        }
    }
    Ok(files)
}

/// 以 `*-manifest.json` 为锚点把导出文件分组，未被引用的文件各自成组。
fn build_retention_groups(root: &Path, files: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let mut claimed: HashSet<PathBuf> = HashSet::new();
    let mut groups: Vec<Vec<PathBuf>> = Vec::new();
    for file in files {
        let is_manifest = file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(MANIFEST_SUFFIX));
        if !is_manifest {
            continue;
        }
        let mut group = vec![file.clone()];
        claimed.insert(file.clone());
        for referenced in manifest_references(root, file) {
            if claimed.insert(referenced.clone()) {
                group.push(referenced);
            }
        }
        groups.push(group);
    }
    for file in files {
        if !claimed.contains(file) {
            groups.push(vec![file.clone()]);
        }
    }
    groups
}

/// 保留清理关心的导出清单字段；未知字段忽略，缺失数组按空处理。
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetentionManifest {
    #[serde(default)]
    volumes: Vec<RetentionManifestFile>,
    #[serde(default)]
    repositories: Vec<RetentionManifestFile>,
}

/// 清单中带 `fileName` 的文件条目。
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetentionManifestFile {
    file_name: Option<String>,
}

/// 读取清单中 `volumes[]` 与 `repositories[]` 的 `fileName` 引用，只保留同目录的普通文件。
fn manifest_references(root: &Path, manifest_path: &Path) -> Vec<PathBuf> {
    let bytes = match fs::read(manifest_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(path = %manifest_path.display(), %error, "读取导出清单失败，按独立文件清理");
            return Vec::new();
        }
    };
    let manifest: RetentionManifest = match serde_json::from_slice(&bytes) {
        Ok(manifest) => manifest,
        Err(error) => {
            tracing::warn!(path = %manifest_path.display(), %error, "解析导出清单失败，按独立文件清理");
            return Vec::new();
        }
    };
    let mut references = Vec::new();
    for entry in manifest.volumes.iter().chain(manifest.repositories.iter()) {
        let Some(file_name) = entry.file_name.as_deref() else {
            continue;
        };
        if !is_safe_file_name(file_name) {
            continue;
        }
        let candidate = root.join(file_name);
        if candidate.is_file() {
            references.push(candidate);
        }
    }
    references
}

fn is_safe_file_name(file_name: &str) -> bool {
    !file_name.trim().is_empty()
        && !file_name.contains('/')
        && !file_name.contains('\\')
        && !file_name.contains("..")
}

fn cleanup_by_total_size(
    groups: Vec<Vec<PathBuf>>,
    max_total_bytes: i64,
) -> Result<usize, AppError> {
    if max_total_bytes <= 0 || groups.is_empty() {
        return Ok(0);
    }
    let mut total_bytes = 0_i64;
    for group in &groups {
        total_bytes = total_bytes.saturating_add(group_size_bytes(group));
    }
    if total_bytes <= max_total_bytes {
        return Ok(0);
    }
    let mut candidates: Vec<Vec<PathBuf>> = groups
        .into_iter()
        .filter(|group| !group.iter().any(|path| is_temporary_file(path)))
        .collect();
    candidates.sort_by_key(|group| last_modified_millis_of_group(group));
    let mut deleted = 0_usize;
    for candidate in candidates {
        if total_bytes <= max_total_bytes {
            break;
        }
        let bytes = group_size_bytes(&candidate);
        let removed = delete_group(&candidate)?;
        if removed > 0 {
            total_bytes = total_bytes.saturating_sub(bytes);
            deleted += removed;
            tracing::info!(
                files = removed,
                bytes,
                "导出目录超过容量上限，已整组删除历史导出文件"
            );
        }
    }
    if total_bytes > max_total_bytes {
        tracing::warn!(
            remaining = total_bytes,
            max = max_total_bytes,
            "导出目录仍超过容量上限，隐藏临时文件不参与容量清理"
        );
    }
    Ok(deleted)
}

fn is_temporary_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

fn group_size_bytes(group: &[PathBuf]) -> i64 {
    let mut total = 0_i64;
    for path in group {
        if let Ok(metadata) = fs::metadata(path) {
            total = total.saturating_add(i64::try_from(metadata.len()).unwrap_or(i64::MAX));
        }
    }
    total
}

fn delete_group(group: &[PathBuf]) -> Result<usize, AppError> {
    let mut deleted = 0_usize;
    for path in group {
        match fs::remove_file(path) {
            Ok(()) => deleted += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "删除导出文件失败");
            }
        }
    }
    Ok(deleted)
}

fn last_modified_millis_of_group(group: &[PathBuf]) -> i64 {
    group
        .iter()
        .map(|path| last_modified_millis(path))
        .max()
        .unwrap_or(i64::MIN)
}

/// 读取最后修改时间，失败时按最旧处理，便于优先淘汰异常文件。
fn last_modified_millis(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(i64::MIN)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn io_error(path: &Path, error: std::io::Error) -> AppError {
    tracing::error!(path = %path.display(), %error, "导出目录清理失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_storage(name: &str) -> (LocalStorage, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("rsp-retention-{name}-{nanos}"));
        (LocalStorage::new(root.clone(), false), root)
    }

    fn write_file(root: &Path, relative: &str, content: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建目录失败");
        }
        fs::write(path, content).expect("写入文件失败");
    }

    fn set_modified_millis(root: &Path, relative: &str, millis: u64) {
        let path = root.join(relative);
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("打开文件设置修改时间失败");
        let modified = UNIX_EPOCH + std::time::Duration::from_millis(millis);
        file.set_times(fs::FileTimes::new().set_modified(modified))
            .expect("设置文件修改时间失败");
    }

    #[test]
    fn expired_manifest_group_is_deleted_as_a_whole() {
        let (storage, root) = temp_storage("group");
        write_file(
            &root,
            "exports/set-manifest.json",
            br#"{"volumes":[{"fileName":"set-volume-1.tar"}]}"#,
        );
        write_file(&root, "exports/set-volume-1.tar", b"volume");
        set_modified_millis(&root, "exports/set-manifest.json", 1_000_000);
        set_modified_millis(&root, "exports/set-volume-1.tar", 1_000_000);
        let config = ExportRetentionConfig {
            ttl_ms: 0,
            cleanup_delay_ms: 3_600_000,
            max_total_bytes: 0,
        };
        let deleted = cleanup_expired_exports_at(&storage, &config, 2_000_000).expect("清理应成功");
        assert_eq!(deleted, 2);
        assert!(!root.join("exports/set-volume-1.tar").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fresh_export_is_retained() {
        let (storage, root) = temp_storage("fresh");
        write_file(&root, "exports/fresh.tar", b"payload");
        let config = ExportRetentionConfig::default();
        let deleted = cleanup_expired_exports(&storage, &config).expect("清理应成功");
        assert_eq!(deleted, 0);
        assert!(root.join("exports/fresh.tar").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn total_size_limit_removes_oldest_group_first() {
        let (storage, root) = temp_storage("size");
        write_file(&root, "exports/old.tar", &[0_u8; 16]);
        set_modified_millis(&root, "exports/old.tar", 1_000_000);
        write_file(&root, "exports/new.tar", &[0_u8; 16]);
        set_modified_millis(&root, "exports/new.tar", 2_000_000);
        let config = ExportRetentionConfig {
            ttl_ms: 604_800_000,
            cleanup_delay_ms: 3_600_000,
            max_total_bytes: 20,
        };
        let deleted = cleanup_expired_exports_at(&storage, &config, 2_000_000).expect("清理应成功");
        assert_eq!(deleted, 1);
        assert!(!root.join("exports/old.tar").exists());
        assert!(root.join("exports/new.tar").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn import_staging_cleanup_only_touches_known_directories() {
        let (storage, root) = temp_storage("staging");
        write_file(&root, "imports/stale.zip", b"stale");
        write_file(&root, "rustup/imports/staging/stale.tar", b"stale");
        write_file(&root, "cargo/hosted/imports/staging/stale.crate", b"stale");
        write_file(&root, "cargo/hosted/uploads/keep.crate", b"keep");
        for relative in [
            "imports/stale.zip",
            "rustup/imports/staging/stale.tar",
            "cargo/hosted/imports/staging/stale.crate",
        ] {
            set_modified_millis(&root, relative, 1_000_000);
        }
        let deleted = cleanup_import_staging_at(&storage, 0, 2_000_000).expect("清理应成功");
        assert_eq!(deleted, 3);
        assert!(root.join("cargo/hosted/uploads/keep.crate").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
