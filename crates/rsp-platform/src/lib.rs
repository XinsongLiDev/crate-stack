//! 平台域：仓库、代理源、绑定、任务与仪表盘。

pub mod dashboard;
pub mod environment;
pub mod error;
pub mod proxy;
pub mod repository;

pub use dashboard::{DashboardService, DashboardView};
pub use environment::{EnvironmentService, NetworkEnvironment, NetworkEnvironmentView};
pub use error::PlatformError;
pub use proxy::ProxyService;
pub use repository::RepositoryService;
