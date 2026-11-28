//! rustup 域：dist / update 镜像、快照与同步任务。

pub mod channel;
pub mod channel_service;
pub mod client_manifest;
pub mod digest;
pub mod manifest;
pub mod path;
pub mod proxy;
pub mod registry;
pub mod release_service;
pub mod snapshot_service;

pub use channel::Channel;
pub use channel_service::{
    POINTER_STATUS_PROMOTED, POINTER_STATUS_READY, PromoteRustupChannelRequest,
    RustupChannelPointerView, RustupChannelService, SUPPORTED_CHANNELS,
};
pub use client_manifest::{
    cache_path_of, ensure_checksum, is_local_dist_url, materialize, resolve_dist_server,
    rewrite_urls,
};
pub use digest::{normalize_sha256, sha256_bytes, sha256_file};
pub use manifest::{
    KIND_COMPONENT, KIND_EXTENSION, KIND_PACKAGE, RustupExpectedFile, RustupManifest,
    RustupManifestFile, RustupManifestIntegrityResolver, RustupManifestMatrixEntry, parse_manifest,
};
pub use path::{
    CLIENT_MANIFEST_DIRECTORY, DIST_CACHE_ROOT, ManifestIdentity, ROLLING_CHANNELS,
    UPDATE_CACHE_ROOT, dist_cache_path, dist_request_path, dist_upstream_path, identity_from_path,
    is_rolling_channel, manifest_file_name, manifest_path_for, normalize_identity,
    normalize_manifest_path, normalize_proxy_path, normalize_version, parse_identity,
    strip_dist_prefix, upstream_ends_with_dist,
};
pub use proxy::{
    DIST_SERVER_CONFIG_KEY, RUSTUP_MEDIA_TYPE, RUSTUP_REPOSITORY_CODE, RustupProxyResponse,
    RustupProxyService,
};
pub use registry::{
    ARTIFACT_KIND_RUSTUP_FILE, ARTIFACT_SOURCE_PROXY_CACHE, ARTIFACT_SOURCE_SYNC,
    PACKAGE_FILE_STATUS_DOWNLOADED, PACKAGE_FILE_STATUS_FAILED, RELEASE_STATUS_READY,
    RUSTUP_CONTENT_TYPE, RustupArtifactRegistryService, SNAPSHOT_STATUS_FAILED,
    SNAPSHOT_STATUS_SUCCESS, slash_path,
};
pub use release_service::{
    DEFAULT_BUNDLED_CATALOG_PATH, RELEASE_CHANNEL_STABLE, RELEASE_DEFAULT_PAGE_SIZE,
    RustupReleaseCatalogEntry, RustupReleaseService, RustupReleaseSyncView,
    RustupReleaseVersionView, SOURCE_BUNDLED_RELEASES, SOURCE_KIND_BUNDLED, SOURCE_KIND_OFFICIAL,
    SOURCE_OFFICIAL_RELEASES, parse_bundled_catalog, parse_release_catalog,
};
pub use snapshot_service::{
    RustupMatrixEntryView, RustupMatrixView, RustupPackageFileView, RustupSnapshotDeleteView,
    RustupSnapshotOptionsView, RustupSnapshotService, RustupSnapshotView, effective_release_status,
};
