//! 存储占用统计：两条口径并列给出——「文件系统实际使用」与「数据库登记字节」。
//!
//! 默认走低 IO 路径（`fast`）：一次 `statvfs` 拿到存储根目录所在文件系统的总容量与已用
//! 空间，一条聚合 SQL 拿到各一级目录的登记字节，全程**不遍历磁盘**。
//! 只有显式请求深度扫描（`GET /api/system/storage?scan=true`）时才递归遍历目录树，
//! 得到真实文件数与未被登记的文件（`mode = "scan"`）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::{DirectoryUsage, FilesystemSpace, UsageLimits, filesystem_space, scan_directory};
use sea_orm::{DatabaseConnection, FromQueryResult, Statement};
use serde::Serialize;
use utoipa::ToSchema;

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

/// 低 IO 模式：只读文件系统容量与数据库登记值，不遍历目录树。
pub const MODE_FAST: &str = "fast";
/// 深度扫描模式：递归遍历目录树，得到真实占用。
pub const MODE_SCAN: &str = "scan";

/// 按一级目录归并数据库登记字节的聚合 SQL。
///
/// 内层沿用仪表盘的「同一 `storage_path` 取最大 `size_bytes`」去重口径，
/// 外层用 `CASE` 把路径归到一级目录；未匹配任何目录的路径落进 `directory_key IS NULL`
/// 分组，只参与总量、不参与目录明细。整条查询不触碰文件系统。
const DIRECTORY_STORAGE_SQL: &str = "SELECT CASE WHEN storage_path LIKE 'cargo/%' THEN 'cargo' \
     WHEN storage_path LIKE 'rustup/%' THEN 'rustup' \
     WHEN storage_path LIKE 'exports/%' THEN 'exports' \
     WHEN storage_path LIKE 'imports/%' THEN 'imports' \
     WHEN storage_path LIKE 'import-inbox/%' THEN 'import-inbox' \
     WHEN storage_path LIKE 'tmp/%' THEN 'tmp' \
     ELSE NULL END AS directory_key, \
     CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS bytes, \
     CAST(COUNT(*) AS BIGINT) AS files \
     FROM (SELECT storage_path, MAX(size_bytes) AS size_bytes FROM ( \
       SELECT storage_path, size_bytes FROM artifact WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL \
       UNION ALL SELECT storage_path, size_bytes FROM crate_version WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL \
       UNION ALL SELECT storage_path, size_bytes FROM rustup_package_file WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL \
       UNION ALL SELECT storage_path, size_bytes FROM proxy_cache_entry WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL \
     ) AS storage_candidates GROUP BY storage_path) AS distinct_storage \
     GROUP BY directory_key";

/// 单个目录的实际占用。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageEntry {
    /// 目录键名，固定取值：`cargo` / `rustup` / `exports` / `imports` / `import-inbox` / `tmp` / `logs`。
    pub key: String,
    /// 目录绝对路径。
    pub path: String,
    /// 目录是否存在。
    pub exists: bool,
    /// 普通文件字节数之和；未深度扫描时为 0。
    pub bytes: u64,
    /// 文件数：深度扫描时为真实文件数，低 IO 模式取数据库登记的记录数。
    pub file_count: u64,
    /// 子目录数；未深度扫描时为 0。
    pub directory_count: u64,
    /// 未计入的条目数（符号链接、特殊文件、超深度目录、读取失败项）；未扫描时为 0。
    pub skipped_count: u64,
    /// 是否因遍历预算耗尽而提前结束。
    pub truncated: bool,
    /// 是否位于存储根目录之外（日志目录与外部配置的收件箱）。
    pub external: bool,
    /// 该目录下数据库登记的字节数（零磁盘 IO，两种模式都会给出）。
    pub database_bytes: i64,
    /// 本条目的 `bytes` / `fileCount` / `directoryCount` 是否来自真实目录遍历。
    pub scanned: bool,
}

/// 文件系统容量。
#[derive(ToSchema, Debug, Clone, Copy, Serialize)]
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
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageView {
    /// 存储根目录绝对路径。
    pub storage_root: String,
    /// 统计模式：`fast`（低 IO，未遍历磁盘）或 `scan`（深度扫描）。
    pub mode: String,
    /// 存储根目录所在文件系统的容量，两种模式都由 `statvfs` 得到。
    pub filesystem: StorageFilesystemView,
    /// 各一级目录明细，按 `bytes`（深度扫描）或 `databaseBytes`（低 IO）降序。
    pub entries: Vec<StorageUsageEntry>,
    /// 存储根目录下各目录的实际字节数之和；低 IO 模式为 0。
    pub total_bytes: u64,
    /// 位于存储根目录之外的目录字节数之和（日志目录等）；低 IO 模式为 0。
    pub external_bytes: u64,
    /// 数据库登记的制品去重字节数，两种模式都会给出。
    pub database_bytes: i64,
    /// `cargo` + `rustup` 的实际字节数；低 IO 模式为 0。
    pub managed_bytes: u64,
    /// 实际字节数与登记字节数之差，正数表示磁盘上存在未被登记的文件；低 IO 模式无法判断，省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unregistered_bytes: Option<i64>,
    /// 是否有目录因遍历预算耗尽被截断。
    pub truncated: bool,
    /// 本次快照是否来自缓存（未重新遍历磁盘）。
    pub cached: bool,
    /// 生成这份快照的耗时（毫秒）。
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

    /// 低 IO 快照：一次 `statvfs` 加一条聚合 SQL，不遍历目录树。
    ///
    /// 用于默认查询与前端轮询。目录明细里的 `bytes` 为 0、`scanned` 为 false，
    /// 但 `databaseBytes` 与文件系统容量都是真实值。
    pub async fn snapshot_fast(&self) -> Result<StorageUsageView, AppError> {
        self.collect(false).await
    }

    /// 深度扫描快照：递归遍历目录树，得到真实字节数、文件数与未登记差额。
    ///
    /// 目录遍历是阻塞 IO，统一放到 `spawn_blocking` 中执行；单个目录读取失败不会让
    /// 整体失败，只会体现在 `skipped_count` 上。
    pub async fn snapshot(&self) -> Result<StorageUsageView, AppError> {
        self.collect(true).await
    }

    async fn collect(&self, deep: bool) -> Result<StorageUsageView, AppError> {
        let started = Instant::now();
        let (database_bytes, totals) = directory_totals(&self.db).await?;
        let root = self.config.storage.root.clone();
        let inbox = self.config.local_scan.effective_import_inbox_root(&root);
        let logs = self.config.logging.directory.clone();
        let layout = tokio::task::spawn_blocking(move || inspect_layout(&root, &inbox, &logs))
            .await
            .map_err(join_error)?;

        let usages = if deep {
            let paths: Vec<PathBuf> = layout.dirs.iter().map(|dir| dir.path.clone()).collect();
            let limits = UsageLimits::default();
            Some(
                tokio::task::spawn_blocking(move || scan_paths(&paths, limits))
                    .await
                    .map_err(join_error)??,
            )
        } else {
            None
        };

        let mut entries: Vec<StorageUsageEntry> = layout
            .dirs
            .iter()
            .enumerate()
            .map(|(index, dir)| {
                let usage = usages.as_ref().map(|list| &list[index]);
                to_entry(dir, usage, totals.get(&dir.key).copied())
            })
            .collect();
        entries.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then(right.database_bytes.cmp(&left.database_bytes))
                .then(left.key.cmp(&right.key))
        });

        let total_bytes = sum_where(&entries, |entry| !entry.external && entry.scanned);
        let external_bytes = sum_where(&entries, |entry| entry.external && entry.scanned);
        let managed_bytes = sum_where(&entries, |entry| {
            entry.scanned && (entry.key == CARGO_DIRECTORY || entry.key == RUSTUP_DIRECTORY)
        });
        let unregistered_bytes = deep.then(|| {
            i64::try_from(managed_bytes)
                .unwrap_or(i64::MAX)
                .saturating_sub(database_bytes)
        });
        let truncated = entries.iter().any(|entry| entry.truncated);

        Ok(StorageUsageView {
            storage_root: display_path(&layout.root),
            mode: if deep { MODE_SCAN } else { MODE_FAST }.to_owned(),
            filesystem: StorageFilesystemView {
                total_bytes: layout.filesystem.total_bytes,
                used_bytes: layout.filesystem.used_bytes,
                available_bytes: layout.filesystem.available_bytes,
                usage_percent: layout.filesystem.usage_percent(),
            },
            entries,
            total_bytes,
            external_bytes,
            database_bytes,
            managed_bytes,
            unregistered_bytes,
            truncated,
            cached: false,
            duration_ms: elapsed_millis(started),
            scanned_at: Utc::now(),
        })
    }
}

/// 单条目 TTL 快照缓存。
///
/// 只保留最近一次写入的值，读取时按写入时刻判断是否过期；过期条目在读取时清除。
/// 消费方各自持有一个实例即可天然隔离口径，不需要额外的键。
/// `ttl` 为 0 表示不缓存：`get` 恒返回 `None`，`put` 不写入。
#[derive(Debug)]
pub struct SnapshotCache<T> {
    inner: Mutex<Option<CachedSnapshot<T>>>,
    ttl: Duration,
}

impl<T> SnapshotCache<T> {
    /// 按有效期构造缓存。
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

    /// 取未过期的快照；未命中或已过期返回 `None`，过期条目顺带清除。
    pub fn get(&self) -> Option<Arc<T>> {
        if !self.enabled() {
            return None;
        }
        let mut guard = self.lock();
        let cached = guard.as_ref()?;
        if cached.stored_at.elapsed() >= self.ttl {
            *guard = None;
            return None;
        }
        Some(Arc::clone(&cached.value))
    }

    /// 写入一次真实结果。
    pub fn put(&self, value: T) {
        if !self.enabled() {
            return;
        }
        *self.lock() = Some(CachedSnapshot {
            value: Arc::new(value),
            stored_at: Instant::now(),
        });
    }

    /// 丢弃缓存，下一次请求必然重新计算。
    pub fn invalidate(&self) {
        *self.lock() = None;
    }

    /// 中毒的互斥锁按数据可用处理，避免一次 panic 之后统计永久失败。
    fn lock(&self) -> MutexGuard<'_, Option<CachedSnapshot<T>>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 缓存条目：值与写入时刻。
#[derive(Debug)]
struct CachedSnapshot<T> {
    value: Arc<T>,
    stored_at: Instant,
}

/// 深度扫描结果缓存：让轮询与多标签页共用同一份快照。
///
/// 全量遍历 `data/` 在 rustup 镜像达到数十 GB 时需要数秒，因此深度扫描只在显式请求时
/// 执行，结果按 `[storage].usage_cache_ttl_ms` 缓存；默认的低 IO 路径不写这份缓存。
#[derive(Debug)]
pub struct StorageUsageCache {
    inner: SnapshotCache<StorageUsageView>,
}

impl StorageUsageCache {
    /// 按有效期构造缓存；`ttl` 为 0 表示不缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: SnapshotCache::new(ttl),
        }
    }

    /// 按毫秒构造缓存。
    pub fn with_ttl_millis(ttl_ms: u64) -> Self {
        Self::new(Duration::from_millis(ttl_ms))
    }

    /// 有效期。
    pub fn ttl(&self) -> Duration {
        self.inner.ttl()
    }

    /// 是否启用缓存。
    pub fn enabled(&self) -> bool {
        self.inner.enabled()
    }

    /// 取未过期的快照；未命中或已过期返回 `None`。
    pub fn get(&self) -> Option<Arc<StorageUsageView>> {
        self.inner.get()
    }

    /// 写入一次真实统计结果。
    pub fn put(&self, view: &StorageUsageView) {
        self.inner.put(view.clone());
    }

    /// 丢弃缓存，下一次请求必然重新扫描。
    pub fn invalidate(&self) {
        self.inner.invalidate();
    }
}

/// 一个待统计目录的静态信息，全部来自 `stat`，不读取目录内容。
struct LayoutDir {
    key: String,
    path: PathBuf,
    exists: bool,
    external: bool,
}

/// 存储根目录、文件系统容量与各候选目录的位置。
struct DirectoryLayout {
    root: PathBuf,
    filesystem: FilesystemSpace,
    dirs: Vec<LayoutDir>,
}

/// 规范化路径、探测目录是否存在并读取文件系统容量（每个目录一次 `stat`，开销可忽略）。
fn inspect_layout(root: &Path, inbox: &Path, logs: &Path) -> DirectoryLayout {
    let root = absolutize(root);
    let inbox = absolutize(inbox);
    let logs = absolutize(logs);
    let filesystem = if root.is_dir() {
        match filesystem_space(&root) {
            Ok(space) => space,
            Err(error) => {
                tracing::warn!(error = %error, "读取文件系统容量失败，按未知处理");
                zero_space()
            }
        }
    } else {
        zero_space()
    };

    let candidates: [(&str, PathBuf); 7] = [
        (CARGO_DIRECTORY, root.join(CARGO_DIRECTORY)),
        (RUSTUP_DIRECTORY, root.join(RUSTUP_DIRECTORY)),
        (EXPORT_DIRECTORY, root.join(EXPORT_DIRECTORY)),
        (IMPORT_DIRECTORY, root.join(IMPORT_DIRECTORY)),
        (INBOX_DIRECTORY, inbox.clone()),
        (TMP_DIRECTORY, root.join(TMP_DIRECTORY)),
        (LOGS_KEY, logs),
    ];
    let mut dirs = Vec::with_capacity(candidates.len());
    let mut seen: Vec<PathBuf> = Vec::with_capacity(candidates.len());
    for (key, path) in candidates {
        if seen.iter().any(|existing| existing == &path) {
            continue;
        }
        let external = !path.starts_with(&root);
        let exists = path.is_dir();
        seen.push(path.clone());
        dirs.push(LayoutDir {
            key: key.to_owned(),
            path,
            exists,
            external,
        });
    }

    DirectoryLayout {
        root,
        filesystem,
        dirs,
    }
}

/// 逐个目录递归统计；顺序与 `layout.dirs` 一致。
fn scan_paths(paths: &[PathBuf], limits: UsageLimits) -> Result<Vec<DirectoryUsage>, AppError> {
    let mut usages = Vec::with_capacity(paths.len());
    for path in paths {
        usages.push(scan_directory(path, limits).map_err(map_scan_error)?);
    }
    Ok(usages)
}

/// 把目录信息与扫描结果映射为响应条目。
fn to_entry(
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
fn sum_where<F: Fn(&StorageUsageEntry) -> bool>(entries: &[StorageUsageEntry], filter: F) -> u64 {
    entries
        .iter()
        .filter(|entry| filter(entry))
        .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes))
}

/// 零容量占位，平台不支持或目录不存在时使用。
fn zero_space() -> FilesystemSpace {
    FilesystemSpace {
        total_bytes: 0,
        available_bytes: 0,
        used_bytes: 0,
    }
}

/// 聚合 SQL 的一行。
#[derive(Debug, FromQueryResult)]
struct DirectoryTotal {
    directory_key: Option<String>,
    bytes: Option<i64>,
    files: Option<i64>,
}

/// 零磁盘 IO 地拿到「全部登记字节」与「各一级目录的登记字节 + 记录数」。
async fn directory_totals(
    db: &DatabaseConnection,
) -> Result<(i64, HashMap<String, (u64, u64)>), AppError> {
    let statement =
        Statement::from_string(db.get_database_backend(), DIRECTORY_STORAGE_SQL.to_owned());
    let rows = DirectoryTotal::find_by_statement(statement)
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut total = 0i64;
    let mut per_directory = HashMap::new();
    for row in rows {
        let bytes = row.bytes.unwrap_or(0).max(0);
        total = total.saturating_add(bytes);
        if let Some(key) = row.directory_key {
            let files = row.files.unwrap_or(0).max(0);
            per_directory.insert(
                key,
                (
                    u64::try_from(bytes).unwrap_or(0),
                    u64::try_from(files).unwrap_or(0),
                ),
            );
        }
    }
    Ok((total, per_directory))
}

/// 数据库查询失败统一转换为内部错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "存储占用登记字节查询失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 阻塞任务被取消或 panic 时转换为内部错误。
fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::with_source(
        AppError::new(ErrorCode::InternalError),
        std::io::Error::other(error.to_string()),
    )
}

/// 目录遍历失败统一转换为内部错误，附带路径便于排查。
fn map_scan_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "统计存储目录占用失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 路径转展示字符串，非 UTF-8 时退回 `display`。
///
/// 调用方保证传入的已经是绝对路径（`inspect_layout` 会先 `absolutize`），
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
    fn layout_reports_absolute_paths_and_external_dirs() {
        let root = temp_root("layout");
        let outside = temp_root("layout-outside");
        write_file(&root.join(CARGO_DIRECTORY).join("a.crate"), 16);
        fs::create_dir_all(outside.join("x")).expect("创建外部目录");

        let layout = inspect_layout(&root, &root.join(INBOX_DIRECTORY), &outside);

        assert!(layout.root.is_absolute(), "root 必须规范化");
        assert_eq!(layout.root, fs::canonicalize(&root).expect("规范化"));
        let cargo = layout
            .dirs
            .iter()
            .find(|dir| dir.key == CARGO_DIRECTORY)
            .expect("存在 cargo 条目");
        assert!(cargo.exists);
        assert!(!cargo.external);
        let logs = layout
            .dirs
            .iter()
            .find(|dir| dir.key == LOGS_KEY)
            .expect("存在 logs 条目");
        assert!(logs.external, "日志目录位于存储根目录之外");
        assert!(logs.path.is_absolute());
        fs::remove_dir_all(&root).ok();
        fs::remove_dir_all(&outside).ok();
    }

    #[test]
    fn fast_mode_entry_keeps_database_numbers_without_scanning() {
        let dir = LayoutDir {
            key: CARGO_DIRECTORY.to_owned(),
            path: PathBuf::from("/tmp/data/cargo"),
            exists: true,
            external: false,
        };
        let entry = to_entry(&dir, None, Some((1024, 7)));

        assert_eq!(entry.bytes, 0);
        assert_eq!(entry.database_bytes, 1024);
        assert_eq!(entry.file_count, 7, "低 IO 模式的文件数取登记记录数");
        assert!(!entry.scanned);
        assert_eq!(entry.directory_count, 0);
    }

    #[test]
    fn scan_mode_entry_overrides_database_numbers() {
        let dir = LayoutDir {
            key: CARGO_DIRECTORY.to_owned(),
            path: PathBuf::from("/tmp/data/cargo"),
            exists: true,
            external: false,
        };
        let usage = DirectoryUsage {
            path: dir.path.clone(),
            exists: true,
            bytes: 4096,
            file_count: 2,
            directory_count: 1,
            skipped_count: 0,
            truncated: false,
        };
        let entry = to_entry(&dir, Some(&usage), Some((1024, 7)));

        assert_eq!(entry.bytes, 4096);
        assert_eq!(entry.file_count, 2);
        assert!(entry.scanned);
        assert_eq!(entry.database_bytes, 1024, "登记值仍单独保留以便对照");
    }

    #[test]
    fn scan_paths_matches_layout_order() {
        let root = temp_root("paths");
        write_file(&root.join("cargo").join("a.crate"), 5);
        write_file(&root.join("exports").join("b.zip"), 7);
        let paths = vec![
            root.join("cargo"),
            root.join("exports"),
            root.join("missing"),
        ];

        let usages = scan_paths(&paths, UsageLimits::default()).expect("扫描成功");

        assert_eq!(usages.len(), 3);
        assert_eq!(usages[0].bytes, 5);
        assert_eq!(usages[1].bytes, 7);
        assert!(!usages[2].exists);
        fs::remove_dir_all(&root).ok();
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
    fn snapshot_cache_instances_keep_entries_apart() {
        let usage = SnapshotCache::new(Duration::from_secs(60));
        let dashboard = SnapshotCache::new(Duration::from_secs(60));

        usage.put(7_i64);
        dashboard.put(9_i64);

        assert_eq!(*usage.get().expect("命中本实例"), 7);
        assert_eq!(*dashboard.get().expect("命中另一实例"), 9);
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
            mode: MODE_SCAN.to_owned(),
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
            unregistered_bytes: Some(0),
            truncated: false,
            cached: false,
            duration_ms: 12,
            scanned_at: Utc::now(),
        }
    }
}
