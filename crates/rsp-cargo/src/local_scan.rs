//! 本地扫描：导入目录扫描、元数据重建、存储对账与后台扫描任务。
//!
//! LocalScanTaskServiceImpl 与
//! LocalScanStorageIndexer。本模块负责收件箱遍历、静默期判断、归档与任务
//! 生命周期，Cargo 步骤在本地实现；rustup 步骤通过 RustupScanDelegate
//! 注入，从而保持 rsp-cargo 与 rsp-rustup 互不依赖。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::LocalStorage;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use rsp_infra::entity::local_scan_lease::{self, Column as LeaseColumn, Entity as LeaseEntity};
use rsp_platform::environment::EnvironmentService;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};
use rsp_platform::local_scan::{RustupScanDelegate, RustupScanFileType, RustupScanSink};
use rsp_platform::sha256_cache::Sha256MtimeCache;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::import::CargoRepositoryImportService;
use crate::index::CargoIndexPath;
use crate::manifest::{self, CrateMetadata};
use crate::rebuild::infer_registry_code;
use crate::version::uniqueness_key;

/// 导入收件箱下的 Cargo crate 目录名。
pub const CARGO_CRATES_DIR: &str = "cargo-crates";
/// 导入收件箱下的 Cargo 离线包目录名。
pub const CARGO_BUNDLES_DIR: &str = "cargo-bundles";
/// 导入收件箱下的 rustup 单文件目录名。
pub const RUSTUP_FILES_DIR: &str = "rustup-files";
/// 导入收件箱下的 rustup 离线包目录名。
pub const RUSTUP_SNAPSHOTS_DIR: &str = "rustup-snapshots";
/// 已处理文件归档目录名。
pub const PROCESSED_DIR: &str = "processed";
/// 失败文件归档目录名。
pub const FAILED_DIR: &str = "failed";
/// 单次响应最多携带的条目数。
pub const MAX_ITEMS: usize = 200;
/// 扫描租约的全局锁名称。
pub const LEASE_LOCK_NAME: &str = "global";
/// 默认 registry 编码。
pub const DEFAULT_REGISTRY: &str = "hosted";
/// artifact 类型：Cargo crate。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// 制品来源：代理缓存。
pub const ARTIFACT_SOURCE_PROXY_CACHE: i32 = 3;
/// 制品来源：本地扫描。
pub const ARTIFACT_SOURCE_LOCAL_SCAN: i32 = 6;
/// 制品来源：命令行上传。
pub const ARTIFACT_SOURCE_CLI_UPLOAD: i32 = 2;
/// 版本来源：命令行上传。
pub const CRATE_VERSION_SOURCE_CLI_UPLOAD: i32 = 3;
/// 版本来源：本地扫描（与 CrateVersionSource 稳定协议值一致，见 docs/protocols/enums.md）。
pub const CRATE_VERSION_SOURCE_LOCAL_SCAN: i32 = 6;
/// crate 文件内容类型。
pub const CRATE_CONTENT_TYPE: &str = "application/gzip";
/// 默认单次扫描文件数上限。
pub const DEFAULT_MAX_FILES_PER_RUN: i64 = 200;
/// 归档目标重试上限。
const ARCHIVE_TARGET_RETRY: usize = 1000;
/// 摘要计算缓冲区大小。
const DIGEST_BUFFER_SIZE: usize = 64 * 1024;
/// rustup 单文件后缀。
const RUSTUP_FILE_EXTENSIONS: &[&str] = &[
    ".tar.xz", ".tar.gz", ".tar.zst", ".tar", ".xz", ".gz", ".zst", ".zip", ".exe", ".msi", ".pkg",
    ".asc",
];

/// 本地扫描类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanType {
    /// 导入收件箱扫描。
    ImportInbox,
    /// 元数据重建。
    RebuildMetadata,
    /// 正式存储对账。
    StorageReconcile,
}

impl LocalScanType {
    /// 稳定协议值：import_inbox=1、rebuild_metadata=2、storage_reconcile=3。
    pub const fn code(self) -> i32 {
        match self {
            Self::ImportInbox => 1,
            Self::RebuildMetadata => 2,
            Self::StorageReconcile => 3,
        }
    }

    /// 解析协议值，未知值返回 LOCAL_SCAN_TYPE_INVALID。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::ImportInbox),
            2 => Ok(Self::RebuildMetadata),
            3 => Ok(Self::StorageReconcile),
            _ => Err(AppError::new(ErrorCode::LocalScanTypeInvalid)),
        }
    }

    /// 对应后台任务类型。
    pub const fn job_type(self) -> JobType {
        match self {
            Self::ImportInbox => JobType::LocalImportScan,
            Self::RebuildMetadata => JobType::MetadataRebuild,
            Self::StorageReconcile => JobType::StorageReconcile,
        }
    }

    /// 任务标题动作名。
    pub const fn action(self) -> &'static str {
        match self {
            Self::ImportInbox => "本地导入目录扫描",
            Self::RebuildMetadata => "本地元数据重建",
            Self::StorageReconcile => "手动对齐 Cargo/rustup 存储",
        }
    }
}

/// 扫描条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanItemStatus {
    /// 已导入。
    Imported,
    /// 已跳过。
    Skipped,
    /// 失败。
    Failed,
    /// 已移动。
    Moved,
    /// 已复制。
    Copied,
    /// 已删除。
    Deleted,
}

impl LocalScanItemStatus {
    /// 稳定协议值：imported=1、skipped=2、failed=3、moved=4、copied=5、deleted=6。
    pub const fn code(self) -> i32 {
        match self {
            Self::Imported => 1,
            Self::Skipped => 2,
            Self::Failed => 3,
            Self::Moved => 4,
            Self::Copied => 5,
            Self::Deleted => 6,
        }
    }
}

/// 扫描文件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalScanFileType {
    /// Cargo crate 文件。
    CargoCrate,
    /// Cargo v2 仓库离线包。
    CargoRepositoryBundle,
    /// rustup 单文件。
    RustupFile,
    /// rustup 离线包。
    RustupRepositoryBundle,
    /// 元数据记录。
    MetadataRecord,
}

impl LocalScanFileType {
    /// 稳定协议值：cargo_crate=1、cargo_bundle=2、rustup_file=3、rustup_bundle=4、metadata=5。
    pub const fn code(self) -> i32 {
        match self {
            Self::CargoCrate => 1,
            Self::CargoRepositoryBundle => 2,
            Self::RustupFile => 3,
            Self::RustupRepositoryBundle => 4,
            Self::MetadataRecord => 5,
        }
    }
}

/// 扫描请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalScanRequest {
    /// 可选根目录；正式存储扫描只允许使用配置目录。
    #[serde(default)]
    pub root_path: Option<String>,
    /// 是否预检，缺省为 true。
    #[serde(default)]
    pub dry_run: Option<bool>,
}

impl LocalScanRequest {
    /// 规整后的预检开关：缺省按 true 处理。
    pub fn dry_run(&self) -> bool {
        self.dry_run != Some(false)
    }
}

/// 创建本地扫描任务请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateLocalScanTaskRequest {
    /// 扫描类型 code。
    #[serde(default)]
    pub scan_type: Option<i32>,
    /// 可选根目录。
    #[serde(default)]
    pub root_path: Option<String>,
    /// 是否预检，缺省为 true。
    #[serde(default)]
    pub dry_run: Option<bool>,
}

impl CreateLocalScanTaskRequest {
    /// 规整后的预检开关：缺省按 true 处理。
    pub fn dry_run(&self) -> bool {
        self.dry_run != Some(false)
    }
}

/// 单条扫描结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanItemResponse {
    /// 文件路径或逻辑标识。
    pub path: String,
    /// 文件类型 code。
    pub file_type: i32,
    /// 状态 code。
    pub status: i32,
    /// 说明文案。
    pub message: String,
}

/// 扫描响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanResponse {
    /// 扫描类型 code。
    pub scan_type: i32,
    /// 扫描根目录。
    pub root_path: String,
    /// 是否预检。
    pub dry_run: bool,
    /// 扫描到的文件数。
    pub scanned_files: i64,
    /// 导入数量。
    pub imported: i64,
    /// 跳过数量。
    pub skipped: i64,
    /// 失败数量。
    pub failed: i64,
    /// 移动数量。
    pub moved: i64,
    /// 复制数量。
    pub copied: i64,
    /// 删除数量。
    pub deleted: i64,
    /// 耗时毫秒。
    pub duration_millis: i64,
    /// 明细条目，最多 MAX_ITEMS 条。
    pub items: Vec<LocalScanItemResponse>,
    /// 明细条目总数。
    pub total_items: i64,
    /// 明细是否被截断。
    pub items_truncated: bool,
}

/// 扫描配置响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalScanConfigResponse {
    /// 是否启用定时扫描。
    pub enabled: bool,
    /// 导入收件箱根目录。
    pub import_inbox_root: String,
    /// 正式存储根目录。
    pub storage_root: String,
    /// 存储根目录是否存在。
    pub storage_root_exists: bool,
    /// 存储根下是否存在 `cargo/` 子目录。
    pub has_cargo_dir: bool,
    /// 存储根下是否存在 `rustup/` 子目录。
    pub has_rustup_dir: bool,
    /// 调度间隔，ISO-8601 时长文本。
    pub fixed_delay: String,
    /// 文件稳定静默期毫秒。
    pub stable_quiet_period_millis: i64,
    /// 单次扫描最多处理文件数，-1 表示不限。
    pub max_files_per_run: i64,
}

/// 扫描累加器：统计计数并保留前 MAX_ITEMS 条明细。
#[derive(Debug)]
pub struct LocalScanAccumulator {
    scan_type: LocalScanType,
    root_path: String,
    dry_run: bool,
    started: std::time::Instant,
    scanned_files: i64,
    imported: i64,
    skipped: i64,
    failed: i64,
    moved: i64,
    copied: i64,
    deleted: i64,
    total_items: i64,
    items: Vec<LocalScanItemResponse>,
}

impl LocalScanAccumulator {
    /// 创建累加器。
    pub fn new(scan_type: LocalScanType, root_path: impl Into<String>, dry_run: bool) -> Self {
        Self {
            scan_type,
            root_path: root_path.into(),
            dry_run,
            started: std::time::Instant::now(),
            scanned_files: 0,
            imported: 0,
            skipped: 0,
            failed: 0,
            moved: 0,
            copied: 0,
            deleted: 0,
            total_items: 0,
            items: Vec::new(),
        }
    }

    /// 记录扫描到的文件。
    pub fn increment_scanned(&mut self) {
        self.scanned_files += 1;
    }

    /// 记录导入成功。
    pub fn record_imported(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        count: i64,
        message: impl Into<String>,
    ) {
        self.imported += count.max(0);
        self.push(path, file_type, LocalScanItemStatus::Imported, message);
    }

    /// 记录跳过。
    pub fn record_skipped(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        count: i64,
        message: impl Into<String>,
    ) {
        self.skipped += count.max(0);
        self.push(path, file_type, LocalScanItemStatus::Skipped, message);
    }

    /// 记录失败。
    pub fn record_failed(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        message: impl Into<String>,
    ) {
        self.failed += 1;
        self.push(path, file_type, LocalScanItemStatus::Failed, message);
    }

    /// 记录删除。
    pub fn record_deleted(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        message: impl Into<String>,
    ) {
        self.deleted += 1;
        self.push(path, file_type, LocalScanItemStatus::Deleted, message);
    }

    /// 记录归档移动。
    pub fn record_moved(&mut self, count: i64) {
        self.moved += count.max(0);
    }

    /// 记录归档复制。
    pub fn record_copied(&mut self, count: i64) {
        self.copied += count.max(0);
    }

    /// 是否存在失败条目。
    pub fn has_failures(&self) -> bool {
        self.failed > 0
    }

    /// 输出响应。
    pub fn finish(self) -> LocalScanResponse {
        let total_items = self.total_items;
        let items_len = self.items.len() as i64;
        LocalScanResponse {
            scan_type: self.scan_type.code(),
            root_path: self.root_path,
            dry_run: self.dry_run,
            scanned_files: self.scanned_files,
            imported: self.imported,
            skipped: self.skipped,
            failed: self.failed,
            moved: self.moved,
            copied: self.copied,
            deleted: self.deleted,
            duration_millis: self.started.elapsed().as_millis() as i64,
            items: self.items,
            total_items,
            items_truncated: total_items > items_len,
        }
    }

    fn push(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        status: LocalScanItemStatus,
        message: impl Into<String>,
    ) {
        self.total_items += 1;
        if self.items.len() >= MAX_ITEMS {
            return;
        }
        self.items.push(LocalScanItemResponse {
            path: path.into(),
            file_type: file_type.code(),
            status: status.code(),
            message: message.into(),
        });
    }
}

impl RustupScanSink for LocalScanAccumulator {
    fn increment_scanned(&mut self) {
        self.scanned_files += 1;
    }

    fn record_imported(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    ) {
        LocalScanAccumulator::record_imported(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            count,
            message.to_owned(),
        );
    }

    fn record_skipped(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    ) {
        LocalScanAccumulator::record_skipped(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            count,
            message.to_owned(),
        );
    }

    fn record_failed(&mut self, path: &str, file_type: RustupScanFileType, message: &str) {
        LocalScanAccumulator::record_failed(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            message.to_owned(),
        );
    }

    fn record_deleted(&mut self, path: &str, file_type: RustupScanFileType, message: &str) {
        LocalScanAccumulator::record_deleted(
            self,
            path.to_owned(),
            rustup_file_type(file_type),
            message.to_owned(),
        );
    }
}

/// 把 rustup 扫描文件类型映射为本地扫描文件类型。
fn rustup_file_type(file_type: RustupScanFileType) -> LocalScanFileType {
    match file_type {
        RustupScanFileType::RustupFile => LocalScanFileType::RustupFile,
        RustupScanFileType::RustupRepositoryBundle => LocalScanFileType::RustupRepositoryBundle,
        RustupScanFileType::MetadataRecord => LocalScanFileType::MetadataRecord,
    }
}

/// 本地扫描服务。
#[derive(Debug, Clone)]
pub struct LocalScanService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
    queue: Option<std::sync::Arc<JobQueue>>,
    rustup: Option<std::sync::Arc<dyn RustupScanDelegate>>,
    sha256: Sha256MtimeCache,
}

mod api;
mod rebuild;
mod runner;

impl LocalScanService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        let sha256 = Sha256MtimeCache::new(db.clone(), &config.local_scan);
        Self {
            db,
            storage,
            config,
            queue: None,
            rustup: None,
            sha256,
        }
    }

    /// SHA-256 计算与 mtime 缓存。
    pub fn sha256_cache(&self) -> &Sha256MtimeCache {
        &self.sha256
    }

    /// 注入 rustup 域扫描委托；未注入时 rustup 步骤以 skipped 条目说明。
    pub fn with_rustup(mut self, rustup: Option<std::sync::Arc<dyn RustupScanDelegate>>) -> Self {
        self.rustup = rustup;
        self
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }
}
struct ImportOutcome {
    imported: i64,
    skipped: i64,
    message: String,
    registry_code: Option<String>,
    /// 随本次导入一并消费的附加文件（多卷离线包的其余分卷）。
    consumed: Vec<PathBuf>,
}

impl ImportOutcome {
    /// 构造只有主文件被消费的导入结果。
    fn new(imported: i64, skipped: i64, message: String, registry_code: Option<String>) -> Self {
        Self {
            imported,
            skipped,
            message,
            registry_code,
            consumed: Vec::new(),
        }
    }
}

/// 归档结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveOutcome {
    /// 原子移动成功。
    Moved,
    /// 复制后删除原文件。
    Copied,
}

/// 存储根目录绝对路径。
fn storage_root_path(storage: &LocalStorage) -> Result<PathBuf, AppError> {
    std::path::absolute(storage.root()).map_err(io_error)
}

/// 解析扫描根目录。
fn resolve_scan_root(request: &LocalScanRequest, default_root: &Path) -> Result<PathBuf, AppError> {
    match request.root_path.as_deref() {
        Some(value) if !value.trim().is_empty() => {
            std::path::absolute(Path::new(value.trim())).map_err(io_error)
        }
        _ => std::path::absolute(default_root).map_err(io_error),
    }
}

/// 创建收件箱目录结构。
fn create_inbox_directories(root: &Path) -> Result<(), AppError> {
    for child in [
        CARGO_CRATES_DIR,
        CARGO_BUNDLES_DIR,
        RUSTUP_FILES_DIR,
        RUSTUP_SNAPSHOTS_DIR,
        PROCESSED_DIR,
        FAILED_DIR,
    ] {
        std::fs::create_dir_all(root.join(child)).map_err(io_error)?;
    }
    Ok(())
}

/// 递归收集普通文件。
fn collect_regular_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_regular_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// 统计目录下 .crate 文件数量。
fn count_crate_files(root: &Path) -> i64 {
    let mut files = Vec::new();
    collect_crate_files_recursive(root, &mut files);
    files.len() as i64
}

/// 递归收集 .crate 文件。
fn collect_crate_files_recursive(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_crate_files_recursive(&path, out);
        } else if path.is_file()
            && path.extension().and_then(|value| value.to_str()) == Some("crate")
        {
            out.push(path);
        }
    }
}

/// 校验路径位于根目录内。
fn ensure_under_root(root: &Path, path: &Path) -> Result<(), AppError> {
    let root = std::path::absolute(root).map_err(io_error)?;
    let target = std::path::absolute(path).map_err(io_error)?;
    if target.starts_with(&root) {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::LocalScanPathEscape))
    }
}

/// 生成相对根目录的文本路径。
fn relative_text(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(value) => to_slash_path(value),
        Err(_) => to_slash_path(path),
    }
}

/// 把路径转换为斜杠分隔文本。
fn to_slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 文件修改时间毫秒。
fn modified_millis(path: &Path) -> Option<i64> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(duration.as_millis() as i64)
}

/// 文件字节数。
fn file_size(path: &Path) -> i64 {
    std::fs::metadata(path)
        .map(|value| value.len() as i64)
        .unwrap_or(0)
}

/// 计算文件 SHA-256。
fn file_digest(path: &Path) -> Result<String, AppError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_BUFFER_SIZE];
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 多卷 rustup 离线包清单文件名后缀。
const MULTIVOLUME_MANIFEST_SUFFIX: &str = "-manifest.json";
/// 多卷 rustup 离线包分卷文件名中段标记。
const MULTIVOLUME_VOLUME_MARKER: &str = "-volume-";

/// 把收件箱文件按「扫描单元」分组。
///
/// 多卷 rustup 离线包的清单与分卷必须同批处理：分卷自身不是合法入口，
/// 只有清单能触发整组导入。单卷离线包与其他类型每个文件自成一组。
fn group_inbox_files(files: Vec<PathBuf>, file_type: LocalScanFileType) -> Vec<Vec<PathBuf>> {
    if !matches!(file_type, LocalScanFileType::RustupRepositoryBundle) {
        return files.into_iter().map(|file| vec![file]).collect();
    }
    let mut grouped: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
    let mut singles: Vec<Vec<PathBuf>> = Vec::new();
    for file in files {
        match multivolume_prefix(&file) {
            Some(key) => grouped.entry(key).or_default().push(file),
            None => singles.push(vec![file]),
        }
    }
    let mut units: Vec<Vec<PathBuf>> = Vec::new();
    for (_, mut group) in grouped {
        group.sort();
        units.push(group);
    }
    units.extend(singles);
    units.sort_by(|left, right| left.first().cmp(&right.first()));
    units
}

/// 识别多卷离线包的组键：同一目录下共享同一前缀的清单与分卷。
fn multivolume_prefix(file: &Path) -> Option<(PathBuf, String)> {
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)?;
    let directory = file.parent().map(Path::to_path_buf).unwrap_or_default();
    if let Some(prefix) = name.strip_suffix(MULTIVOLUME_MANIFEST_SUFFIX) {
        return Some((directory, prefix.to_owned()));
    }
    if !name.ends_with(".tar") {
        return None;
    }
    let index = name.find(MULTIVOLUME_VOLUME_MARKER)?;
    if index == 0 {
        return None;
    }
    Some((directory, name[..index].to_owned()))
}

/// 判断文件是否为多卷离线包的分卷。
fn is_multivolume_volume(file: &Path) -> bool {
    file.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            let name = name.to_ascii_lowercase();
            name.ends_with(".tar") && name.contains(MULTIVOLUME_VOLUME_MARKER)
        })
        .unwrap_or(false)
}

/// 判断扫描单元是否带有可作入口的多卷清单。
fn has_multivolume_manifest(unit: &[PathBuf]) -> bool {
    unit.iter().any(|file| {
        file.file_name()
            .and_then(|value| value.to_str())
            .map(|name| {
                name.to_ascii_lowercase()
                    .ends_with(MULTIVOLUME_MANIFEST_SUFFIX)
            })
            .unwrap_or(false)
    })
}

/// 计算本次扫描单元需要归档的文件。
///
/// 主文件总在其中；委派层额外消费的分卷（`consumed`）也一并归档，
/// 避免多卷包导入成功后留下孤儿分卷。两处都只按文件名出现一次去重。
fn unit_archive_targets(unit: &[PathBuf], consumed: &[PathBuf]) -> Vec<PathBuf> {
    let mut targets = Vec::new();
    for file in unit.iter().chain(consumed.iter()) {
        if !targets.contains(file) {
            targets.push(file.clone());
        }
    }
    targets
}

/// 判断文件是否为收件箱期望的类型。
fn is_expected_inbox_file(file_type: LocalScanFileType, file: &Path) -> bool {
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match file_type {
        LocalScanFileType::CargoCrate => name.ends_with(".crate"),
        LocalScanFileType::CargoRepositoryBundle => name.ends_with(".zip"),
        LocalScanFileType::RustupRepositoryBundle => {
            name.ends_with(".tar") || name.ends_with(MULTIVOLUME_MANIFEST_SUFFIX)
        }
        LocalScanFileType::RustupFile => RUSTUP_FILE_EXTENSIONS
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        LocalScanFileType::MetadataRecord => false,
    }
}

/// 归档收件箱文件。
fn archive_inbox_file(
    root: &Path,
    file: &Path,
    archive_dir: &str,
) -> Result<ArchiveOutcome, AppError> {
    let relative = relative_text(root, file);
    let day = Utc::now().format("%Y%m%d").to_string();
    let target = root.join(archive_dir).join(day).join(&relative);
    ensure_under_root(root, &target)?;
    let target = unique_archive_target(target)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    match std::fs::rename(file, &target) {
        Ok(()) => Ok(ArchiveOutcome::Moved),
        Err(_) => {
            std::fs::copy(file, &target).map_err(io_error)?;
            std::fs::remove_file(file).map_err(io_error)?;
            Ok(ArchiveOutcome::Copied)
        }
    }
}

/// 生成不冲突的归档目标路径。
fn unique_archive_target(target: PathBuf) -> Result<PathBuf, AppError> {
    if !target.exists() {
        return Ok(target);
    }
    let parent = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    let (stem, extension) = match name.rfind('.') {
        Some(index) if index > 0 => (name[..index].to_owned(), name[index..].to_owned()),
        _ => (name.clone(), String::new()),
    };
    for index in 1..=ARCHIVE_TARGET_RETRY {
        let candidate = parent.join(format!("{stem}-{index}{extension}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(AppError::new(ErrorCode::LocalScanArchiveTargetExhausted))
}

/// 规整单次扫描文件数上限。
fn normalize_max_files(value: i64) -> i64 {
    if value < 0 {
        -1
    } else if value == 0 {
        DEFAULT_MAX_FILES_PER_RUN
    } else {
        value
    }
}

/// 生成 ISO-8601 时长文本。
fn iso_duration(millis: u64) -> String {
    let seconds = millis / 1000;
    let remainder = millis % 1000;
    if remainder == 0 {
        format!("PT{seconds}S")
    } else {
        format!("PT{seconds}.{remainder:03}S")
    }
}

/// 规整任务请求。
fn normalize_task_request(
    request: Option<CreateLocalScanTaskRequest>,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let request = request.ok_or_else(|| {
        AppError::with_message(
            ErrorCode::LocalScanTaskRequestInvalid,
            "本地扫描任务请求不能为空",
        )
    })?;
    let root_path = request.root_path.as_deref().and_then(|value| {
        let trimmed = value.trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });
    Ok(CreateLocalScanTaskRequest {
        scan_type: request.scan_type,
        root_path,
        dry_run: Some(request.dry_run()),
    })
}

/// 构造任务标题。
fn build_task_title(scan_type: LocalScanType, dry_run: bool) -> String {
    if dry_run {
        format!("{}（预检）", scan_type.action())
    } else {
        scan_type.action().to_owned()
    }
}

/// 读取任务请求。
fn read_task_request(
    job: &rsp_infra::entity::job::Model,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))
}

/// 校验任务类型属于本地扫描。
fn require_local_scan_job(job: &rsp_infra::entity::job::Model) -> Result<(), AppError> {
    match JobType::from_code(job.job_type) {
        Ok(JobType::LocalImportScan | JobType::MetadataRebuild | JobType::StorageReconcile) => {
            Ok(())
        }
        _ => Err(AppError::new(ErrorCode::LocalScanTaskTypeInvalid)),
    }
}

/// 查询已存在的 crate 版本。
async fn find_crate_version(
    db: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    crate_version: &str,
) -> Result<Option<crate_version::Model>, AppError> {
    let exact = VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::CrateVersion.eq(crate_version))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if exact.is_some() {
        return Ok(exact);
    }
    let Ok(key) = uniqueness_key(crate_version) else {
        return Ok(None);
    };
    VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::SemverKey.eq(key))
        .one(db)
        .await
        .map_err(map_db_error)
}

/// 本地文件索引：按 SHA-256 与文件名建立倒排，避免逐条记录重复扫描全盘。
#[derive(Debug, Default)]
struct LocalFileIndex {
    by_sha256: HashMap<String, PathBuf>,
    by_file_name: HashMap<String, Vec<PathBuf>>,
}

impl LocalFileIndex {
    /// 由 `sha256 -> 路径` 映射反建文件名索引。
    fn from_digests(digests: HashMap<String, PathBuf>) -> Self {
        let mut by_file_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for file in digests.values() {
            if let Some(name) = file.file_name().and_then(|value| value.to_str()) {
                by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(file.clone());
            }
        }
        Self {
            by_sha256: digests,
            by_file_name,
        }
    }

    /// 按摘要查找文件。
    fn find_by_sha256(&self, sha256: &str) -> Option<&PathBuf> {
        let value = sha256.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        self.by_sha256.get(&value)
    }

    /// 按文件名查找候选文件。
    fn find_by_file_name(&self, file_name: &str) -> &[PathBuf] {
        self.by_file_name
            .get(file_name)
            .map(|value| value.as_slice())
            .unwrap_or(&[])
    }

    /// 仅在文件名唯一时返回该文件。
    fn find_unique_by_file_name(&self, file_name: &str, storage_root: &Path) -> Option<&PathBuf> {
        let mut candidates = self
            .find_by_file_name(file_name)
            .iter()
            .filter(|file| file.starts_with(storage_root));
        let first = candidates.next()?;
        if candidates.next().is_some() {
            None
        } else {
            Some(first)
        }
    }
}

/// 元数据条目展示路径。
fn metadata_record_path(artifact: &artifact::Model) -> String {
    format!("artifact/{}:{}", artifact.id, artifact.storage_path)
}

/// 是否参与本地文件索引：排除 rustup manifest 与 sha256 侧车文件。
fn is_indexable_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    !name.ends_with(".sha256") && !(name.starts_with("channel-rust-") && name.ends_with(".toml"))
}

/// 按 sha256 或文件名查找本地文件。
fn find_local_artifact_file(
    storage_root: &Path,
    artifact: &artifact::Model,
    index: Option<&LocalFileIndex>,
) -> Option<String> {
    if let Some(index) = index {
        if let Some(found) = index.find_by_sha256(&artifact.sha256) {
            return found
                .strip_prefix(storage_root)
                .ok()
                .map(|value| value.to_string_lossy().replace('\\', "/"));
        }
        return index
            .find_unique_by_file_name(&artifact.file_name, storage_root)
            .and_then(|found| found.strip_prefix(storage_root).ok())
            .map(|value| value.to_string_lossy().replace('\\', "/"));
    }
    let mut files = Vec::new();
    collect_regular_files(storage_root, &mut files);
    let mut name_match: Option<String> = None;
    let mut name_matches = 0_usize;
    for file in files {
        let Ok(relative) = file.strip_prefix(storage_root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if file_digest(&file)
            .map(|digest| digest.eq_ignore_ascii_case(&artifact.sha256))
            .unwrap_or(false)
        {
            return Some(relative);
        }
        if file
            .file_name()
            .and_then(|value| value.to_str())
            .map(|value| value == artifact.file_name)
            .unwrap_or(false)
        {
            name_matches += 1;
            name_match = Some(relative);
        }
    }
    if name_matches == 1 { name_match } else { None }
}
/// 构造版本 ActiveModel。
fn version_active_model(
    registry: &str,
    crate_name: &str,
    metadata: &CrateMetadata,
    artifact: &artifact::Model,
    sha256: &str,
    source: i32,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<crate_version::ActiveModel, AppError> {
    let display_name = CargoIndexPath::normalize_crate_display_name(&metadata.name)?;
    let semver_key = uniqueness_key(&metadata.version)?;
    Ok(crate_version::ActiveModel {
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(display_name)),
        crate_version: Set(metadata.version.clone()),
        semver_key: Set(Some(semver_key)),
        dependencies_json: Set(default_text(&metadata.dependencies_json, "[]")),
        features_json: Set(default_text(&metadata.features_json, "{}")),
        features2_json: Set(metadata.features2_json.clone()),
        links: Set(metadata.links.clone()),
        rust_version: Set(metadata.rust_version.clone()),
        description: Set(normalize_optional(metadata.description.as_deref())),
        license: Set(normalize_optional(metadata.license.as_deref())),
        license_file: Set(normalize_optional(metadata.license_file.as_deref())),
        readme: Set(normalize_optional(metadata.readme.as_deref())),
        documentation: Set(normalize_optional(metadata.documentation.as_deref())),
        homepage: Set(normalize_optional(metadata.homepage.as_deref())),
        repository: Set(normalize_optional(metadata.repository.as_deref())),
        keywords_json: Set(metadata.keywords_json.clone()),
        categories_json: Set(metadata.categories_json.clone()),
        publisher: Set(None),
        downloads: Set(0),
        last_downloaded_at: Set(None),
        yanked: Set(false),
        size_bytes: Set(artifact.size_bytes),
        sha256: Set(sha256.to_owned()),
        file_name: Set(artifact.file_name.clone()),
        storage_path: Set(artifact.storage_path.clone()),
        source: Set(source),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
}

/// 空文本回退默认值。
fn default_text(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

/// 空白可选文本转 None。
fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 安全错误文案。
fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        "本地扫描失败".to_owned()
    } else {
        message.to_owned()
    }
}

/// JSON 序列化错误。
fn json_error(error: serde_json::Error) -> AppError {
    AppError::new(ErrorCode::LocalScanJobJsonInvalid).with_source(error)
}

/// IO 错误。
fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "本地扫描文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 阻塞任务错误。
fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 数据库错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 事务错误。
fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_type_codes_are_stable() {
        assert_eq!(LocalScanType::ImportInbox.code(), 1);
        assert_eq!(LocalScanType::RebuildMetadata.code(), 2);
        assert_eq!(LocalScanType::StorageReconcile.code(), 3);
    }

    #[test]
    fn local_scan_version_source_matches_protocol_value() {
        // CrateVersionSource.LOCAL_SCAN 的稳定协议值为 6；写成 7 会让前端枚举表渲染成裸数字。
        assert_eq!(CRATE_VERSION_SOURCE_LOCAL_SCAN, 6);
        assert_eq!(
            crate::rebuild::to_crate_version_source(ARTIFACT_SOURCE_LOCAL_SCAN),
            CRATE_VERSION_SOURCE_LOCAL_SCAN
        );
    }

    #[test]
    fn item_and_file_type_codes_are_stable() {
        assert_eq!(LocalScanItemStatus::Imported.code(), 1);
        assert_eq!(LocalScanItemStatus::Deleted.code(), 6);
        assert_eq!(LocalScanFileType::CargoCrate.code(), 1);
        assert_eq!(LocalScanFileType::MetadataRecord.code(), 5);
    }

    #[test]
    fn max_files_per_run_normalizes_zero_and_negative() {
        assert_eq!(normalize_max_files(-1), -1);
        assert_eq!(normalize_max_files(0), DEFAULT_MAX_FILES_PER_RUN);
        assert_eq!(normalize_max_files(10), 10);
    }

    #[test]
    fn iso_duration_renders_seconds() {
        assert_eq!(iso_duration(3_600_000), "PT3600S");
        assert_eq!(iso_duration(1_500), "PT1.500S");
    }

    #[test]
    fn inbox_file_suffix_matching() {
        assert!(is_expected_inbox_file(
            LocalScanFileType::CargoCrate,
            Path::new("a.crate")
        ));
        assert!(!is_expected_inbox_file(
            LocalScanFileType::CargoCrate,
            Path::new("a.zip")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::CargoRepositoryBundle,
            Path::new("a.zip")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::RustupFile,
            Path::new("rust-1.80.tar.xz")
        ));
        assert!(!is_expected_inbox_file(
            LocalScanFileType::MetadataRecord,
            Path::new("a.crate")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::RustupRepositoryBundle,
            Path::new("pkg-volume-0.tar")
        ));
        assert!(is_expected_inbox_file(
            LocalScanFileType::RustupRepositoryBundle,
            Path::new("pkg-manifest.json")
        ));
        assert!(!is_expected_inbox_file(
            LocalScanFileType::RustupRepositoryBundle,
            Path::new("pkg-manifest.zip")
        ));
    }

    #[test]
    fn inbox_groups_multivolume_bundle_with_manifest() {
        let files = vec![
            PathBuf::from("/inbox/rustup-snapshots/a-volume-1.tar"),
            PathBuf::from("/inbox/rustup-snapshots/b.tar"),
            PathBuf::from("/inbox/rustup-snapshots/a-volume-0.tar"),
            PathBuf::from("/inbox/rustup-snapshots/a-manifest.json"),
        ];
        let units = group_inbox_files(files, LocalScanFileType::RustupRepositoryBundle);
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].len(), 3);
        assert!(units[0][0].ends_with("a-manifest.json"));
        assert_eq!(units[1].len(), 1);
    }

    #[test]
    fn inbox_detects_orphan_volume_without_manifest() {
        let volume = PathBuf::from("/inbox/rustup-snapshots/a-volume-0.tar");
        let manifest = PathBuf::from("/inbox/rustup-snapshots/a-manifest.json");
        let single = PathBuf::from("/inbox/rustup-snapshots/b.tar");
        assert!(is_multivolume_volume(&volume));
        assert!(!is_multivolume_volume(&manifest));
        assert!(!is_multivolume_volume(&single));
        assert!(has_multivolume_manifest(&[
            volume.clone(),
            manifest.clone()
        ]));
        assert!(!has_multivolume_manifest(&[volume]));
        assert!(!has_multivolume_manifest(&[single]));
    }

    #[test]
    fn inbox_groups_single_file_types_unchanged() {
        let files = vec![
            PathBuf::from("/inbox/a.crate"),
            PathBuf::from("/inbox/b.crate"),
        ];
        let units = group_inbox_files(files, LocalScanFileType::CargoCrate);
        assert_eq!(units.len(), 2);
        assert!(units.iter().all(|unit| unit.len() == 1));
    }

    #[test]
    fn dry_run_defaults_to_true() {
        let request = LocalScanRequest {
            root_path: None,
            dry_run: None,
        };
        assert!(request.dry_run());
        let request = LocalScanRequest {
            root_path: None,
            dry_run: Some(false),
        };
        assert!(!request.dry_run());
    }

    #[test]
    fn task_title_marks_dry_run() {
        assert_eq!(
            build_task_title(LocalScanType::ImportInbox, true),
            "本地导入目录扫描（预检）"
        );
        assert_eq!(
            build_task_title(LocalScanType::StorageReconcile, false),
            "手动对齐 Cargo/rustup 存储"
        );
    }

    #[test]
    fn accumulator_keeps_first_items_and_counts_total() {
        let mut accumulator = LocalScanAccumulator::new(LocalScanType::ImportInbox, "/tmp", false);
        for index in 0..(MAX_ITEMS + 5) {
            accumulator.record_skipped(
                format!("file-{index}"),
                LocalScanFileType::CargoCrate,
                1,
                "skipped",
            );
        }
        let response = accumulator.finish();
        assert_eq!(response.items.len(), MAX_ITEMS);
        assert_eq!(response.total_items, (MAX_ITEMS + 5) as i64);
        assert!(response.items_truncated);
        assert_eq!(response.skipped, (MAX_ITEMS + 5) as i64);
    }

    #[test]
    fn unique_archive_target_appends_index() {
        let dir = std::env::temp_dir().join(format!("rsp-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let target = dir.join("a.crate");
        std::fs::write(&target, b"x").expect("write");
        let next = unique_archive_target(target.clone()).expect("next");
        assert_eq!(next, dir.join("a-1.crate"));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn ensure_under_root_rejects_escape() {
        let dir = std::env::temp_dir();
        assert!(ensure_under_root(&dir, &dir.join("child")).is_ok());
        assert!(ensure_under_root(&dir, Path::new("/")).is_err());
    }
}
