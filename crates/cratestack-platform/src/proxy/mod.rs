//! 代理域：代理仓库、上游发现、绑定与连通性测试。
//!
//! 目录结构：
//! - model：枚举、请求与响应 DTO
//! - support：默认值、URL 校验、端点映射
//! - preset：内置上游预设
//! - discovery：上游地址归一化与端点推断
//! - probe：上游连通性探测
//! - endpoint：生效端点、缓存命名空间与缓存策略
//! - runtime：进程级共享状态（限流器、活跃路径、重新验证队列、上游预设）
//! - service：领域服务

pub mod cache;
pub mod cleanup;
pub mod concurrency;
pub mod discovery;
pub mod endpoint;
pub mod endpoint_plan;
pub mod fetch;
pub mod health;
pub mod http_client;
pub mod model;
pub mod preset;
pub mod probe;
pub mod registrations;
pub mod revalidation;
pub mod runtime;
pub mod service;
pub mod support;
pub mod throughput;

pub use crate::repository::model::{ProxyBindingView, ProxyRepositoryView};
pub use cache::{ProxyCacheMetadataService, UpstreamMetadata, normalize_path_key, storage_path_of};
pub use cleanup::{
    CARGO_PROXY_CACHE_ROOT, CLIENT_MANIFEST_DIRECTORY, ProxyCacheCleanupReport,
    ProxyCacheCleanupService, RUSTUP_DIST_CACHE_ROOT, RUSTUP_UPDATE_BOOTSTRAP_ROOT,
    RUSTUP_UPDATE_CACHE_ROOT, TMP_ROOT, is_derived_client_manifest, is_rustup_bootstrap_file,
};
pub use concurrency::{
    ActiveCachePathGuard, ActiveCachePaths, DEFAULT_MAX_CONCURRENT_DOWNLOADS,
    ProxyDownloadConcurrencyLimiter, ProxyDownloadPermit, endpoint_key, health_key, limiter_key,
};
pub use discovery::UpstreamDiscovery;
pub use endpoint::{
    EffectiveProxyEndpoint, ProxyCacheEntryState, ProxyCacheNamespace, ProxyCachePolicy,
    ProxyCacheRequest, endpoint_of, normalize_repository_code, positive, source_fingerprint,
    to_slash, usable_endpoints,
};
pub use endpoint_plan::EndpointPlanCache;
pub use fetch::{ProxyFetchResult, ProxyFetcher};
pub use health::{CircuitState, EndpointHealthView, ProxyHealthRegistry};
pub use http_client::{HttpClientIdentity, HttpClientPool};
pub use model::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyDiscoveryConfidence, ProxyDiscoverySource, ProxyEndpointKind, ProxyEndpointTestView,
    ProxyProtocolSet, ProxyProtocolType, ProxyTestView, ProxyUpstreamDiscoveryView,
    ProxyUpstreamEndpointView, ProxyUpstreamPresetView, UpdateBindingRequest,
    UpdateProxyRepositoryRequest,
};
pub use preset::{PRESETS, ProxyPresetRegistry, ProxyPresetSource};
pub use registrations::{PendingRegistrationGuard, PendingRegistrations};
pub use revalidation::{ProxyRevalidationQueue, RevalidationAdmission};
pub use runtime::ProxyRuntime;
pub use service::{DEFAULT_CARGO_PROXY_CODE, DEFAULT_RUSTUP_PROXY_CODE, ProxyService};
pub use throughput::{
    SLOW_SOURCE_MESSAGE_PREFIX, SlowSourcePolicy, ThroughputGuard, is_slow_source_error,
};
