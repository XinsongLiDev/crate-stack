//! 本地扫描：导入目录扫描、元数据重建、存储对账与后台扫描任务。
//!
//! LocalScanTaskServiceImpl 与
//! LocalScanStorageIndexer。本模块负责收件箱遍历、静默期判断、归档与任务
//! 生命周期，Cargo 步骤在本地实现；rustup 步骤通过 RustupScanDelegate
//! 注入，从而保持 cratestack-cargo 与 cratestack-rustup 互不依赖。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cratestack_common::path::{normalize_relative_slash_path, sanitize_file_name};
use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use cratestack_infra::collect_files;
use cratestack_infra::entity::artifact::{
    self, Column as ArtifactColumn, Entity as ArtifactEntity,
};
use cratestack_infra::entity::crate_version::{
    self, Column as VersionColumn, Entity as VersionEntity,
};
use cratestack_infra::entity::local_scan_lease::{
    self, Column as LeaseColumn, Entity as LeaseEntity,
};
use cratestack_infra::{LocalStorage, paths_equal, storage_relative_slash_path, transaction_write};
use cratestack_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};
use cratestack_platform::local_scan::{RustupScanDelegate, RustupScanFileType, RustupScanSink};
use cratestack_platform::sha256_cache::{IndexedFileDigest, Sha256MtimeCache};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Set,
};
use serde::{Deserialize, Serialize};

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
            _ => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    /// 跳过数量（不含内容冲突）。
    pub skipped: i64,
    /// 同版本不同内容的冲突数量（保留本地版本，不覆盖）。
    pub conflicts: i64,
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    conflicts: i64,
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
            conflicts: 0,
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

    /// 记录同版本不同内容的冲突（保留本地版本，计入 conflicts 而不计入 skipped）。
    pub fn record_conflicts(
        &mut self,
        path: impl Into<String>,
        file_type: LocalScanFileType,
        count: i64,
        message: impl Into<String>,
    ) {
        self.conflicts += count.max(0);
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
        let items_len = i64::try_from(self.items.len()).unwrap_or(i64::MAX);
        LocalScanResponse {
            scan_type: self.scan_type.code(),
            root_path: self.root_path,
            dry_run: self.dry_run,
            scanned_files: self.scanned_files,
            imported: self.imported,
            skipped: self.skipped,
            conflicts: self.conflicts,
            failed: self.failed,
            moved: self.moved,
            copied: self.copied,
            deleted: self.deleted,
            duration_millis: i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX),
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

/// 释放指定数据库连接上的本地扫描租约。
pub(super) async fn release_lease_for(db: &DatabaseConnection, token: &str, clock: &Clock) {
    let result = LeaseEntity::update_many()
        .col_expr(LeaseColumn::OwnerToken, Expr::value(Some(String::new())))
        .col_expr(LeaseColumn::ExpiresAt, Expr::value(0_i64))
        .col_expr(
            LeaseColumn::UpdatedAt,
            Expr::value(clock.now().fixed_offset()),
        )
        .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
        .filter(LeaseColumn::OwnerToken.eq(token))
        .exec(db)
        .await;
    if let Err(error) = result {
        tracing::warn!(error = %error, "释放本地扫描租约失败");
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
    clock: Clock,
}

mod api;
mod inbox;
mod rebuild;
mod runner;

use inbox::{
    archive_inbox_file, group_inbox_files, has_multivolume_manifest, is_expected_inbox_file,
    is_multivolume_volume, unit_archive_targets,
};

impl LocalScanService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        let sha256 =
            Sha256MtimeCache::new(db.clone(), &config.local_scan).with_storage_root(storage.root());
        Self {
            db,
            storage,
            config,
            queue: None,
            rustup: None,
            sha256,
            clock: Clock::system(),
        }
    }

    /// SHA-256 计算与 mtime 缓存。
    pub fn sha256_cache(&self) -> &Sha256MtimeCache {
        &self.sha256
    }

    /// 注入共享的 SHA-256 内存副本，使清理任务能失效本地扫描持有的缓存。
    #[must_use]
    pub fn with_sha256_memory(
        mut self,
        memory: cratestack_platform::sha256_cache::Sha256MemoryCache,
    ) -> Self {
        self.sha256 = self.sha256.with_memory_cache(memory);
        self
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

    /// 注入时间源；未注入时使用系统时钟。
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
}
struct ImportOutcome {
    imported: i64,
    skipped: i64,
    conflicts: i64,
    message: String,
    conflict_message: String,
    registry_code: Option<String>,
    /// 随本次导入一并消费的附加文件（多卷离线包的其余分卷）。
    consumed: Vec<PathBuf>,
}

impl ImportOutcome {
    /// 构造只有主文件被消费的导入结果。
    fn new(
        imported: i64,
        skipped: i64,
        conflicts: i64,
        message: String,
        registry_code: Option<String>,
    ) -> Self {
        Self {
            imported,
            skipped,
            conflicts,
            message,
            conflict_message: "存在同版本不同内容的冲突条目，已保留本地版本".to_owned(),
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
mod helpers;

use helpers::*;

#[cfg(test)]
mod tests {
    use super::inbox::unique_archive_target;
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

    #[tokio::test(flavor = "current_thread")]
    async fn unique_archive_target_appends_index() {
        let dir = std::env::temp_dir().join(format!("cratestack-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let target = dir.join("a.crate");
        std::fs::write(&target, b"x").expect("write");
        let next = unique_archive_target(target.clone()).await.expect("next");
        assert_eq!(next, dir.join("a-1.crate"));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn ensure_under_root_rejects_escape() {
        let dir = std::env::temp_dir();
        assert!(ensure_under_root(&dir, &dir.join("child")).is_ok());
        assert!(ensure_under_root(&dir, Path::new("/")).is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn crate_metadata_reading_does_not_block_runtime() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let path = std::env::temp_dir().join(format!(
            "cratestack-crate-metadata-{}.crate",
            uuid::Uuid::new_v4()
        ));
        let manifest = b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(manifest.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "demo-0.1.0/Cargo.toml", &manifest[..])
            .expect("append manifest");
        let compressed = builder
            .into_inner()
            .expect("finish tar")
            .finish()
            .expect("finish gzip");
        std::fs::write(&path, compressed).expect("write crate");

        let flag = Arc::new(AtomicBool::new(false));
        let flag_for_task = Arc::clone(&flag);
        tokio::spawn(async move {
            flag_for_task.store(true, Ordering::SeqCst);
        });
        let metadata = LocalScanService::read_crate_metadata(&path)
            .await
            .expect("read metadata");
        assert_eq!(metadata.name, "demo");
        assert_eq!(metadata.version, "0.1.0");
        assert!(
            flag.load(Ordering::SeqCst),
            "读取 crate 元数据应通过 spawn_blocking 让出异步运行时线程"
        );
        std::fs::remove_file(&path).expect("cleanup");
    }

    async fn test_database() -> Option<DatabaseConnection> {
        match cratestack_infra::testing::connect_test_database("cargo_local_scan", 1, 4).await {
            Ok(database) => Some(database),
            Err(error) => cratestack_infra::testing::skip(format!(
                "跳过本地扫描租约测试：数据库准备失败（{error}）"
            )),
        }
    }

    #[tokio::test]
    async fn lease_expiration_uses_injected_clock() {
        use std::sync::Arc;

        let Some(database) = test_database().await else {
            return;
        };
        let base = chrono::DateTime::from_timestamp_millis(1_700_000_000_000)
            .expect("固定时间戳必须可转换");
        let now = Arc::new(std::sync::Mutex::new(base));
        let clock = Clock::new({
            let now = Arc::clone(&now);
            move || *now.lock().expect("测试时钟锁不可用")
        });
        let mut config = Config::default();
        config.local_scan.lease_ttl_ms = 1_000;
        let service = LocalScanService::new(
            database.clone(),
            LocalStorage::new(std::env::temp_dir(), false),
            config,
        )
        .with_clock(clock.clone());

        let first = service.acquire_lease().await.expect("首次获取租约应成功");
        let blocked = service.acquire_lease().await;
        assert!(blocked.is_err(), "租约有效期内应拒绝重复获取");

        *now.lock().expect("测试时钟锁不可用") += chrono::Duration::milliseconds(1_000);
        let second = service.acquire_lease().await.expect("租约到期后应可获取");
        assert_ne!(first, second);
        let row = LeaseEntity::find()
            .one(&database)
            .await
            .expect("查询租约失败")
            .expect("租约记录应存在");
        assert_eq!(row.owner_token.as_deref(), Some(second.as_str()));
        assert_eq!(row.expires_at, base.timestamp_millis() + 2_000);

        release_lease_for(&database, &second, &clock).await;
        let released = LeaseEntity::find()
            .one(&database)
            .await
            .expect("查询租约失败")
            .expect("租约记录应存在");
        assert_eq!(released.owner_token.as_deref(), Some(""));
        assert_eq!(released.expires_at, 0);
        assert_eq!(
            released.updated_at.timestamp_millis(),
            base.timestamp_millis() + 1_000
        );
    }
}
