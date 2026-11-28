//! 仓库域：本地仓库与代理聚合成员。

pub mod model;
pub mod service;

pub use model::{
    CreateRepositoryRequest, DEFAULT_CARGO_REPOSITORY_CODE, DEFAULT_FAILOVER_POLICY,
    DEFAULT_RUSTUP_REPOSITORY_CODE, ProxyBindingView, ProxyMemberRequest, ProxyRepositoryView,
    RepositoryConfigRequest, RepositoryConfigView, RepositoryKind, RepositoryView, normalize_code,
    normalize_failover_policy,
};
pub use service::RepositoryService;
