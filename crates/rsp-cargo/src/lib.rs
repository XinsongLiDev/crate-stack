//! Cargo 域：私有 registry、sparse index、发布下载与代理缓存。

pub mod bundle;
pub mod bundle_pack_task;
pub mod chunk_upload;
pub mod crate_import_task;
pub mod db_error;
pub mod download;
pub mod export_task;
pub mod governance;
pub mod http_cache;
pub mod import;
pub mod index;
pub mod license;
pub mod line;
pub mod local_scan;
pub mod manifest;
pub mod model;
pub mod owner;
pub mod proxy;
pub mod publish;
pub mod rebuild;
pub mod registry;
pub mod search;
pub mod semver_req;
pub mod service;
pub mod user;
pub mod version;

pub use bundle::{
    BUNDLE_CONTENT_TYPE, CARGO_REPOSITORY_V2_FORMAT, CHECKSUMS_ENTRY, CargoRepositoryBundleCrate,
    CargoRepositoryBundleManifest, CargoRepositoryExportBundleResult,
    CargoRepositoryExportSelection, CargoRepositoryExportService,
    CargoRepositoryMultiVolumeExportResult, CargoRepositoryMultiVolumeManifest,
    CargoRepositoryVolumeFile, CargoRepositoryVolumeMetadata, MANIFEST_ENTRY, MAX_MANIFEST_BYTES,
    MIN_VOLUME_SIZE_BYTES, MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION, PackedBundle, bundle_file_name,
    bundle_prefix, expected_bundle_path, file_digest, multi_volume_manifest_file_name,
    normalize_selection, plan_volume_groups, safe_filename, safe_zip_path_segment,
    validate_safe_zip_entry_path, volume_file_name,
};
pub use bundle_pack_task::{CargoBundlePackTaskResult, CargoBundlePackTaskService};
pub use chunk_upload::{
    CHUNK_UPLOAD_ROOT, ChunkUploadPartResponse, ChunkUploadService, ChunkUploadSessionManifest,
    ChunkUploadSessionResponse, CompleteChunkUploadResponse, CreateChunkUploadRequest,
    REPOSITORY_BUNDLE_UPLOAD_TYPE,
};
pub use crate_import_task::CargoCrateImportTaskService;
pub use download::{CargoRegistryService, CrateFile, SOURCE_PROXY_CACHE};
pub use export_task::{
    ARTIFACT_KIND_MANIFEST, ARTIFACT_KIND_ZIP, CargoExportArtifact, CargoExportTaskResult,
    CargoExportTaskService, CargoRepositoryExportSetEntry, CargoRepositoryExportSetManifest,
    CreateCargoExportTaskRequest, EXPORT_SET_FORMAT, EXPORT_SET_VERSION, ExportFile,
    MAX_REGISTRY_COUNT, build_title, normalize_request,
};
pub use governance::ReleaseAgeFilter;
pub use http_cache::{
    CARGO_INDEX_MEDIA_TYPE, CargoIndexSnapshot, build_etag, format_http_date, is_not_modified,
    parse_http_date,
};
pub use import::{
    ArtifactImportResponse, CargoImportCompletenessReport, CargoImportMetadataOnlyEntry,
    CargoImportMissingDependency, CargoImportSkippedEntry, CargoImportUnresolvedDependency,
    CargoRepositoryImportService, CargoRepositoryImportSetEntryResult,
    CargoRepositoryImportSetResponse, MAX_CHECKSUMS_BYTES, RepositoryImportResult,
};
pub use index::{CRATE_NAME_MAX_LEN, CargoIndexPath};
pub use license::{LicenseFilter, LicenseVerdict};
pub use local_scan::{
    CARGO_BUNDLES_DIR, CARGO_CRATES_DIR, CreateLocalScanTaskRequest, LocalScanConfigResponse,
    LocalScanFileType, LocalScanItemResponse, LocalScanItemStatus, LocalScanRequest,
    LocalScanResponse, LocalScanService, LocalScanType, MAX_ITEMS, PROCESSED_DIR, RUSTUP_FILES_DIR,
    RUSTUP_SNAPSHOTS_DIR,
};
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
    read_payload_async,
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
    NoProxyIndex, ProxyIndexProvider, UpstreamIndex, build_snapshot, build_snapshot_with,
};
pub use user::{CargoUserService, hash_token, is_hashed};
pub use version::{
    compare_ascending, compare_descending, compare_for_registry_output, uniqueness_key, validate,
};
