//! 本地扫描的跨域委托协议。
//!
//! 收件箱遍历、静默期判断、归档与任务生命周期由 Cargo 扫描驱动统一负责；
//! rustup 域的导入、元数据重建与存储对账通过本模块的委托接口注入，
//! 从而保持 cratestack-cargo 与 cratestack-rustup 互不依赖。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use cratestack_common::AppError;

/// 扫描条目归属的文件类型，code 与 Cargo 扫描的 LocalScanFileType 对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RustupScanFileType {
    /// rustup 单文件，code=3。
    RustupFile,
    /// rustup 离线包，code=4。
    RustupRepositoryBundle,
    /// 元数据记录，code=5。
    MetadataRecord,
}

impl RustupScanFileType {
    /// 稳定协议值：rustup_file=3、rustup_bundle=4、metadata=5。
    pub const fn code(self) -> i32 {
        match self {
            Self::RustupFile => 3,
            Self::RustupRepositoryBundle => 4,
            Self::MetadataRecord => 5,
        }
    }
}

/// 扫描结果收集器。
///
/// 由 Cargo 扫描驱动实现，rustup 域步骤通过它写入条目与计数。
pub trait RustupScanSink: Send {
    /// 记录扫描到的对象。
    fn increment_scanned(&mut self);
    /// 记录导入成功。
    fn record_imported(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    );
    /// 记录跳过。
    fn record_skipped(
        &mut self,
        path: &str,
        file_type: RustupScanFileType,
        count: i64,
        message: &str,
    );
    /// 记录失败。
    fn record_failed(&mut self, path: &str, file_type: RustupScanFileType, message: &str);
    /// 记录删除。
    fn record_deleted(&mut self, path: &str, file_type: RustupScanFileType, message: &str);
}

/// 收件箱单文件导入结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupImportOutcome {
    /// 导入数量。
    pub imported: i64,
    /// 跳过数量。
    pub skipped: i64,
    /// 说明文案。
    pub message: String,
    /// 随本次导入一并消费的附加文件（多卷离线包的其余分卷）。
    ///
    /// 收件箱按单文件归档，多卷包由清单文件名触发整组导入，
    /// 其余分卷由本字段交回扫描器统一归档，避免遗留孤儿分卷。
    pub consumed: Vec<PathBuf>,
}

impl RustupImportOutcome {
    /// 构造导入成功结果。
    pub fn imported(imported: i64, message: impl Into<String>) -> Self {
        Self {
            imported,
            skipped: 0,
            message: message.into(),
            consumed: Vec::new(),
        }
    }

    /// 构造跳过结果。
    pub fn skipped(skipped: i64, message: impl Into<String>) -> Self {
        Self {
            imported: 0,
            skipped,
            message: message.into(),
            consumed: Vec::new(),
        }
    }
}

/// rustup 域扫描委托。
pub trait RustupScanDelegate: Send + Sync + std::fmt::Debug {
    /// 导入收件箱中的单个 rustup 文件或离线包。
    fn import_inbox_file<'a>(
        &'a self,
        file: &'a Path,
        file_type: RustupScanFileType,
    ) -> Pin<Box<dyn Future<Output = Result<RustupImportOutcome, AppError>> + Send + 'a>>;

    /// 元数据重建：包文件元数据、快照统计与滚动 channel 指针。
    fn rebuild_metadata<'a>(
        &'a self,
        storage_root: &'a Path,
        dry_run: bool,
        sink: &'a mut dyn RustupScanSink,
    ) -> Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>>;

    /// 正式存储对账：manifest 快照重建、包文件对齐、制品补登记与计数刷新。
    fn reconcile_storage<'a>(
        &'a self,
        storage_root: &'a Path,
        dry_run: bool,
        sink: &'a mut dyn RustupScanSink,
    ) -> Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>>;

    /// 统计 rustup 正式存储中的可索引文件数量。
    fn count_payload_files(&self, storage_root: &Path) -> i64;
}
