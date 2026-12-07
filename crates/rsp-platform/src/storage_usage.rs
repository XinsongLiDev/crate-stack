//! 存储占用统计：把「数据库登记字节」与「磁盘实际占用」并列给出。
//!
//! 数据库里的 `size_bytes` 只是登记值，孤儿文件、清单、索引、临时目录与日志都不会计入；
//! 本模块遍历 `storage.root` 下的一级目录，按文件系统元数据累加真实字节数，
//! 再与登记值比较，暴露「磁盘上多出来的部分」。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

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
    /// 本次快照是否来自缓存（未重新遍历磁盘）。
    pub cached: bool,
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
            cached: false,
            duration_ms: scanned.duration_ms,
            scanned_at: Utc::now(),
        })
    }
}

/// 扫描结果缓存：让轮询与多标签页共用同一份快照。
///
/// 全量遍历 `data/` 在 rustup 镜像达到数十 GB 时需要数秒，只靠前端定时刷新会让每个
/// 浏览器各自触发一次遍历。缓存命中时直接返回上一次的真实扫描结果，`duration_ms` 与
/// `scanned_at` 保持原值，便于前端看出「这是什么时候扫的」。
#[derive(Debug)]
pub struct StorageUsageCache {
    inner: Mutex<Option<CachedUsage>>,
    ttl: Duration,
}

#[derive(Debug, Clone)]
struct CachedUsage {
    view: Arc<StorageUsageView>,
    stored_at: Instant,
}

impl StorageUsageCache {
    /// 按有效期构造缓存；`ttl` 为 0 表示不缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(None),
            ttl,
        }
    }

    /// 按毫秒构造缓存。
    pub fn with_ttl_millis(ttl_ms: u64) -> Self {
        Self::new(Duration::from_millis(ttl_ms))
    }

    /// 有效期。
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 是否启用缓存。
    pub fn enabled(&self) -> bool {
        !self.ttl.is_zero()
    }

    /// 取未过期的缓存；未命中或已过期返回 `None`，过期条目顺带清除。
    pub fn get(&self) -> Option<Arc<StorageUsageView>> {
        if !self.enabled() {
            return None;
        }
        let mut guard = self.lock();
        let cached = guard.as_ref()?;
        if cached.stored_at.elapsed() >= self.ttl {
            *guard = None;
            return None;
        }
        Some(Arc::clone(&cached.view))
    }

    /// 写入一次真实扫描结果。
    pub fn put(&self, view: &StorageUsageView) {
        if !self.enabled() {
            return;
        }
        let mut guard = self.lock();
        *guard = Some(CachedUsage {
            view: Arc::new(view.clone()),
            stored_at: Instant::now(),
        });
    }

    /// 丢弃缓存，下一次请求必然重新扫描。
    pub fn invalidate(&self) {
        *self.lock() = None;
    }

    /// 中毒的互斥锁按数据可用处理，避免一次 panic 之后统计永久失败。
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<CachedUsage>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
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
    let root = absolutize(root);
    let inbox = absolutize(inbox);
    let logs = absolutize(logs);
    let root = root.as_path();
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

/// 路径转展示字符串，非 UTF-8 时退回 `display`。
///
/// 调用方保证传入的已经是绝对路径（`scan_all` 会先 `absolutize`），
/// 因此响应里不会再出现 `./data` 这种随工作目录变化的相对路径。
fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 把配置里的路径规范化为绝对路径。
///
/// 优先 `canonicalize`（同时消解 `..` 与符号链接，让 `starts_with` 判断可靠）；
/// 目录尚未创建或被权限拒绝时退回 `std::path::absolute`（只做拼接与 `..` 归一），
/// 两者都失败时原样返回，保证统计流程不因路径规范化中断。
fn absolutize(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(_) => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// 毫秒耗时，超出 u64 时饱和。
fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 临时目录：平台层没有 tempfile 依赖，用进程号 + 序号手工隔离。
    fn temp_root(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "rsp-storage-usage-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&base).expect("创建临时目录");
        base
    }

    fn write_file(path: &Path, len: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建父目录");
        }
        fs::write(path, vec![b'x'; len]).expect("写入测试文件");
    }

    #[test]
    fn scan_reports_absolute_paths() {
        let root = temp_root("abs");
        write_file(&root.join(CARGO_DIRECTORY).join("a.crate"), 16);
        let (root, inbox, logs) = (root.clone(), root.join(INBOX_DIRECTORY), root.join("logs"));

        let scanned = scan_all(&root, &inbox, &logs).expect("扫描成功");

        assert!(
            scanned.root.is_absolute(),
            "root 必须规范化：{:?}",
            scanned.root
        );
        assert_eq!(scanned.root, fs::canonicalize(&root).expect("规范化"));
        for entry in &scanned.entries {
            assert!(
                Path::new(&entry.path).is_absolute(),
                "{} 的路径必须是绝对路径：{}",
                entry.key,
                entry.path
            );
        }
        let cargo = scanned
            .entries
            .iter()
            .find(|entry| entry.key == CARGO_DIRECTORY)
            .expect("存在 cargo 条目");
        assert_eq!(cargo.bytes, 16);
        assert!(!cargo.external);
        fs::remove_dir_all(&root).expect("清理临时目录");
    }

    #[test]
    fn relative_root_is_normalized_and_marks_external_dirs() {
        let root = temp_root("rel");
        let outside = temp_root("outside");
        write_file(&root.join(CARGO_DIRECTORY).join("a.crate"), 8);
        write_file(&outside.join("x.log"), 4);

        let scanned = scan_all(&root, &root.join(INBOX_DIRECTORY), &outside).expect("扫描成功");

        let logs = scanned
            .entries
            .iter()
            .find(|entry| entry.key == LOGS_KEY)
            .expect("存在 logs 条目");
        assert!(logs.external, "日志目录位于存储根目录之外");
        assert_eq!(logs.bytes, 4);
        fs::remove_dir_all(&root).expect("清理临时目录");
        fs::remove_dir_all(&outside).expect("清理外部目录");
    }

    #[test]
    fn cache_returns_snapshot_until_invalidated() {
        let cache = StorageUsageCache::new(Duration::from_secs(60));
        assert!(cache.enabled());
        assert!(cache.get().is_none());

        let view = sample_view(7);
        cache.put(&view);
        let cached = cache.get().expect("命中缓存");
        assert_eq!(cached.total_bytes, 7);

        cache.invalidate();
        assert!(cache.get().is_none());
    }

    #[test]
    fn zero_ttl_disables_cache() {
        let cache = StorageUsageCache::with_ttl_millis(0);
        assert!(!cache.enabled());
        cache.put(&sample_view(3));
        assert!(cache.get().is_none());
    }

    #[test]
    fn expired_entry_is_dropped() {
        let cache = StorageUsageCache::new(Duration::from_millis(10));
        cache.put(&sample_view(5));
        std::thread::sleep(Duration::from_millis(20));
        assert!(cache.get().is_none());
    }

    fn sample_view(total_bytes: u64) -> StorageUsageView {
        StorageUsageView {
            storage_root: "/tmp/data".to_owned(),
            filesystem: StorageFilesystemView {
                total_bytes: 0,
                used_bytes: 0,
                available_bytes: 0,
                usage_percent: 0.0,
            },
            entries: Vec::new(),
            total_bytes,
            external_bytes: 0,
            database_bytes: 0,
            managed_bytes: total_bytes,
            unregistered_bytes: 0,
            truncated: false,
            cached: false,
            duration_ms: 12,
            scanned_at: Utc::now(),
        }
    }
}
