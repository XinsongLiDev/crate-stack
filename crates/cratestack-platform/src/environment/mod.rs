//! 网络环境与部署能力判定。
//!
//! 该模块是内网安全边界的统一入口：自动探测只用于判断和展示，所有高风险能力仍必须
//! 由配置显式打开，离线锁定优先级最高。语义。

pub mod cache;
pub mod service;

pub use cache::ProbeCache;
pub use service::{EnvironmentService, NetworkEnvironment, NetworkEnvironmentView};
