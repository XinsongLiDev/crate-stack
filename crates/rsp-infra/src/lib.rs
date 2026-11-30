//! 基础设施层：数据库连接、存储、HTTP 客户端与缓存。
//!
//! 本层不感知具体业务域，只暴露可复用的技术能力。

pub mod db;
pub mod entity;
pub mod error;
pub mod logging;
pub mod storage;
pub mod testing;

pub use db::{connect, run_migrations};
pub use error::InfraError;
pub use storage::{
    ExportCapacityGuard, ExportCapacityLease, LocalStorage, StoredObject, cleanup_expired_exports,
    cleanup_import_staging,
};
