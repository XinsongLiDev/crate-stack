//! 任务域：任务查询与生命周期状态迁移。

pub mod lifecycle;
pub mod model;
pub mod service;

pub use lifecycle::JobLifecycle;
pub use model::{JobStatus, JobType, JobView};
pub use service::JobService;
