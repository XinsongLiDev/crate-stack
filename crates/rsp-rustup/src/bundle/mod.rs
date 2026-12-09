//! rustup 仓库级 v2 离线包：格式常量、DTO、版本链选择与通用编解码。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use rsp_common::{AppError, ErrorCode};

use crate::path::normalize_version;

pub mod exporter;
pub mod importer;
pub mod planner;
pub mod presets;
pub mod upload;

pub use exporter::{ExportProgress, RustupRepositoryExportService};
pub use importer::RustupRepositoryV2Importer;
pub use planner::{
    DIST_CACHE_ROOT_PATH, RustupChannelPointerEntryRecord, RustupExportPrecheck,
    RustupReleaseCatalogEntryRecord, RustupRepositoryExportPlanner, SnapshotBundle,
    UPDATE_CACHE_ROOT_PATH, resolve_export_mode,
};
pub use presets::{
    COMPONENT_PRESETS, ComponentPreset, PLATFORM_PRESETS, PRESET_WILDCARD, PlatformPreset,
    expand_components, expand_platforms,
};
pub use upload::RustupMultiVolumeUploadService;

/// 离线包内固定使用的 channel 名称。
pub const VERSION_CHANNEL: &str = "version";
/// v2 仓库包格式标识。
pub const REPOSITORY_V2_FORMAT: &str = "rust-rsp-rustup-repository-v2";
/// v2 仓库包格式版本。
pub const REPOSITORY_V2_VERSION: i32 = 2;
/// rustup 仓库编码。
pub const DEFAULT_RUSTUP_REPOSITORY_CODE: &str = "rustup";
/// 包内清单条目名。
pub const MANIFEST_ENTRY: &str = "manifest.json";
/// 快照元数据条目名。
pub const SNAPSHOTS_METADATA_ENTRY: &str = "metadata/snapshots.jsonl.zst";
/// 包文件元数据条目名。
pub const PACKAGE_FILES_METADATA_ENTRY: &str = "metadata/package-files.jsonl.zst";
/// 目标矩阵元数据条目名。
pub const MATRIX_METADATA_ENTRY: &str = "metadata/matrix.jsonl.zst";
/// 发布目录元数据条目名。
pub const RELEASE_CATALOG_METADATA_ENTRY: &str = "metadata/release-catalog.jsonl.zst";
/// channel 指针元数据条目名。
pub const CHANNEL_POINTERS_METADATA_ENTRY: &str = "metadata/channel-pointers.jsonl.zst";
/// dist 缓存元数据条目名。
pub const DIST_CACHE_METADATA_ENTRY: &str = "metadata/dist-cache-files.jsonl.zst";
/// update 缓存元数据条目名。
pub const UPDATE_CACHE_METADATA_ENTRY: &str = "metadata/update-cache-files.jsonl.zst";
/// dist 制品 blob 前缀。
pub const DIST_BLOB_PREFIX: &str = "blobs/dist/";
/// manifest blob 前缀。
pub const MANIFEST_BLOB_PREFIX: &str = "blobs/manifests/";
/// dist 缓存 blob 前缀。
pub const DIST_CACHE_BLOB_PREFIX: &str = "blobs/dist-cache/";
/// update 缓存 blob 前缀。
pub const UPDATE_CACHE_BLOB_PREFIX: &str = "blobs/update-cache/";
/// 元数据 zstd 压缩级别。
pub const ZSTD_METADATA_COMPRESSION_LEVEL: i32 = 3;
/// 多卷清单格式标识。
pub const MULTIVOLUME_FORMAT: &str = "rust-rsp-rustup-repository-v2-multivolume";
/// 多卷清单格式版本。
pub const MULTIVOLUME_VERSION: i32 = 1;
/// 特性：单层 tar。
pub const FEATURE_SINGLE_LAYER_TAR: &str = "single-layer-tar";
/// 特性：zstd JSONL 元数据。
pub const FEATURE_ZSTD_JSONL: &str = "zstd-jsonl";
/// 特性：原始 blob。
pub const FEATURE_RAW_BLOBS: &str = "raw-blobs";
/// 特性：manifest 优先。
pub const FEATURE_MANIFEST_FIRST: &str = "manifest-first";
/// 特性：版本链选择。
pub const FEATURE_VERSION_CHAIN_SELECTION: &str = "version-chain-selection";
/// 导出包内容类型。
pub const BUNDLE_CONTENT_TYPE: &str = "application/x-tar";
/// 单卷最小字节数（64 MiB）。
pub const MIN_VOLUME_SIZE_BYTES: i64 = 64 * 1024 * 1024;
/// 版本链范围：全量。
pub const CHAIN_SCOPE_FULL: i32 = 1;
/// 版本链范围：指定链。
pub const CHAIN_SCOPE_SELECTED: i32 = 2;
/// 导出选择模式：全部。
pub const EXPORT_MODE_ALL: i32 = 1;
/// 导出选择模式：指定版本。
pub const EXPORT_MODE_VERSIONS: i32 = 2;
/// 导出选择模式：channel 指针。
pub const EXPORT_MODE_CHANNEL_POINTERS: i32 = 3;
/// 导出产物类型：单卷 tar。
pub const EXPORT_ARTIFACT_ARCHIVE: i32 = 1;
/// 导出产物类型：多卷清单。
pub const EXPORT_ARTIFACT_MANIFEST: i32 = 2;
/// 导出产物类型：分卷。
pub const EXPORT_ARTIFACT_VOLUME: i32 = 3;
/// 导出目录相对路径。
pub const EXPORT_DIRECTORY: &str = "exports";
/// 导入 staging 目录相对路径。
pub const IMPORT_STAGING_DIRECTORY: &str = "rustup/imports/staging";
/// 元数据临时目录相对路径。
pub const METADATA_TMP_DIRECTORY: &str = "tmp";

/// 导出筛选条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryExportSelection {
    /// 选择模式，缺省为全部。
    pub mode: Option<i32>,
    /// 精确版本列表。
    pub versions: Vec<String>,
    /// 版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
    /// 是否仅导出已下载文件，缺省为 true。
    pub downloaded_only: Option<bool>,
    /// 是否包含发布目录，缺省为 true。
    pub include_release_catalog: Option<bool>,
    /// 是否包含 channel 指针，缺省为 true。
    pub include_channel_pointers: Option<bool>,
    /// 制品压缩格式白名单（`xz`/`gz`/`zst`），空表示只导 `xz`。
    pub archive_formats: Vec<String>,
}

/// 导入筛选条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryImportSelection {
    /// 版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
    /// 导入完成后尝试提升的 channel 列表，空表示不提升。
    pub promote_channels: Vec<String>,
}

/// 单版本发布链选择。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupVersionChainSelection {
    /// 精确 Rust 版本。
    pub version: String,
    /// 版本链范围 code。
    pub scope: Option<i32>,
    /// host triple 白名单。
    pub host_triples: Vec<String>,
    /// target triple 白名单。
    pub target_triples: Vec<String>,
    /// component 白名单。
    pub components: Vec<String>,
    /// 平台组预设，展开后并入 `host_triples`。
    pub platform_presets: Vec<String>,
    /// 组件组预设，展开后并入 `components`。
    pub component_presets: Vec<String>,
}

/// v2 包计数信息。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryV2Counts {
    /// 快照数。
    pub snapshots: i64,
    /// 包文件数。
    pub package_files: i64,
    /// 矩阵条目数。
    pub matrix_entries: i64,
    /// 发布目录条目数。
    pub release_catalog_entries: i64,
    /// channel 指针数。
    pub channel_pointers: i64,
    /// dist 缓存文件数。
    pub dist_cache_files: i64,
    /// update 缓存文件数。
    pub update_cache_files: i64,
    /// blob 文件数。
    pub blob_files: i64,
    /// 仅元数据文件数。
    pub metadata_only_files: i64,
    /// blob 字节数。
    pub blob_bytes: i64,
}

/// v2 包元数据条目路径集合。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2MetadataFiles {
    /// 快照元数据条目。
    pub snapshots: String,
    /// 包文件元数据条目。
    pub package_files: String,
    /// 矩阵元数据条目。
    pub matrix_entries: String,
    /// 发布目录元数据条目。
    pub release_catalog: String,
    /// channel 指针元数据条目。
    pub channel_pointers: String,
    /// dist 缓存元数据条目。
    pub dist_cache_files: String,
    /// update 缓存元数据条目。
    pub update_cache_files: String,
}

impl Default for RustupRepositoryV2MetadataFiles {
    fn default() -> Self {
        Self {
            snapshots: SNAPSHOTS_METADATA_ENTRY.to_owned(),
            package_files: PACKAGE_FILES_METADATA_ENTRY.to_owned(),
            matrix_entries: MATRIX_METADATA_ENTRY.to_owned(),
            release_catalog: RELEASE_CATALOG_METADATA_ENTRY.to_owned(),
            channel_pointers: CHANNEL_POINTERS_METADATA_ENTRY.to_owned(),
            dist_cache_files: DIST_CACHE_METADATA_ENTRY.to_owned(),
            update_cache_files: UPDATE_CACHE_METADATA_ENTRY.to_owned(),
        }
    }
}

impl RustupRepositoryV2MetadataFiles {
    /// 按固定顺序返回全部元数据条目。
    pub fn entries(&self) -> [&str; 7] {
        [
            self.snapshots.as_str(),
            self.package_files.as_str(),
            self.matrix_entries.as_str(),
            self.release_catalog.as_str(),
            self.channel_pointers.as_str(),
            self.dist_cache_files.as_str(),
            self.update_cache_files.as_str(),
        ]
    }
}

/// v2 包清单。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2Manifest {
    /// 格式标识。
    pub format: String,
    /// 格式版本。
    pub version: i32,
    /// 仓库编码。
    pub repository_code: String,
    /// 生成时间。
    pub created_at: DateTime<FixedOffset>,
    /// 是否仅导出已下载文件。
    pub downloaded_only: bool,
    /// 选择模式 code。
    pub selection_mode: i32,
    /// 已选快照版本。
    pub selected_versions: Vec<String>,
    /// 版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
    /// 包特性。
    pub features: Vec<String>,
    /// 必需特性。
    pub required_features: Vec<String>,
    /// 元数据条目集合。
    pub metadata: RustupRepositoryV2MetadataFiles,
    /// 计数信息。
    pub counts: RustupRepositoryV2Counts,
}

/// blob 期望条目。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryV2BlobExpectation {
    /// 包内条目路径。
    pub entry_path: String,
    /// 导入目标存储相对路径。
    pub storage_path: String,
    /// 期望字节数。
    pub size_bytes: Option<i64>,
    /// 期望 SHA-256。
    pub sha256: Option<String>,
}

/// 快照元数据记录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2SnapshotRecord {
    /// 快照版本。
    pub version: String,
    /// 快照元数据。
    pub snapshot: RustupSnapshotBundleSnapshot,
}

/// 包内快照元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupSnapshotBundleSnapshot {
    /// 请求版本。
    pub requested_version: Option<String>,
    /// 解析出的精确版本。
    pub version: String,
    /// channel 名称。
    pub channel: Option<String>,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 同步模式 code。
    pub sync_mode: Option<i32>,
    /// 发布状态 code。
    pub release_status: Option<i32>,
    /// 已提升 channel。
    pub promoted_channel: Option<String>,
    /// 源环境 manifest 路径。
    pub manifest_path: Option<String>,
    /// manifest blob 条目路径。
    pub manifest_entry: Option<String>,
}

/// 包文件元数据记录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2PackageFileRecord {
    /// 快照版本。
    pub snapshot_version: String,
    /// 包文件元数据。
    pub file: RustupSnapshotBundleFile,
}

/// 包内包文件元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupSnapshotBundleFile {
    /// blob 条目路径，空表示仅元数据。
    pub path: Option<String>,
    /// 包名。
    pub package_name: String,
    /// 组件类型。
    pub component_kind: String,
    /// host triple。
    pub host_triple: Option<String>,
    /// target triple。
    pub target_triple: Option<String>,
    /// 文件名。
    pub file_name: String,
    /// 上游 URL。
    pub upstream_url: String,
    /// 源环境存储路径。
    pub storage_path: Option<String>,
    /// 文件 SHA-256。
    pub sha256: Option<String>,
    /// 文件字节数。
    pub size_bytes: Option<i64>,
    /// 是否可用。
    pub available: Option<bool>,
    /// 文件状态 code。
    pub status: Option<i32>,
}

/// 矩阵元数据记录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2MatrixEntryRecord {
    /// 快照版本。
    pub snapshot_version: String,
    /// 矩阵条目。
    pub entry: RustupSnapshotBundleMatrixEntry,
}

/// 包内矩阵条目。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupSnapshotBundleMatrixEntry {
    /// host triple。
    pub host_triple: String,
    /// target triple。
    pub target_triple: String,
    /// 组件名。
    pub component_name: String,
    /// 组件类型。
    pub component_kind: String,
    /// 是否可用。
    pub available: Option<bool>,
}

/// 多卷清单。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryV2MultiVolumeManifest {
    /// 格式标识。
    pub format: String,
    /// 格式版本。
    pub version: i32,
    /// 总卷数。
    pub total_volumes: i32,
    /// 单卷大小上限。
    pub max_volume_size_bytes: i64,
    /// 分卷列表。
    pub volumes: Vec<RustupRepositoryV2VolumeMetadata>,
}

/// 分卷元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryV2VolumeMetadata {
    /// 卷序号，从 0 开始。
    pub volume_index: i32,
    /// 卷文件名。
    pub file_name: String,
    /// 卷字节数。
    pub size_bytes: i64,
    /// 卷 SHA-256。
    pub sha256: String,
}

/// 缓存文件元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupRepositoryCacheFile {
    /// 包内 blob 条目路径。
    pub path: String,
    /// 存储相对路径。
    pub storage_path: String,
    /// 文件字节数。
    pub size_bytes: Option<i64>,
    /// 文件 SHA-256。
    pub sha256: Option<String>,
}

/// 快照导入结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotImportResponse {
    /// 快照 ID。
    pub snapshot_id: i64,
    /// 快照版本。
    pub version: String,
    /// 新导入文件数。
    pub imported_files: i64,
    /// 跳过文件数。
    pub skipped_files: i64,
    /// 复用文件数。
    pub reused_files: i64,
    /// 仅元数据文件数。
    pub metadata_only_files: i64,
    /// 元数据更新数。
    pub updated_metadata: i64,
    /// 内容冲突数。
    pub duplicate_files: i64,
    /// 本次导入后实际提升成功的 channel 列表。
    #[serde(default)]
    pub promoted_channels: Vec<String>,
}

/// 多卷导出结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryMultiVolumeExportResponse {
    /// 清单相对路径。
    pub manifest_relative_path: String,
    /// 清单文件名。
    pub manifest_file_name: String,
    /// 分卷相对路径列表。
    pub volume_relative_paths: Vec<String>,
    /// 分卷文件名列表。
    pub volume_file_names: Vec<String>,
    /// 总卷数。
    pub total_volumes: i32,
    /// 总字节数。
    pub total_size_bytes: i64,
    /// 快照数。
    pub snapshot_count: i64,
    /// 快照版本列表。
    pub versions: Vec<String>,
    /// 是否仅导出已下载文件。
    pub downloaded_only: bool,
    /// 单卷大小上限。
    pub max_volume_size_bytes: i64,
}

/// 多卷上传会话创建请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RustupMultiVolumeUploadSessionRequest {
    /// 多卷清单。
    pub manifest: Option<RustupRepositoryV2MultiVolumeManifest>,
    /// 导入筛选条件。
    pub selection: Option<RustupRepositoryImportSelection>,
}

/// 多卷上传会话响应。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupMultiVolumeUploadSessionResponse {
    /// 上传会话 ID。
    pub upload_id: String,
    /// 已上传卷序号。
    pub uploaded_volumes: Vec<i32>,
}

/// 单个分卷的分片上传进度。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupVolumeChunkProgressResponse {
    /// 已落盘的分片索引，升序去重，供断点续传跳过。
    pub uploaded_chunks: Vec<i32>,
    /// 已落盘分片的字节合计。
    pub uploaded_bytes: i64,
    /// 本卷按服务端分片大小切出的分片总数。
    pub total_chunks: i32,
    /// 本卷总字节数（清单记录值）。
    pub total_bytes: i64,
    /// 服务端使用的分片大小，客户端必须按它切片。
    pub chunk_size: i64,
}

/// 导出结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupRepositoryExportResult {
    /// 单卷包路径。
    pub archive_path: Option<String>,
    /// 多卷清单路径。
    pub manifest_path: Option<String>,
    /// 分卷路径列表。
    pub volume_paths: Vec<String>,
    /// 分卷元数据。
    pub volume_metadata: Vec<RustupRepositoryV2VolumeMetadata>,
    /// 总字节数。
    pub total_size_bytes: i64,
    /// 快照数。
    pub snapshot_count: i64,
    /// 快照版本列表。
    pub versions: Vec<String>,
    /// 单卷 SHA-256。
    pub archive_sha256: Option<String>,
    /// 清单字节数。
    pub manifest_size_bytes: i64,
    /// 清单 SHA-256。
    pub manifest_sha256: Option<String>,
    /// 是否多卷。
    pub multi_volume: bool,
}

/// 导出计划。
#[derive(Debug, Clone)]
pub struct RustupRepositoryExportPlan {
    /// 清单。
    pub manifest: RustupRepositoryV2Manifest,
    /// 清单字节。
    pub manifest_bytes: Vec<u8>,
    /// 元数据临时文件（按固定顺序）。
    pub metadata_entries: Vec<RustupExportMetadataFile>,
    /// blob 条目（条目路径 + 源文件路径）。
    pub blobs: Vec<RustupRepositoryExportBlob>,
    /// 快照版本列表。
    pub versions: Vec<String>,
    /// blob 总字节数。
    pub blob_bytes: i64,
    /// 元数据条目的字节数，顺序与 `metadata_entries` 的写入顺序一致。
    ///
    /// 预检不落盘，这里保存只计数得到的估算值；导出时为临时文件的真实大小。
    pub metadata_entry_sizes: Vec<i64>,
    /// 估算总字节数。
    pub estimated_bytes: i64,
}

/// 导出计划中的元数据临时文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupExportMetadataFile {
    /// 包内条目路径。
    pub entry_path: String,
    /// 临时文件绝对路径。
    pub temp_path: std::path::PathBuf,
    /// 文件字节数。
    pub size_bytes: i64,
}
/// 导出计划中的 blob 条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupRepositoryExportBlob {
    /// 包内条目路径。
    pub entry_path: String,
    /// 源文件绝对路径。
    pub source_path: std::path::PathBuf,
    /// 文件字节数。
    pub size_bytes: i64,
}

/// 饱和加法。
pub fn saturated_add(left: i64, right: i64) -> i64 {
    if right <= 0 {
        return left;
    }
    left.saturating_add(right)
}

/// tar 每个条目的固定文件头字节数。
const TAR_HEADER_BYTES: i64 = 512;

/// 切卷判据里的预留开销：一个 tar 头再加一个 512 字节块，
/// 保证「刚好装满」的卷还能写下一个条目的头。
pub const TAR_ENTRY_OVERHEAD_BYTES: i64 = 1024;

/// 单个 tar 条目在卷内实际占用的字节数（512 字节头 + 内容按 512 对齐）。
pub fn tar_entry_bytes(size_bytes: i64) -> i64 {
    let size = size_bytes.max(0);
    let padded = size.saturating_add(TAR_HEADER_BYTES - 1) / TAR_HEADER_BYTES * TAR_HEADER_BYTES;
    padded.saturating_add(TAR_HEADER_BYTES)
}

/// 判断写入下一个 blob 之前是否需要切卷。
///
/// 导出与预检必须共用这一份判据，否则预检给出的卷数会与真实产物不一致。
/// `header_size` 是本卷头部的字节数：首卷为 manifest 与元数据的实际占用，
/// 无头部的后续卷为 0；只有本卷至少写入一个 blob 之后才允许切卷。
pub fn should_roll_volume(current: i64, header_size: i64, next: i64, limit: i64) -> bool {
    current > header_size
        && saturated_add(current, saturated_add(next, TAR_ENTRY_OVERHEAD_BYTES)) > limit
}

/// 计算文件字节数与 SHA-256。
pub fn file_digest(path: &Path) -> Result<(i64, String), AppError> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_i64;
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total = total.saturating_add(read as i64);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// 计算字节切片 SHA-256。
pub fn bytes_digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 规范化存储路径为斜杠分隔字符串。
pub fn normalize_storage_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 从上游 URL 提取请求路径。
pub fn request_path_from_upstream_url(url: &str) -> String {
    let raw = url::Url::parse(url)
        .map(|parsed| parsed.path().to_owned())
        .unwrap_or_else(|_| url.to_owned());
    raw.trim_start_matches('/').to_owned()
}

/// 生成安全文件名。
pub fn safe_filename(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "file".to_owned();
    }
    trimmed
        .chars()
        .map(|value| match value {
            '\\' | '/' | ':' => '-',
            other => other,
        })
        .collect()
}

/// 判断是否安全的相对路径。
pub fn is_safe_relative_path(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    if path.contains('\\') || path.contains(':') {
        return false;
    }
    if path.starts_with('/') {
        return false;
    }
    if path == "." || path == ".." {
        return false;
    }
    if path.starts_with("../") || path.ends_with("/..") || path.contains("/../") {
        return false;
    }
    !path.contains("//")
}

/// 校验 v2 包条目路径。
pub fn validate_v2_entry_path(path: &str) -> Result<(), AppError> {
    if is_safe_relative_path(path) {
        return Ok(());
    }
    Err(AppError::with_message(
        ErrorCode::RustupRepositoryV2EntryPathInvalid,
        format!("rustup 仓库 v2 包条目路径不合法: {path}"),
    ))
}

/// 判断是否安全的导出文件名。
pub fn is_safe_export_file_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

/// 判断是否合法的 SHA-256 十六进制串。
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|item| item.is_ascii_hexdigit())
}

/// 规范化版本列表（保序去重）。
pub fn normalize_version_list(values: &[String]) -> Result<Vec<String>, AppError> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for value in values {
        let normalized = normalize_version(value)?;
        if seen.insert(normalized.clone()) {
            result.push(normalized);
        }
    }
    Ok(result)
}

/// 规范化可选字符串（空白视为 None）。
pub fn trim_to_none(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 支持的制品压缩格式。
pub const ARCHIVE_FORMATS: [&str; 3] = ["xz", "gz", "zst"];
/// 缺省导出的压缩格式：xz 体积约为 gz 的 56%，且每个包都有对应制品。
pub const DEFAULT_ARCHIVE_FORMAT: &str = "xz";

/// 规范化压缩格式白名单（小写去重、按 `ARCHIVE_FORMATS` 顺序输出）。
///
/// 空列表返回缺省值 `["xz"]`；未知格式返回
/// `RustupExportArchiveFormatInvalid`。
pub fn normalize_archive_formats(values: &[String]) -> Result<Vec<String>, AppError> {
    if values.is_empty() {
        return Ok(vec![DEFAULT_ARCHIVE_FORMAT.to_owned()]);
    }
    let mut seen = BTreeSet::new();
    for value in values {
        let normalized = value.trim().to_lowercase();
        if normalized.is_empty() {
            continue;
        }
        if !ARCHIVE_FORMATS.contains(&normalized.as_str()) {
            return Err(AppError::with_message(
                ErrorCode::RustupExportArchiveFormatInvalid,
                format!("rustup 导出压缩格式只能是 xz、gz 或 zst: {value}"),
            ));
        }
        seen.insert(normalized);
    }
    if seen.is_empty() {
        return Ok(vec![DEFAULT_ARCHIVE_FORMAT.to_owned()]);
    }
    Ok(ARCHIVE_FORMATS
        .iter()
        .filter(|item| seen.contains(**item))
        .map(|item| (*item).to_owned())
        .collect())
}

/// 判断清单文件名是否属于指定压缩格式。
pub fn file_matches_archive_formats(file_name: &str, formats: &[String]) -> bool {
    formats.iter().any(|format| {
        let suffix = format!(".tar.{format}");
        file_name.to_lowercase().ends_with(&suffix)
    })
}

/// 版本链规则。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupVersionChainRule {
    /// 精确版本。
    pub version: String,
    /// 是否全量。
    pub full: bool,
    /// host triple 白名单（小写）。
    pub host_triples: BTreeSet<String>,
    /// target triple 白名单（小写）。
    pub target_triples: BTreeSet<String>,
    /// component 白名单（小写）。
    pub components: BTreeSet<String>,
}

impl RustupVersionChainRule {
    /// 构造全量规则。
    pub fn full(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            full: true,
            host_triples: BTreeSet::new(),
            target_triples: BTreeSet::new(),
            components: BTreeSet::new(),
        }
    }

    /// 判断是否命中三元组。
    pub fn includes(
        &self,
        host: Option<&str>,
        target: Option<&str>,
        component: &str,
        ignore_blank: bool,
    ) -> bool {
        if self.full {
            return true;
        }
        dimension_matches(&self.host_triples, host, ignore_blank)
            && dimension_matches(&self.target_triples, target, ignore_blank)
            && dimension_matches(&self.components, Some(component), ignore_blank)
    }

    /// 判断文件名是否命中。
    pub fn includes_file_name(&self, file_name: &str) -> bool {
        if self.full || file_name.trim().is_empty() {
            return true;
        }
        let lowered = file_name.trim().to_lowercase();
        contains_any(&self.host_triples, &lowered)
            && contains_any(&self.target_triples, &lowered)
            && contains_any(&self.components, &lowered)
    }

    /// 转换为协议选择项。
    pub fn to_selection(&self) -> RustupVersionChainSelection {
        if self.full {
            return RustupVersionChainSelection {
                version: self.version.clone(),
                scope: Some(CHAIN_SCOPE_FULL),
                ..RustupVersionChainSelection::default()
            };
        }
        RustupVersionChainSelection {
            version: self.version.clone(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            host_triples: self.host_triples.iter().cloned().collect(),
            target_triples: self.target_triples.iter().cloned().collect(),
            components: self.components.iter().cloned().collect(),
            platform_presets: Vec::new(),
            component_presets: Vec::new(),
        }
    }
}

fn dimension_matches(allowed: &BTreeSet<String>, value: Option<&str>, ignore_blank: bool) -> bool {
    if allowed.is_empty() || allowed.contains(presets::PRESET_WILDCARD) {
        return true;
    }
    // 行值 "*" 表示「该维度适用于全部取值」（rust-src、rust-mingw 在快照里
    // host/target 都是 "*"），必须放行；否则一旦指定了具体平台，这些单行
    // 制品会被三维 AND 判为不命中而漏导。
    if let Some(item) = value.map(str::trim).filter(|item| !item.is_empty()) {
        if item == presets::PRESET_WILDCARD {
            return true;
        }
        return allowed.contains(&item.to_lowercase());
    }
    ignore_blank
}

fn contains_any(allowed: &BTreeSet<String>, file_name: &str) -> bool {
    allowed.is_empty()
        || allowed.contains(presets::PRESET_WILDCARD)
        || allowed.iter().any(|item| file_name.contains(item.as_str()))
}

/// 版本链选择器。
#[derive(Debug, Clone, Default)]
pub struct RustupVersionChainSelector {
    rules: BTreeMap<String, Vec<RustupVersionChainRule>>,
    order: Vec<String>,
    normalized: Vec<RustupVersionChainSelection>,
}

impl RustupVersionChainSelector {
    /// 依据协议选择项构造。
    pub fn of(selections: &[RustupVersionChainSelection]) -> Result<Self, AppError> {
        let mut selector = Self::default();
        for selection in selections {
            let version = normalize_version(&selection.version)?;
            let rule = normalize_rule(&version, selection)?;
            if !selector.order.iter().any(|item| item == &version) {
                selector.order.push(version.clone());
            }
            let bucket = selector.rules.entry(version).or_default();
            if !bucket.iter().any(|item| item == &rule) {
                bucket.push(rule.clone());
            }
            selector.normalized.push(rule.to_selection());
        }
        Ok(selector)
    }

    /// 是否存在版本选择。
    pub fn has_selections(&self) -> bool {
        !self.order.is_empty()
    }

    /// 规范化后的选择项。
    pub fn normalized_selections(&self) -> Vec<RustupVersionChainSelection> {
        self.normalized.clone()
    }

    /// 已选版本（保持插入顺序）。
    pub fn selected_versions(&self) -> Vec<String> {
        self.order.clone()
    }

    /// 判断是否包含某版本。
    pub fn contains_version(&self, version: &str) -> bool {
        let lowered = version.trim().to_lowercase();
        self.order.iter().any(|item| item == &lowered)
    }

    /// 取某版本的规则集合。
    pub fn rules_for(&self, version: &str) -> Vec<RustupVersionChainRule> {
        let lowered = version.trim().to_lowercase();
        self.rules
            .get(&lowered)
            .cloned()
            .unwrap_or_else(|| vec![RustupVersionChainRule::full(&lowered)])
    }

    /// 判断包文件是否被选中。
    pub fn includes_package(
        &self,
        version: &str,
        host: Option<&str>,
        target: Option<&str>,
        package_name: &str,
    ) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes(host, target, package_name, true))
    }

    /// 判断矩阵条目是否被选中。
    pub fn includes_matrix(
        &self,
        version: &str,
        host: Option<&str>,
        target: Option<&str>,
        component: &str,
    ) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes(host, target, component, true))
    }

    /// 判断缓存文件名是否被选中。
    pub fn includes_cache_file_name(&self, version: &str, file_name: &str) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes_file_name(file_name))
    }
}

fn normalize_rule(
    version: &str,
    selection: &RustupVersionChainSelection,
) -> Result<RustupVersionChainRule, AppError> {
    let scope = selection.scope.unwrap_or(CHAIN_SCOPE_FULL);
    let mut hosts = normalize_values(&selection.host_triples);
    let targets = normalize_values(&selection.target_triples);
    let mut components = normalize_values(&selection.components);
    if scope == CHAIN_SCOPE_SELECTED {
        hosts.extend(presets::expand_platforms(&selection.platform_presets)?);
        components.extend(presets::expand_components(&selection.component_presets)?);
    }
    if scope != CHAIN_SCOPE_SELECTED
        || (hosts.is_empty() && targets.is_empty() && components.is_empty())
    {
        return Ok(RustupVersionChainRule::full(version));
    }
    Ok(RustupVersionChainRule {
        version: version.to_owned(),
        full: false,
        host_triples: hosts,
        target_triples: targets,
        components,
    })
}

fn normalize_values(values: &[String]) -> BTreeSet<String> {
    values
        .iter()
        .map(|item| item.trim().to_lowercase())
        .filter(|item| !item.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_rule_normalizes_selected_scope() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            host_triples: vec![" X86_64-unknown-linux-gnu ".to_owned()],
            target_triples: Vec::new(),
            components: vec!["Rustc".to_owned()],
            ..Default::default()
        }])
        .expect("版本链选择应可构造");
        assert!(selector.has_selections());
        assert!(selector.includes_package(
            "1.75.0",
            Some("x86_64-unknown-linux-gnu"),
            None,
            "rustc"
        ));
        assert!(!selector.includes_package(
            "1.75.0",
            Some("aarch64-unknown-linux-gnu"),
            None,
            "rustc"
        ));
    }

    #[test]
    fn empty_selected_scope_falls_back_to_full() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            ..Default::default()
        }])
        .expect("版本链选择应可构造");
        let rules = selector.rules_for("1.75.0");
        assert!(rules[0].full);
    }

    #[test]
    fn safe_relative_path_rejects_escape() {
        assert!(is_safe_relative_path("rustup/dist-cache/dist/a.toml"));
        assert!(!is_safe_relative_path("../etc/passwd"));
        assert!(!is_safe_relative_path("/abs/path"));
        assert!(!is_safe_relative_path("a//b"));
    }

    #[test]
    fn platform_preset_expands_to_hosts() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            platform_presets: vec!["Macos".to_owned()],
            ..Default::default()
        }])
        .expect("预设应可展开");
        assert!(selector.includes_package("1.75.0", Some("aarch64-apple-darwin"), None, "rustc"));
        assert!(!selector.includes_package(
            "1.75.0",
            Some("x86_64-unknown-linux-gnu"),
            None,
            "rustc"
        ));
    }

    #[test]
    fn unknown_preset_reports_invalid() {
        let error = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            platform_presets: vec!["no-such-preset".to_owned()],
            ..Default::default()
        }])
        .expect_err("未知预设必须报错");
        assert_eq!(error.code(), ErrorCode::RustupExportPresetInvalid);
    }

    #[test]
    fn component_preset_narrows_packages() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            component_presets: vec!["minimal".to_owned()],
            ..Default::default()
        }])
        .expect("组件组应可展开");
        assert!(selector.includes_package(
            "1.75.0",
            Some("x86_64-unknown-linux-gnu"),
            None,
            "rustc"
        ));
        assert!(!selector.includes_package(
            "1.75.0",
            Some("x86_64-unknown-linux-gnu"),
            None,
            "rustc-dev"
        ));
    }

    #[test]
    fn full_component_preset_keeps_everything() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            component_presets: vec!["full".to_owned()],
            ..Default::default()
        }])
        .expect("full 组件组应可构造");
        // full 展开为空集合，等同于不限制组件。
        assert!(selector.includes_package(
            "1.75.0",
            Some("x86_64-unknown-linux-gnu"),
            None,
            "rustc-dev"
        ));
    }

    #[test]
    fn wildcard_allows_every_dimension() {
        assert!(dimension_matches(
            &normalize_values(&[PRESET_WILDCARD.to_owned()]),
            Some("x86_64-unknown-linux-gnu"),
            true
        ));
        assert!(dimension_matches(
            &normalize_values(&[PRESET_WILDCARD.to_owned()]),
            None,
            false
        ));
        assert!(contains_any(
            &normalize_values(&[PRESET_WILDCARD.to_owned()]),
            "some-cache-file"
        ));
    }

    #[test]
    fn all_platform_preset_covers_star_rows() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            platform_presets: vec!["all".to_owned()],
            components: vec!["rust-src".to_owned()],
            ..Default::default()
        }])
        .expect("all 预设应可构造");
        // rust-src 的 host/target 在库中记为 "*"，通配放行后必须命中。
        assert!(selector.includes_package("1.75.0", Some("*"), Some("*"), "rust-src"));
    }

    #[test]
    fn concrete_platform_keeps_star_rows() {
        let selector = RustupVersionChainSelector::of(&[RustupVersionChainSelection {
            version: "1.75.0".to_owned(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            host_triples: vec!["x86_64-unknown-linux-gnu".to_owned()],
            ..Default::default()
        }])
        .expect("具体平台选择应可构造");
        // 具体平台下也要带上 host/target 记为 "*" 的单行制品（rust-src、rust-mingw）。
        assert!(selector.includes_matrix("1.75.0", Some("*"), Some("*"), "rust-src"));
        // 交叉行仍然是 host 维度的真实取值，不属于所选平台，保持不命中。
        assert!(!selector.includes_matrix(
            "1.75.0",
            Some("aarch64-apple-darwin"),
            Some("aarch64-apple-darwin"),
            "rust-std"
        ));
    }

    #[test]
    fn archive_formats_default_to_xz() {
        assert_eq!(
            normalize_archive_formats(&[]).expect("缺省应通过"),
            vec!["xz".to_owned()]
        );
        assert_eq!(
            normalize_archive_formats(&["GZ".to_owned(), "xz".to_owned()]).expect("应通过"),
            vec!["xz".to_owned(), "gz".to_owned()]
        );
        let error = normalize_archive_formats(&["zip".to_owned()]).expect_err("非法格式必须报错");
        assert_eq!(error.code(), ErrorCode::RustupExportArchiveFormatInvalid);
    }

    #[test]
    fn archive_format_matches_file_suffix() {
        let xz = vec!["xz".to_owned()];
        assert!(file_matches_archive_formats(
            "rustc-1.75.0-x86_64.tar.xz",
            &xz
        ));
        assert!(!file_matches_archive_formats(
            "rustc-1.75.0-x86_64.tar.gz",
            &xz
        ));
        assert!(file_matches_archive_formats(
            "rustc-1.75.0-x86_64.tar.gz",
            &["gz".to_owned()]
        ));
    }
}
