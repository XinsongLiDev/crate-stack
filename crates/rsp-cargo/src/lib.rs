//! Cargo 域：私有 registry、sparse index、发布下载与代理缓存。

pub mod download;
pub mod http_cache;
pub mod index;
pub mod line;
pub mod manifest;
pub mod model;
pub mod owner;
pub mod proxy;
pub mod publish;
pub mod rebuild;
pub mod registry;
pub mod search;
pub mod service;
pub mod user;
pub mod version;

pub use download::{CargoRegistryService, CrateFile, SOURCE_PROXY_CACHE};
pub use http_cache::{
    CARGO_INDEX_MEDIA_TYPE, CargoIndexSnapshot, build_etag, format_http_date, is_not_modified,
    parse_http_date,
};
pub use index::{CRATE_NAME_MAX_LEN, CargoIndexPath};
pub use manifest::{CrateMetadata, MAX_CARGO_TOML_BYTES, parse_manifest, read_metadata};
pub use model::{
    CargoApiOkResponse, CargoErrorDetail, CargoErrorResponse, CargoIndexDependency, CargoIndexLine,
    CargoOwnerListResponse, CargoOwnerMutationRequest, CargoOwnerMutationResponse,
    CargoOwnerUserResponse, CargoPublishMetadata, CargoPublishResponse,
    CargoPublishWarningsResponse, CargoRegistryConfigView, CargoUserCreateRequest,
    CargoUserResponse, CargoUserUpdateRequest,
};
pub use owner::CargoOwnerService;
pub use proxy::{CargoProxyCrateService, CargoProxyIndexProvider, ProxyCrateFile, to_storage_path};
pub use publish::{
    CargoPublishPayload, CargoPublishService, MAX_CRATE_BYTES, MAX_METADATA_BYTES, read_payload,
};
pub use rebuild::{
    CargoIndexRebuildResponse, CargoIndexRebuildService, CargoIndexRebuildStats,
    infer_artifact_source, infer_registry_code, to_crate_version_source,
};
pub use registry::{DEFAULT_REGISTRY_CODE, normalize_registry_code, resolve_public_base_url};
pub use search::{
    CargoSearchCrateResponse, CargoSearchMetaResponse, CargoSearchResponse, CargoSearchService,
    CrateVersionView, normalize_keyword, select_search_entry,
};
pub use service::{
    CargoIndexService, INDEX_CACHE_MAX_BYTES, INDEX_CACHE_MAX_ENTRIES, INDEX_CACHE_TTL,
    NoProxyIndex, ProxyIndexProvider, UpstreamIndex, build_snapshot,
};
pub use user::{CargoUserService, hash_token, is_hashed};
pub use version::{
    compare_ascending, compare_descending, compare_for_registry_output, uniqueness_key, validate,
};
