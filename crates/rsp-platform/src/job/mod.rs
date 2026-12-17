//! 任务域：任务查询与生命周期状态迁移。

pub mod lifecycle;
pub mod model;
pub mod runner;
pub mod service;
pub mod task;

pub use lifecycle::{JobLifecycle, current_lease_owner};
pub use model::{JobStatus, JobType, JobView};
pub use runner::{
    JobHandler, JobInterruptAction, JobInterruptHook, JobQueue, JobQueueStats, JobTask,
};
pub use service::JobService;
pub use task::JobTaskHandler;
