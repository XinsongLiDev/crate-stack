//! 基础设施层：数据库连接、存储、HTTP 客户端与缓存。
//!
//! 本层不感知具体业务域，只暴露可复用的技术能力。

pub mod db;
pub mod entity;
pub mod error;
pub mod logging;
pub mod memory;
pub mod metrics;
pub mod storage;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use db::{connect, run_migrations, transaction_write};
pub use error::InfraError;
pub use logging::{LogFileEntry, list_log_files, read_log_tail};
pub use memory::{MemorySnapshot, snapshot as memory_snapshot};
pub use metrics::{
    CpuMetrics, DiskMetrics, HostInfo, HostMemoryMetrics, HostMetrics, HostSampler, LoadMetrics,
    PLATFORM as METRICS_PLATFORM,
};
pub use storage::{
    DirectoryUsage, ExportCapacityGuard, ExportCapacityLease, FilesystemSpace, LocalStorage,
    StoredObject, UsageLimits, cleanup_expired_exports, cleanup_import_staging, collect_files,
    collect_files_with_depth, ensure_import_capacity, filesystem_space, path_is_within,
    paths_equal, scan_directory, simplify_platform_path, storage_relative_slash_path,
};
#[cfg(any(test, feature = "testing"))]
pub use testing::{create_schema, drop_schema};
