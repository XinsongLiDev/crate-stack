//! 平台域：仓库、代理源、绑定、任务与仪表盘。

pub mod error;
pub mod repository;

pub use error::PlatformError;
pub use repository::RepositoryService;
