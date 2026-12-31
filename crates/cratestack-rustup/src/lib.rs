//! rustup 域：dist / update 镜像、快照与同步任务。

pub mod bundle;
pub mod cache_discovery;
pub mod cache_service;
pub mod catalog_service;
pub mod channel;
pub mod channel_scope;
pub mod channel_service;
pub mod client_manifest;
pub mod digest;
pub mod export_task;
pub mod local_scan;
pub mod manifest;
pub mod metadata_check;
pub mod path;
pub mod platform;
pub mod proxy;
pub mod registry;
pub mod release_service;
pub mod snapshot_scope;
pub mod snapshot_service;
pub mod snapshot_sync;
pub mod sync_task;
pub mod update_root;
pub mod version;
pub mod version_platforms;

pub use cache_discovery::{
    FILE_TYPE_ARCHIVE, FILE_TYPE_CHECKSUM, FILE_TYPE_EXECUTABLE, FILE_TYPE_MANIFEST,
    FILE_TYPE_OTHER, LocalManifestScan, file_type_label, file_type_of, scan_local_manifests,
};
pub use cache_service::{
    CACHE_DEFAULT_PAGE_SIZE, CACHE_MAX_PAGE_SIZE, CACHE_SOURCE_LOCAL_MANIFEST, CACHE_SOURCE_PROXY,
    CACHE_SOURCE_SNAPSHOT_FILE, CACHE_TRIM_MAX_ENTRIES, RustupCacheDiscoveryEntryView,
    RustupCacheDiscoveryPageView, RustupCacheDiscoveryQuery, RustupCacheDiscoverySummaryView,
    RustupCacheDownload, RustupCacheEntryView, RustupCachePageView, RustupCacheQuery,
    RustupCacheService, RustupCacheSummaryView, TrimRustupCacheRequest, TrimRustupCacheView,
    source_label,
};
pub use catalog_service::{
    PLATFORMS_SOURCE_BUILTIN, PLATFORMS_SOURCE_MATRIX, RustupCatalogService, RustupCatalogView,
    RustupGroupView,
};
pub use channel::Channel;
pub use channel_scope::{
    CHANNEL_SCOPE_FULL, CHANNEL_SCOPE_SELECTED, ScopeFile, build_scoped_manifest,
    missing_closure_packages, normalize_scope_kind, select_file_indices,
};
pub use channel_service::{
    POINTER_STATUS_PROMOTED, POINTER_STATUS_READY, PromoteRustupChannelRequest,
    RustupChannelPointerView, RustupChannelService, SUPPORTED_CHANNELS,
};
pub use client_manifest::{
    cache_path_of, ensure_checksum, is_local_dist_url, materialize, resolve_dist_server,
    rewrite_urls,
};
pub use digest::{
    normalize_hash, normalize_sha256, parse_checksum_text, sha256_bytes, sha256_file,
};
pub use export_task::{
    CreateRustupExportTaskRequest, NormalizedRustupExportRequest, RustupExportArtifact,
    RustupExportFile, RustupExportTaskResult, RustupExportTaskService,
};
pub use local_scan::RustupLocalScanService;
pub use manifest::{
    KIND_COMPONENT, KIND_EXTENSION, KIND_PACKAGE, RustupExpectedFile, RustupManifest,
    RustupManifestFile, RustupManifestIntegrityResolver, RustupManifestMatrixEntry, parse_manifest,
};
pub use metadata_check::{
    RustupMetadataCheckItemView, RustupMetadataCheckRequest, RustupMetadataCheckService,
    RustupMetadataCheckView,
};
pub use path::{
    CLIENT_MANIFEST_DIRECTORY, DIST_CACHE_ROOT, DIST_DIRECTORY, ManifestIdentity,
    UPDATE_CACHE_ROOT, dist_cache_path, dist_request_path, dist_upstream_path, identity_from_path,
    manifest_file_name, manifest_path_for, normalize_identity, normalize_manifest_path,
    normalize_proxy_path, parse_identity, strip_dist_prefix, upstream_ends_with_dist,
};
pub use platform::{DEFAULT_ENVIRONMENT, RustupPlatformView, parse_platform, platform_views};
pub use proxy::{
    RUSTUP_MEDIA_TYPE, RUSTUP_REPOSITORY_CODE, RustupProxyResponse, RustupProxyService,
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
    RustupSnapshotFileQuery, RustupSnapshotFilesPageView, RustupSnapshotFilesSummaryView,
    RustupSnapshotOptionsView, RustupSnapshotService, RustupSnapshotView, effective_release_status,
};
pub use snapshot_sync::{
    PACKAGE_FILE_STATUS_PENDING, RELEASE_STATUS_DISCOVERED, RUSTUP_SNAPSHOT_IMPORT_INTERVAL_MS,
    RustupSnapshotImportGate, RustupSnapshotOnlineSyncService, RustupSnapshotSyncRequest,
    SNAPSHOT_CHANNEL_VERSION, SNAPSHOT_MODE_FULL, SNAPSHOT_MODE_METADATA, SNAPSHOT_MODE_SELECTED,
    SNAPSHOT_STALE_MESSAGE, SNAPSHOT_STATUS_PENDING, resolve_mode,
};
pub use sync_task::{
    ACTION_CANCEL, ACTION_DELETE, ACTION_PAUSE, ACTION_RESUME, ACTION_RETRY_FAILED, ACTION_STOP,
    CreateRustupSyncTaskRequest, DIRTY_COUNTER_TASK_LIMIT, DirtyCounterTasks,
    FILE_STATUS_DOWNLOADED, FILE_STATUS_FAILED, FILE_STATUS_PAUSED, FILE_STATUS_PENDING,
    FILE_STATUS_QUEUED, FILE_STATUS_RUNNING, FILE_STATUS_SKIPPED, PROXY_SELECTION_AUTO,
    PROXY_SELECTION_INCLUDE, PullRustupCacheRequest, PullRustupSnapshotMissingRequest,
    RustupDownloadLimiter, RustupSnapshotSupplementFileView, RustupSnapshotSupplementPreviewView,
    RustupSyncTaskControlView, RustupSyncTaskFileCountsView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskService, RustupSyncTaskView, TASK_DEFAULT_PAGE_SIZE,
    TASK_FILE_DEFAULT_PAGE_SIZE, TASK_LIVE_FILE_PAGE_SIZE, TASK_PHASE_COMPLETED,
    TASK_PHASE_DOWNLOADING, TASK_PHASE_METADATA, TASK_PHASE_PLANNING, TASK_STATUS_CANCELED,
    TASK_STATUS_CANCELING, TASK_STATUS_FAILED, TASK_STATUS_PARTIAL_FAILED, TASK_STATUS_PAUSED,
    TASK_STATUS_PENDING, TASK_STATUS_RUNNING, TASK_STATUS_STOPPED, TASK_STATUS_STOPPING,
    TASK_STATUS_SUCCESS,
};
pub use update_root::{
    ARCHIVE_PREFIX, BOOTSTRAP_PREFIX, RELEASE_MANIFEST_FILE_NAME, RUSTUP_INIT_FILE_NAME,
    RUSTUP_INIT_WINDOWS_FILE_NAME, RustupUpdateRootSyncService, SHA256_SUFFIX,
    normalize_host_triples, parse_rustup_version, rustup_init_file_name,
};
pub use version::{
    ROLLING_CHANNELS, extract_version, is_dated_channel, is_exact_version, is_rolling_channel,
    is_valid_version, normalize_version,
};
pub use version_platforms::{
    PLATFORMS_SOURCE_MANIFEST_CACHE, PLATFORMS_SOURCE_SNAPSHOT, PLATFORMS_SOURCE_UPSTREAM,
    RustupVersionPlatformView, RustupVersionPlatformsCache, RustupVersionPlatformsService,
    RustupVersionPlatformsView,
};
