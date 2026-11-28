//! 代理域：代理仓库、上游发现、绑定与连通性测试。
//!
//! 目录结构：
//! - model：枚举、请求与响应 DTO
//! - support：默认值、URL 校验、端点映射
//! - preset：内置上游预设
//! - discovery：上游地址归一化与端点推断
//! - probe：上游连通性探测
//! - service：领域服务

pub mod discovery;
pub mod model;
pub mod preset;
pub mod probe;
pub mod service;
pub mod support;

pub use crate::repository::model::{ProxyBindingView, ProxyRepositoryView};
pub use model::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyDiscoveryConfidence, ProxyDiscoverySource, ProxyEndpointKind, ProxyEndpointTestView,
    ProxyProtocolType, ProxyRepositoryPageView, ProxyTestView, ProxyUpstreamDiscoveryView,
    ProxyUpstreamEndpointView, ProxyUpstreamPresetView, UpdateBindingRequest,
    UpdateProxyRepositoryRequest,
};
pub use service::{DEFAULT_CARGO_PROXY_CODE, DEFAULT_RUSTUP_PROXY_CODE, ProxyService};
