//! Cargo 域：私有 registry、sparse index、发布下载与代理缓存。

pub mod download;
pub mod http_cache;
pub mod index;
pub mod line;
pub mod model;
pub mod registry;
pub mod service;
pub mod version;

pub use download::{CargoRegistryService, CrateFile, SOURCE_PROXY_CACHE};
pub use http_cache::{
    CARGO_INDEX_MEDIA_TYPE, CargoIndexSnapshot, build_etag, format_http_date, is_not_modified,
    parse_http_date,
};
pub use index::{CRATE_NAME_MAX_LEN, CargoIndexPath};
pub use model::{
    CargoApiOkResponse, CargoErrorDetail, CargoErrorResponse, CargoIndexDependency, CargoIndexLine,
    CargoRegistryConfigView,
};
pub use registry::{DEFAULT_REGISTRY_CODE, normalize_registry_code, resolve_public_base_url};
pub use service::{
    CargoIndexService, INDEX_CACHE_MAX_BYTES, INDEX_CACHE_MAX_ENTRIES, INDEX_CACHE_TTL,
    NoProxyIndex, ProxyIndexProvider, UpstreamIndex, build_snapshot,
};
pub use version::{
    compare_ascending, compare_descending, compare_for_registry_output, uniqueness_key, validate,
};
