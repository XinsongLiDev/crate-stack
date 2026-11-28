//! 任务域：任务查询。

pub mod model;
pub mod service;

pub use model::{JobStatus, JobType, JobView};
pub use service::JobService;
