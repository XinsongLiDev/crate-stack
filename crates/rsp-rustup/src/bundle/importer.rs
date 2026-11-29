//! rustup 仓库 v2 离线包导入器。
//!
//! 对应 Java 版 `RustupRepositoryV2Importer` 与 `RustupSnapshotImportWriter`：先流式解析
//! tar 包并把 blob 落到最终存储路径（含 SHA-256 与大小校验），再在事务中回填快照、包文件、
//! 矩阵、发布目录与 channel 指针。

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use super::planner::{RustupChannelPointerEntryRecord, RustupReleaseCatalogEntryRecord};
use super::{
    CHANNEL_POINTERS_METADATA_ENTRY, DEFAULT_RUSTUP_REPOSITORY_CODE, DIST_CACHE_METADATA_ENTRY,
    FEATURE_RAW_BLOBS, FEATURE_SINGLE_LAYER_TAR, FEATURE_ZSTD_JSONL, MANIFEST_ENTRY,
    MATRIX_METADATA_ENTRY, MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION, PACKAGE_FILES_METADATA_ENTRY,
    RELEASE_CATALOG_METADATA_ENTRY, REPOSITORY_V2_FORMAT, REPOSITORY_V2_VERSION,
    RustupRepositoryCacheFile, RustupRepositoryImportSelection, RustupRepositoryV2Manifest,
    RustupRepositoryV2MatrixEntryRecord, RustupRepositoryV2MultiVolumeManifest,
    RustupRepositoryV2PackageFileRecord, RustupRepositoryV2SnapshotRecord,
    RustupSnapshotBundleFile, RustupSnapshotBundleMatrixEntry, RustupSnapshotImportResponse,
    SNAPSHOTS_METADATA_ENTRY, UPDATE_CACHE_METADATA_ENTRY, VERSION_CHANNEL, file_digest,
    is_safe_export_file_name, is_safe_relative_path, is_sha256_hex, normalize_storage_path,
    request_path_from_upstream_url, trim_to_none, validate_v2_entry_path,
};
use crate::path::{DIST_CACHE_ROOT, dist_cache_path};
use crate::registry::{
    ARTIFACT_KIND_RUSTUP_FILE, ARTIFACT_SOURCE_SYNC, PARTIAL_FAILURE_MESSAGE, RUSTUP_CONTENT_TYPE,
    SNAPSHOT_STATUS_FAILED,
};
use crate::snapshot_sync::{SNAPSHOT_MODE_METADATA, normalize_hash};
use chrono::{DateTime, FixedOffset, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_infra::db::with_row_lock;
use rsp_infra::entity::{
    artifact, rustup_channel_pointer, rustup_package_file, rustup_release_version, rustup_snapshot,
    rustup_target_matrix,
};
use rsp_infra::storage::{LocalStorage, StoredObject};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    Set, TransactionTrait,
};

/// 包文件状态：已下载。
const PACKAGE_FILE_STATUS_DOWNLOADED: i32 = 3;
/// 包文件状态：待下载。
const PACKAGE_FILE_STATUS_PENDING: i32 = 1;
/// 快照状态：成功。
const SNAPSHOT_STATUS_SUCCESS: i32 = 3;
/// 发布状态：可用。
const RELEASE_STATUS_READY: i32 = 3;

/// 解析阶段产出的导入计划。
#[derive(Debug, Default)]
struct ImportPlan {
    snapshots: Vec<SnapshotPlan>,
    package_files: Vec<PackageFilePlan>,
    matrix: Vec<RustupRepositoryV2MatrixEntryRecord>,
    release_catalog: Vec<RustupReleaseCatalogEntryRecord>,
    channel_pointers: Vec<RustupChannelPointerEntryRecord>,
    manifest: Option<RustupRepositoryV2Manifest>,
    metadata_entries: BTreeSet<String>,
    blob_entries: BTreeSet<String>,
    /// 元数据声明的全部 blob 条目。
    expected_blobs: BTreeSet<String>,
    /// 本次已写入的 blob 总字节数。
    blob_bytes: i64,
    /// 仅元数据的包文件数量。
    metadata_only_count: i64,
}

/// 单个快照的导入计划。
#[derive(Debug, Clone)]
struct SnapshotPlan {
    version: String,
    record: RustupRepositoryV2SnapshotRecord,
    manifest_stored: Option<StoredObject>,
}

/// 单个包文件的导入计划。
#[derive(Debug, Clone)]
struct PackageFilePlan {
    snapshot_version: String,
    file: RustupSnapshotBundleFile,
    blob: Option<StoredObject>,
}

/// 导入统计。
#[derive(Debug, Clone, Default)]
struct ImportStats {
    imported_files: i64,
    reused_files: i64,
    metadata_only_files: i64,
    updated_metadata: i64,
    duplicate_files: i64,
}

impl ImportStats {
    fn skipped(&self) -> i64 {
        self.reused_files + self.metadata_only_files
    }
}

/// blob 期望条目。
#[derive(Debug, Clone)]
enum BlobTarget {
    Manifest {
        version: String,
    },
    Package {
        snapshot_version: String,
        file: Box<RustupSnapshotBundleFile>,
    },
    Cache {
        storage_path: String,
        size_bytes: Option<i64>,
        sha256: Option<String>,
    },
}

/// rustup 仓库 v2 导入服务。
#[derive(Debug, Clone)]
pub struct RustupRepositoryV2Importer {
    db: DatabaseConnection,
    storage: LocalStorage,
}

impl RustupRepositoryV2Importer {
    /// 构造导入服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self { db, storage }
    }

    /// 导入单卷 v2 包。
    pub async fn import_bundle(
        &self,
        path: PathBuf,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        let storage = self.storage.clone();
        let plan = tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&path)?;
            parse_archive(&storage, &mut archive, selection.as_ref(), true)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        self.persist(plan).await
    }

    /// 导入多卷 v2 包。
    pub async fn import_multi_volume(
        &self,
        manifest_path: PathBuf,
        volume_paths: Vec<(String, PathBuf)>,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        if !manifest_path.is_file() {
            return Err(AppError::new(ErrorCode::RustupRepositoryV2ManifestNotFound));
        }
        if volume_paths.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2VolumesEmpty,
                "rustup 仓库多卷导入缺少卷文件",
            ));
        }
        let storage = self.storage.clone();
        let plans = tokio::task::spawn_blocking(move || {
            import_multi_volume_sync(&storage, &manifest_path, &volume_paths, selection.as_ref())
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let mut merged: Vec<RustupSnapshotImportResponse> = Vec::new();
        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        for plan in plans {
            for response in self.persist(plan).await? {
                match index.get(&response.version) {
                    Some(position) => merge_response(&mut merged[*position], &response),
                    None => {
                        index.insert(response.version.clone(), merged.len());
                        merged.push(response);
                    }
                }
            }
        }
        Ok(merged)
    }
}

/// 单卷清单最大字节数。
const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;

fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn open_archive(path: &Path) -> Result<tar::Archive<ReadSeek>, AppError> {
    let file = std::fs::File::open(path).map_err(|error| {
        AppError::new(ErrorCode::RustupRepositoryV2VolumeNotFound).with_source(error)
    })?;
    Ok(tar::Archive::new(ReadSeek { inner: file }))
}

/// 同时实现 `Read` 与 `Seek` 的文件包装，满足 tar 解包要求。
pub struct ReadSeek {
    inner: std::fs::File,
}

impl Read for ReadSeek {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Seek for ReadSeek {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

fn read_limited<R: Read>(reader: &mut R, limit: usize) -> Result<Vec<u8>, AppError> {
    let mut buffer = Vec::new();
    let read = reader
        .take(limit as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if read > limit {
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2FormatInvalid,
            "rustup 仓库 v2 包 manifest.json 超出大小上限",
        ));
    }
    Ok(buffer)
}

fn validate_manifest(manifest: &RustupRepositoryV2Manifest) -> Result<(), AppError> {
    if manifest.format != REPOSITORY_V2_FORMAT || manifest.version != REPOSITORY_V2_VERSION {
        return Err(AppError::new(ErrorCode::RustupRepositoryV2FormatInvalid));
    }
    if manifest.repository_code != DEFAULT_RUSTUP_REPOSITORY_CODE {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryV2RepositoryInvalid,
        ));
    }
    for entry in manifest.metadata.entries() {
        validate_v2_entry_path(entry)?;
    }
    let supported = [
        FEATURE_SINGLE_LAYER_TAR,
        FEATURE_ZSTD_JSONL,
        FEATURE_RAW_BLOBS,
    ];
    for feature in &manifest.required_features {
        if !supported.contains(&feature.as_str()) {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2FeatureUnsupported,
            ));
        }
    }
    Ok(())
}

fn read_jsonl<T: serde::de::DeserializeOwned, R: Read>(reader: R) -> Result<Vec<T>, AppError> {
    let decoder = zstd::Decoder::new(reader).map_err(|error| {
        AppError::new(ErrorCode::RustupRepositoryV2FormatInvalid).with_source(error)
    })?;
    let buffered = BufReader::new(decoder);
    let mut records = Vec::new();
    for line in buffered.lines() {
        let line = line.map_err(io_error)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let record = serde_json::from_str(trimmed).map_err(|error| {
            AppError::new(ErrorCode::RustupRepositoryV2FormatInvalid).with_source(error)
        })?;
        records.push(record);
    }
    Ok(records)
}

fn parse_archive(
    storage: &LocalStorage,
    archive: &mut tar::Archive<ReadSeek>,
    selection: Option<&RustupRepositoryImportSelection>,
    strict: bool,
) -> Result<ImportPlan, AppError> {
    let chain = match selection {
        Some(selection) => super::RustupVersionChainSelector::of(&selection.version_selections)?,
        None => super::RustupVersionChainSelector::default(),
    };
    let mut plan = ImportPlan::default();
    let mut manifest: Option<RustupRepositoryV2Manifest> = None;
    let mut expectations: BTreeMap<String, BlobTarget> = BTreeMap::new();
    let mut seen_entries: HashSet<String> = HashSet::new();
    let mut metadata_seen: HashSet<String> = HashSet::new();
    let mut first = true;
    let entries = archive.entries().map_err(io_error)?;
    for entry in entries {
        let mut entry = entry.map_err(io_error)?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        let path = entry
            .path()
            .map_err(io_error)?
            .to_string_lossy()
            .replace('\\', "/");
        if first {
            if path != MANIFEST_ENTRY {
                return Err(AppError::with_message(
                    ErrorCode::RustupRepositoryV2ManifestMissing,
                    "rustup 仓库 v2 包缺少首个 manifest.json",
                ));
            }
            first = false;
            let bytes = read_limited(&mut entry, MAX_MANIFEST_BYTES)?;
            let parsed: RustupRepositoryV2Manifest =
                serde_json::from_slice(&bytes).map_err(|error| {
                    AppError::new(ErrorCode::RustupRepositoryV2FormatInvalid).with_source(error)
                })?;
            validate_manifest(&parsed)?;
            plan.manifest = Some(parsed.clone());
            manifest = Some(parsed);
            continue;
        }
        validate_v2_entry_path(&path)?;
        if !seen_entries.insert(path.clone()) {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2EntryDuplicate,
                format!("rustup 仓库 v2 包存在重复条目: {path}"),
            ));
        }
        let is_metadata = manifest
            .as_ref()
            .is_some_and(|item| item.metadata.entries().contains(&path.as_str()));
        if is_metadata {
            collect_metadata(&mut plan, &mut expectations, &path, &mut entry, &chain)?;
            plan.metadata_entries.insert(path.clone());
            metadata_seen.insert(path);
            continue;
        }
        if let Some(target) = expectations.remove(&path) {
            let stored = import_blob(storage, target, &mut entry, &mut plan)?;
            plan.blob_bytes = super::saturated_add(plan.blob_bytes, stored.size as i64);
            plan.blob_entries.insert(path);
            continue;
        }
        if path.starts_with("blobs/") {
            if metadata_seen.len() < 7 {
                return Err(AppError::with_message(
                    ErrorCode::RustupRepositoryV2MetadataMissing,
                    "rustup 仓库 v2 分卷必须先携带完整元数据，再携带 blob",
                ));
            }
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2BlobUndeclared,
                format!("rustup 仓库 v2 包存在未声明的 blob 条目: {path}"),
            ));
        }
    }
    if manifest.is_none() {
        return Err(AppError::new(ErrorCode::RustupRepositoryV2ManifestMissing));
    }
    if strict && !expectations.is_empty() {
        let missing: Vec<String> = expectations.keys().cloned().collect();
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2BlobMissing,
            format!("rustup 仓库 v2 包缺少 blob 条目: {}", missing.join(", ")),
        ));
    }
    Ok(plan)
}

fn collect_metadata<R: Read>(
    plan: &mut ImportPlan,
    expectations: &mut BTreeMap<String, BlobTarget>,
    path: &str,
    reader: &mut R,
    chain: &super::RustupVersionChainSelector,
) -> Result<(), AppError> {
    match path {
        SNAPSHOTS_METADATA_ENTRY => {
            let records: Vec<RustupRepositoryV2SnapshotRecord> = read_jsonl(reader)?;
            for record in records {
                if record.version.trim().is_empty() || record.snapshot.version != record.version {
                    return Err(AppError::new(ErrorCode::RustupRepositoryV2SnapshotInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    continue;
                }
                if let Some(entry) = record.snapshot.manifest_entry.as_deref()
                    && !entry.trim().is_empty()
                {
                    {
                        validate_v2_entry_path(entry)?;
                        if expectations.contains_key(entry) {
                            return Err(AppError::with_message(
                                ErrorCode::RustupRepositoryV2BlobDuplicate,
                                format!("rustup 仓库 v2 元数据存在重复 blob 路径: {entry}"),
                            ));
                        }
                        plan.expected_blobs.insert(entry.to_owned());
                        expectations.insert(
                            entry.to_owned(),
                            BlobTarget::Manifest {
                                version: record.version.clone(),
                            },
                        );
                        plan.snapshots.push(SnapshotPlan {
                            version: record.version.clone(),
                            record,
                            manifest_stored: None,
                        });
                        continue;
                    }
                }
                plan.snapshots.push(SnapshotPlan {
                    version: record.version.clone(),
                    record,
                    manifest_stored: None,
                });
            }
        }
        PACKAGE_FILES_METADATA_ENTRY => {
            let records: Vec<RustupRepositoryV2PackageFileRecord> = read_jsonl(reader)?;
            for record in records {
                if record.file.upstream_url.trim().is_empty() {
                    return Err(AppError::new(ErrorCode::RustupRepositoryV2FileInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.snapshot_version) {
                    continue;
                }
                if !chain.includes_package(
                    &record.snapshot_version,
                    record.file.host_triple.as_deref(),
                    record.file.target_triple.as_deref(),
                    &record.file.package_name,
                ) {
                    continue;
                }
                if let Some(sha256) = record.file.sha256.as_deref()
                    && !sha256.trim().is_empty()
                    && !is_sha256_hex(sha256.trim())
                {
                    return Err(AppError::new(ErrorCode::RustupRepositoryV2FileInvalid));
                }
                match record.file.path.as_deref().map(str::trim) {
                    Some(entry) if !entry.is_empty() => {
                        validate_v2_entry_path(entry)?;
                        if expectations.contains_key(entry) {
                            return Err(AppError::with_message(
                                ErrorCode::RustupRepositoryV2BlobDuplicate,
                                format!("rustup 仓库 v2 元数据存在重复 blob 路径: {entry}"),
                            ));
                        }
                        plan.expected_blobs.insert(entry.to_owned());
                        expectations.insert(
                            entry.to_owned(),
                            BlobTarget::Package {
                                snapshot_version: record.snapshot_version.clone(),
                                file: Box::new(record.file.clone()),
                            },
                        );
                    }
                    _ => {
                        plan.metadata_only_count += 1;
                    }
                }
                plan.package_files.push(PackageFilePlan {
                    snapshot_version: record.snapshot_version,
                    file: record.file,
                    blob: None,
                });
            }
        }
        MATRIX_METADATA_ENTRY => {
            let records: Vec<RustupRepositoryV2MatrixEntryRecord> = read_jsonl(reader)?;
            for record in records {
                if record.entry.host_triple.trim().is_empty()
                    || record.entry.target_triple.trim().is_empty()
                    || record.entry.component_name.trim().is_empty()
                {
                    return Err(AppError::new(ErrorCode::RustupRepositoryV2MatrixInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.snapshot_version) {
                    continue;
                }
                if !chain.includes_matrix(
                    &record.snapshot_version,
                    Some(record.entry.host_triple.as_str()),
                    Some(record.entry.target_triple.as_str()),
                    &record.entry.component_name,
                ) {
                    continue;
                }
                plan.matrix.push(record);
            }
        }
        RELEASE_CATALOG_METADATA_ENTRY => {
            let records: Vec<RustupReleaseCatalogEntryRecord> = read_jsonl(reader)?;
            for record in records {
                if record.version.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::RustupRepositoryReleaseCatalogInvalid,
                    ));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    continue;
                }
                plan.release_catalog.push(record);
            }
        }
        CHANNEL_POINTERS_METADATA_ENTRY => {
            let records: Vec<RustupChannelPointerEntryRecord> = read_jsonl(reader)?;
            for record in records {
                if record.channel.trim().is_empty() || record.version.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::RustupRepositoryChannelPointerInvalid,
                    ));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    continue;
                }
                plan.channel_pointers.push(record);
            }
        }
        DIST_CACHE_METADATA_ENTRY | UPDATE_CACHE_METADATA_ENTRY => {
            let records: Vec<RustupRepositoryCacheFile> = read_jsonl(reader)?;
            let required_root = if path == DIST_CACHE_METADATA_ENTRY {
                DIST_CACHE_ROOT
            } else {
                "rustup/update-cache"
            };
            for record in records {
                validate_cache_file(&record, required_root)?;
                if !is_cache_file_selected(&record, chain) {
                    continue;
                }
                if expectations.contains_key(&record.path) {
                    return Err(AppError::with_message(
                        ErrorCode::RustupRepositoryV2BlobDuplicate,
                        format!("rustup 仓库 v2 元数据存在重复 blob 路径: {}", record.path),
                    ));
                }
                plan.expected_blobs.insert(record.path.clone());
                expectations.insert(
                    record.path.clone(),
                    BlobTarget::Cache {
                        storage_path: record.storage_path.clone(),
                        size_bytes: record.size_bytes,
                        sha256: record.sha256.clone(),
                    },
                );
            }
        }
        _ => {
            return Err(AppError::new(ErrorCode::RustupRepositoryV2EntryUnexpected));
        }
    }
    Ok(())
}

fn validate_cache_file(
    file: &RustupRepositoryCacheFile,
    required_root: &str,
) -> Result<(), AppError> {
    if !is_safe_relative_path(&file.path) || !is_safe_relative_path(&file.storage_path) {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryCacheManifestInvalid,
        ));
    }
    if let Some(sha256) = file.sha256.as_deref()
        && !is_sha256_hex(sha256.trim())
    {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryCacheManifestInvalid,
        ));
    }
    if file.size_bytes.is_some_and(|size| size < 0) {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryCacheManifestInvalid,
        ));
    }
    let normalized = normalize_storage_path(Path::new(&file.storage_path));
    if !normalized.starts_with(required_root) {
        return Err(AppError::new(ErrorCode::RustupRepositoryCachePathInvalid));
    }
    Ok(())
}

fn is_cache_file_selected(
    file: &RustupRepositoryCacheFile,
    chain: &super::RustupVersionChainSelector,
) -> bool {
    if !chain.has_selections() {
        return true;
    }
    let prefix = format!("{DIST_CACHE_ROOT}/dist/");
    let Some(remainder) = file.storage_path.strip_prefix(&prefix) else {
        return true;
    };
    let Some((release_directory, rest)) = remainder.split_once('/') else {
        return true;
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest);
    chain.selected_versions().iter().any(|version| {
        chain.includes_cache_file_name(version, file_name) && !release_directory.is_empty()
    })
}

fn manifest_storage_path(version: &str) -> String {
    format!(
        "{DIST_CACHE_ROOT}/{}",
        dist_cache_path(&format!("channel-rust-{version}.toml"))
    )
}

fn package_storage_path(upstream_url: &str) -> String {
    format!(
        "{DIST_CACHE_ROOT}/{}",
        dist_cache_path(&request_path_from_upstream_url(upstream_url))
    )
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 仓库 v2 导入写库失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(err) => map_db_error(err),
        sea_orm::TransactionError::Transaction(err) => err,
    }
}

/// 把绝对存储路径转成入库用的相对路径（正斜杠）。
fn storage_relative_path(absolute: &Path, storage: &LocalStorage) -> String {
    match absolute.strip_prefix(storage.root()) {
        Ok(relative) => normalize_storage_path(relative),
        Err(_) => normalize_storage_path(absolute),
    }
}

/// 判断是否为 `stable-2024-01-01` 形式的带日期 channel。
fn is_dated_channel(value: &str) -> bool {
    crate::path::parse_identity(value).is_some_and(|identity| identity.is_dated())
}

/// 计算快照的版本键：带日期的请求版本优先，否则用解析后的版本。
fn snapshot_identity(requested: Option<&str>, resolved: &str) -> String {
    match requested {
        Some(requested) if is_dated_channel(&crate::path::normalize_identity(requested)) => {
            crate::path::normalize_identity(requested)
        }
        _ => crate::path::normalize_identity(resolved),
    }
}

async fn find_snapshot_by_version_key<C>(
    txn: &C,
    version_key: &str,
    version: &str,
) -> Result<Option<rustup_snapshot::Model>, AppError>
where
    C: sea_orm::ConnectionTrait,
{
    let by_key = rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::VersionKey.eq(version_key))
        .one(txn)
        .await
        .map_err(map_db_error)?;
    if by_key.is_some() || is_dated_channel(version_key) {
        return Ok(by_key);
    }
    rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::Version.eq(version))
        .one(txn)
        .await
        .map_err(map_db_error)
}

/// 已下载且内容一致的文件可复用，避免重复写盘。
fn is_reusable_downloaded_file(
    existing: &rustup_package_file::Model,
    file: &RustupSnapshotBundleFile,
    storage: &LocalStorage,
) -> bool {
    if existing.status != PACKAGE_FILE_STATUS_DOWNLOADED {
        return false;
    }
    let Some(storage_path) = existing.storage_path.as_deref().map(str::trim) else {
        return false;
    };
    if storage_path.is_empty() {
        return false;
    }
    let bundle_sha = match normalize_hash(file.sha256.as_deref()) {
        Some(value) => value,
        None => return false,
    };
    if normalize_hash(existing.sha256.as_deref()).as_deref() != Some(bundle_sha.as_str()) {
        return false;
    }
    let absolute = match storage.resolve(Path::new(storage_path)) {
        Ok(path) => path,
        Err(_) => return false,
    };
    if !absolute.is_file() {
        return false;
    }
    if let Some(expected) = file.size_bytes.filter(|size| *size > 0) {
        match std::fs::metadata(&absolute) {
            Ok(metadata) if metadata.len() as i64 == expected => {}
            _ => return false,
        }
    }
    match crate::digest::sha256_file(&absolute) {
        Ok(actual) => actual == bundle_sha,
        Err(_) => false,
    }
}

/// 生成包文件写入用的 ActiveModel。
fn package_file_active(
    existing: Option<&rustup_package_file::Model>,
    file: &RustupSnapshotBundleFile,
    stored: Option<&StoredObject>,
    storage: &LocalStorage,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> rustup_package_file::ActiveModel {
    let mut active = match existing {
        Some(model) => {
            let mut active: rustup_package_file::ActiveModel = model.clone().into();
            active.updated_at = Set(now);
            active
        }
        None => rustup_package_file::ActiveModel {
            created_at: Set(now),
            updated_at: Set(now),
            retry_count: Set(0),
            ..Default::default()
        },
    };
    active.package_name = Set(file.package_name.clone());
    active.component_kind = Set(file.component_kind.clone());
    active.host_triple = Set(file.host_triple.clone());
    active.target_triple = Set(file.target_triple.clone());
    active.file_name = Set(file.file_name.clone());
    active.upstream_url = Set(file.upstream_url.clone());
    active.available = Set(file.available.unwrap_or(false));
    active.error_message = Set(None);
    match stored {
        Some(object) => {
            active.storage_path = Set(Some(storage_relative_path(&object.relative_path, storage)));
            active.size_bytes = Set(object.size as i64);
            active.sha256 = Set(Some(object.sha256.to_ascii_lowercase()));
            active.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
        }
        None => {
            if let Some(sha256) = normalize_hash(file.sha256.as_deref()) {
                active.sha256 = Set(Some(sha256));
            }
            if let Some(size) = file.size_bytes.filter(|size| *size > 0) {
                active.size_bytes = Set(size);
            }
            let already_downloaded =
                existing.is_some_and(|model| model.status == PACKAGE_FILE_STATUS_DOWNLOADED);
            active.status = Set(if already_downloaded {
                PACKAGE_FILE_STATUS_DOWNLOADED
            } else {
                PACKAGE_FILE_STATUS_PENDING
            });
        }
    }
    active
}

fn import_blob<R: Read>(
    storage: &LocalStorage,
    target: BlobTarget,
    reader: &mut R,
    plan: &mut ImportPlan,
) -> Result<StoredObject, AppError> {
    let stored = match target {
        BlobTarget::Manifest { version } => {
            let relative = manifest_storage_path(&version);
            let stored = storage.save_verified(Path::new(&relative), reader, None, None)?;
            if let Some(snapshot) = plan
                .snapshots
                .iter_mut()
                .find(|item| item.version == version)
            {
                snapshot.manifest_stored = Some(stored.clone());
            }
            stored
        }
        BlobTarget::Package {
            snapshot_version,
            file,
        } => {
            let relative = package_storage_path(&file.upstream_url);
            let stored = storage.save_verified(Path::new(&relative), reader, None, None)?;
            if let Some(expected) = normalize_hash(file.sha256.as_deref())
                && expected != stored.sha256
            {
                return Err(AppError::with_message(
                    ErrorCode::RustupBundleSha256Mismatch,
                    format!("rustup 导入文件摘要不一致: {}", file.file_name),
                ));
            }
            match plan.package_files.iter_mut().find(|item| {
                item.snapshot_version == snapshot_version && item.file.path == file.path
            }) {
                Some(item) => item.blob = Some(stored.clone()),
                None => plan.package_files.push(PackageFilePlan {
                    snapshot_version,
                    file: *file,
                    blob: Some(stored.clone()),
                }),
            }
            stored
        }
        BlobTarget::Cache {
            storage_path,
            size_bytes,
            sha256,
        } => {
            let stored = storage.save_verified(Path::new(&storage_path), reader, None, None)?;
            if let Some(expected) = normalize_hash(sha256.as_deref())
                && expected != stored.sha256
            {
                return Err(AppError::with_message(
                    ErrorCode::RustupRepositoryCacheSha256Mismatch,
                    format!("rustup 缓存文件摘要不一致: {storage_path}"),
                ));
            }
            if let Some(expected) = size_bytes.filter(|size| *size >= 0)
                && expected as u64 != stored.size
            {
                return Err(AppError::with_message(
                    ErrorCode::RustupRepositoryCacheSizeMismatch,
                    format!("rustup 缓存文件大小不一致: {storage_path}"),
                ));
            }
            stored
        }
    };
    Ok(stored)
}

impl RustupRepositoryV2Importer {
    /// 在事务中回填快照、包文件、矩阵、发布目录与 channel 指针。
    async fn persist(
        &self,
        plan: ImportPlan,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        let storage = self.storage.clone();
        self.db
            .transaction::<_, Vec<RustupSnapshotImportResponse>, AppError>(move |txn| {
                let storage = storage.clone();
                Box::pin(async move { persist_in_transaction(txn, &storage, plan).await })
            })
            .await
            .map_err(map_txn_error)
    }
}

async fn persist_in_transaction<C: ConnectionTrait>(
    txn: &C,
    storage: &LocalStorage,
    plan: ImportPlan,
) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
    let now = Utc::now().fixed_offset();
    let mut order: Vec<String> = Vec::new();
    let mut snapshot_ids: BTreeMap<String, i64> = BTreeMap::new();
    for snapshot in &plan.snapshots {
        let id = upsert_bundle_snapshot(txn, storage, snapshot, now).await?;
        if snapshot_ids.insert(snapshot.version.clone(), id).is_none() {
            order.push(snapshot.version.clone());
        }
    }
    let mut stats: BTreeMap<String, ImportStats> = BTreeMap::new();
    for item in &plan.package_files {
        let Some(&snapshot_id) = snapshot_ids.get(&item.snapshot_version) else {
            continue;
        };
        let entry = stats.entry(item.snapshot_version.clone()).or_default();
        upsert_bundle_package_file(
            txn,
            storage,
            snapshot_id,
            &item.snapshot_version,
            &item.file,
            item.blob.as_ref(),
            entry,
            now,
        )
        .await?;
    }
    for record in &plan.matrix {
        let Some(&snapshot_id) = snapshot_ids.get(&record.snapshot_version) else {
            continue;
        };
        let entry = stats.entry(record.snapshot_version.clone()).or_default();
        upsert_bundle_matrix_entry(txn, snapshot_id, &record.entry, entry, now).await?;
    }
    upsert_release_catalog(txn, &plan.release_catalog, now).await?;
    upsert_channel_pointers(txn, &plan.channel_pointers, now).await?;
    let mut responses = Vec::new();
    for version in &order {
        let Some(&snapshot_id) = snapshot_ids.get(version) else {
            continue;
        };
        let refreshed = refresh_snapshot_counters_in_txn(txn, snapshot_id, now).await?;
        let item = stats.get(version).cloned().unwrap_or_default();
        responses.push(RustupSnapshotImportResponse {
            snapshot_id: refreshed.id,
            version: refreshed.version,
            imported_files: item.imported_files,
            skipped_files: item.skipped(),
            reused_files: item.reused_files,
            metadata_only_files: item.metadata_only_files,
            updated_metadata: item.updated_metadata,
            duplicate_files: item.duplicate_files,
        });
    }
    Ok(responses)
}

/// 新建或更新快照行，返回快照主键。
async fn upsert_bundle_snapshot<C: ConnectionTrait>(
    txn: &C,
    storage: &LocalStorage,
    snapshot: &SnapshotPlan,
    now: DateTime<FixedOffset>,
) -> Result<i64, AppError> {
    let record = &snapshot.record.snapshot;
    if record.version.trim().is_empty() {
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2SnapshotInvalid,
            "rustup 仓库 v2 快照元数据不合法",
        ));
    }
    let version_key = snapshot_identity(record.requested_version.as_deref(), &record.version);
    let existing = find_snapshot_by_version_key(txn, &version_key, &record.version).await?;
    let mut active: rustup_snapshot::ActiveModel = match &existing {
        Some(model) => {
            let mut active: rustup_snapshot::ActiveModel = model.clone().into();
            active.updated_at = Set(now);
            active
        }
        None => rustup_snapshot::ActiveModel {
            created_at: Set(now),
            updated_at: Set(now),
            total_files: Set(0),
            downloaded_files: Set(0),
            failed_files: Set(0),
            total_bytes: Set(0),
            downloaded_bytes: Set(0),
            ..Default::default()
        },
    };
    active.requested_version = Set(record.requested_version.clone());
    active.version = Set(record.version.clone());
    active.version_key = Set(Some(version_key));
    active.channel = Set(record
        .channel
        .clone()
        .unwrap_or_else(|| VERSION_CHANNEL.to_owned()));
    active.release_date = Set(record.release_date.clone());
    active.sync_mode = Set(record.sync_mode.unwrap_or(SNAPSHOT_MODE_METADATA));
    active.status = Set(SNAPSHOT_STATUS_SUCCESS);
    active.release_status = Set(Some(record.release_status.unwrap_or(RELEASE_STATUS_READY)));
    active.promoted_channel = Set(record.promoted_channel.clone());
    active.error_message = Set(None);
    if let Some(stored) = &snapshot.manifest_stored {
        active.manifest_path = Set(Some(storage_relative_path(&stored.relative_path, storage)));
    }
    match existing {
        Some(model) => {
            active.update(txn).await.map_err(map_db_error)?;
            Ok(model.id)
        }
        None => {
            let inserted = active.insert(txn).await.map_err(map_db_error)?;
            Ok(inserted.id)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn upsert_bundle_package_file<C: ConnectionTrait>(
    txn: &C,
    storage: &LocalStorage,
    snapshot_id: i64,
    snapshot_version: &str,
    file: &RustupSnapshotBundleFile,
    blob: Option<&StoredObject>,
    stats: &mut ImportStats,
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    let existing = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::UpstreamUrl.eq(file.upstream_url.as_str()))
        .one(txn)
        .await
        .map_err(map_db_error)?;
    if let Some(model) = &existing {
        let bundle_sha = normalize_hash(file.sha256.as_deref());
        let existing_sha = normalize_hash(model.sha256.as_deref());
        if let (Some(bundle), Some(current)) = (bundle_sha.as_deref(), existing_sha.as_deref())
            && bundle != current
        {
            stats.duplicate_files += 1;
            tracing::warn!(
                snapshot_id,
                upstream_url = %file.upstream_url,
                "rustup 导入跳过内容冲突文件"
            );
            return Ok(());
        }
        if is_reusable_downloaded_file(model, file, storage) {
            let mut active = package_file_active(Some(model), file, None, storage, now);
            active.snapshot_id = Set(snapshot_id);
            active.update(txn).await.map_err(map_db_error)?;
            stats.reused_files += 1;
            stats.updated_metadata += 1;
            return Ok(());
        }
    }
    match blob {
        Some(stored) => {
            let mut active =
                package_file_active(existing.as_ref(), file, Some(stored), storage, now);
            active.snapshot_id = Set(snapshot_id);
            match &existing {
                Some(_) => {
                    active.update(txn).await.map_err(map_db_error)?;
                    stats.updated_metadata += 1;
                }
                None => {
                    active.insert(txn).await.map_err(map_db_error)?;
                }
            }
            register_imported_artifact(
                txn,
                storage,
                Some(file.package_name.as_str()),
                Some(snapshot_version),
                &file.file_name,
                stored,
                now,
            )
            .await?;
            stats.imported_files += 1;
        }
        None => {
            let mut active = package_file_active(existing.as_ref(), file, None, storage, now);
            active.snapshot_id = Set(snapshot_id);
            match &existing {
                Some(_) => {
                    active.update(txn).await.map_err(map_db_error)?;
                }
                None => {
                    active.insert(txn).await.map_err(map_db_error)?;
                }
            }
            let downloaded = existing
                .as_ref()
                .is_some_and(|model| model.status == PACKAGE_FILE_STATUS_DOWNLOADED);
            if downloaded {
                stats.reused_files += 1;
            } else {
                stats.metadata_only_files += 1;
            }
            stats.updated_metadata += 1;
        }
    }
    Ok(())
}

/// 在调用方事务内登记 rustup 制品。
async fn register_imported_artifact<C: ConnectionTrait>(
    txn: &C,
    storage: &LocalStorage,
    package_name: Option<&str>,
    package_version: Option<&str>,
    file_name: &str,
    stored: &StoredObject,
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    let sha256 = stored.sha256.trim().to_ascii_lowercase();
    if sha256.is_empty() {
        return Ok(());
    }
    let existing = artifact::Entity::find()
        .filter(artifact::Column::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
        .filter(artifact::Column::Sha256.eq(sha256.as_str()))
        .one(txn)
        .await
        .map_err(map_db_error)?;
    if existing.is_some() {
        return Ok(());
    }
    let active = artifact::ActiveModel {
        kind: Set(ARTIFACT_KIND_RUSTUP_FILE),
        source: Set(ARTIFACT_SOURCE_SYNC),
        package_name: Set(package_name.map(str::to_owned)),
        package_version: Set(package_version.map(str::to_owned)),
        file_name: Set(file_name.to_owned()),
        storage_path: Set(storage_relative_path(&stored.relative_path, storage)),
        size_bytes: Set(stored.size as i64),
        sha256: Set(sha256),
        content_type: Set(Some(RUSTUP_CONTENT_TYPE.to_owned())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(txn).await.map_err(map_db_error)?;
    Ok(())
}

async fn upsert_bundle_matrix_entry<C: ConnectionTrait>(
    txn: &C,
    snapshot_id: i64,
    entry: &RustupSnapshotBundleMatrixEntry,
    stats: &mut ImportStats,
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    let existing = rustup_target_matrix::Entity::find()
        .filter(rustup_target_matrix::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_target_matrix::Column::HostTriple.eq(entry.host_triple.as_str()))
        .filter(rustup_target_matrix::Column::TargetTriple.eq(entry.target_triple.as_str()))
        .filter(rustup_target_matrix::Column::ComponentName.eq(entry.component_name.as_str()))
        .one(txn)
        .await
        .map_err(map_db_error)?;
    match existing {
        Some(model) => {
            let mut active: rustup_target_matrix::ActiveModel = model.into();
            active.component_kind = Set(entry.component_kind.clone());
            active.available = Set(entry.available.unwrap_or(false));
            active.updated_at = Set(now);
            active.update(txn).await.map_err(map_db_error)?;
            stats.updated_metadata += 1;
        }
        None => {
            let active = rustup_target_matrix::ActiveModel {
                snapshot_id: Set(snapshot_id),
                host_triple: Set(entry.host_triple.clone()),
                target_triple: Set(entry.target_triple.clone()),
                component_name: Set(entry.component_name.clone()),
                component_kind: Set(entry.component_kind.clone()),
                available: Set(entry.available.unwrap_or(false)),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            };
            active.insert(txn).await.map_err(map_db_error)?;
        }
    }
    Ok(())
}

async fn upsert_release_catalog<C: ConnectionTrait>(
    txn: &C,
    entries: &[RustupReleaseCatalogEntryRecord],
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    for entry in entries {
        let version = entry.version.trim();
        if version.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryReleaseCatalogInvalid,
                "rustup 仓库发布目录条目不合法",
            ));
        }
        let existing = rustup_release_version::Entity::find()
            .filter(rustup_release_version::Column::Version.eq(version))
            .one(txn)
            .await
            .map_err(map_db_error)?;
        let imported_manifest = rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::Version.eq(version))
            .one(txn)
            .await
            .map_err(map_db_error)?
            .and_then(|model| model.manifest_path)
            .and_then(|value| trim_to_none(Some(value.as_str())));
        let manifest_path = imported_manifest
            .or_else(|| trim_to_none(Some(entry.manifest_path.as_str())))
            .unwrap_or_else(|| format!("channel-rust-{version}.toml"));
        let channel = trim_to_none(Some(entry.channel.as_str()))
            .unwrap_or_else(|| VERSION_CHANNEL.to_owned());
        let source =
            trim_to_none(Some(entry.source.as_str())).unwrap_or_else(|| "import".to_owned());
        match existing {
            Some(model) => {
                let mut active: rustup_release_version::ActiveModel = model.into();
                active.channel = Set(channel);
                active.release_date = Set(entry.release_date.clone());
                active.announcement_url = Set(entry.announcement_url.clone());
                active.manifest_path = Set(manifest_path);
                active.available = Set(entry.available);
                active.source = Set(source);
                active.updated_at = Set(now);
                active.update(txn).await.map_err(map_db_error)?;
            }
            None => {
                let active = rustup_release_version::ActiveModel {
                    version: Set(version.to_owned()),
                    channel: Set(channel),
                    release_date: Set(entry.release_date.clone()),
                    announcement_url: Set(entry.announcement_url.clone()),
                    manifest_path: Set(manifest_path),
                    available: Set(entry.available),
                    source: Set(source),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                active.insert(txn).await.map_err(map_db_error)?;
            }
        }
    }
    Ok(())
}

async fn upsert_channel_pointers<C: ConnectionTrait>(
    txn: &C,
    entries: &[RustupChannelPointerEntryRecord],
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    for entry in entries {
        if entry.channel.trim().is_empty() || entry.version.trim().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryChannelPointerInvalid,
                "rustup 仓库 channel 指针条目不合法",
            ));
        }
        let snapshot = rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::Version.eq(entry.version.trim()))
            .one(txn)
            .await
            .map_err(map_db_error)?;
        let Some(snapshot) = snapshot else {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryChannelPointerSnapshotMissing,
                "rustup 仓库 channel 指针缺少对应快照",
            ));
        };
        let channel = normalize_supported_channel(&entry.channel)?;
        let existing = rustup_channel_pointer::Entity::find()
            .filter(rustup_channel_pointer::Column::Channel.eq(channel.as_str()))
            .one(txn)
            .await
            .map_err(map_db_error)?;
        match existing {
            Some(model) => {
                let mut active: rustup_channel_pointer::ActiveModel = model.into();
                active.channel = Set(channel);
                active.version = Set(snapshot.version.clone());
                active.snapshot_id = Set(snapshot.id);
                active.status = Set(entry.status);
                active.manifest_path = Set(snapshot.manifest_path.clone());
                active.description = Set(entry.description.clone());
                active.updated_at = Set(now);
                active.update(txn).await.map_err(map_db_error)?;
            }
            None => {
                let active = rustup_channel_pointer::ActiveModel {
                    channel: Set(channel),
                    version: Set(snapshot.version.clone()),
                    snapshot_id: Set(snapshot.id),
                    status: Set(entry.status),
                    manifest_path: Set(snapshot.manifest_path.clone()),
                    description: Set(entry.description.clone()),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                active.insert(txn).await.map_err(map_db_error)?;
            }
        }
    }
    Ok(())
}

/// 只允许 stable、beta、nightly。
fn normalize_supported_channel(value: &str) -> Result<String, AppError> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::RustupChannelInvalid,
            "rustup channel 不能为空",
        ));
    }
    if !crate::channel_service::SUPPORTED_CHANNELS.contains(&normalized.as_str()) {
        return Err(AppError::with_message(
            ErrorCode::RustupChannelInvalid,
            "仅支持 stable、beta、nightly channel",
        ));
    }
    Ok(normalized)
}

/// 在调用方事务内刷新快照计数（只统计 available=true 的包文件）。
async fn refresh_snapshot_counters_in_txn<C: ConnectionTrait>(
    txn: &C,
    snapshot_id: i64,
    now: DateTime<FixedOffset>,
) -> Result<rustup_snapshot::Model, AppError> {
    let snapshot = with_row_lock(
        rustup_snapshot::Entity::find_by_id(snapshot_id),
        txn.get_database_backend(),
    )
    .one(txn)
    .await
    .map_err(map_db_error)?
    .ok_or_else(|| AppError::new(ErrorCode::RustupSnapshotNotFound))?;
    let files = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::Available.eq(true))
        .all(txn)
        .await
        .map_err(map_db_error)?;
    let mut total_files = 0_i64;
    let mut downloaded_files = 0_i64;
    let mut failed_files = 0_i64;
    let mut total_bytes = 0_i64;
    let mut downloaded_bytes = 0_i64;
    for file in &files {
        total_files += 1;
        total_bytes = super::saturated_add(total_bytes, file.size_bytes);
        if file.status == PACKAGE_FILE_STATUS_DOWNLOADED {
            downloaded_files += 1;
            downloaded_bytes = super::saturated_add(downloaded_bytes, file.size_bytes);
        } else if file.status == SNAPSHOT_STATUS_FAILED {
            failed_files += 1;
        }
    }
    let status = if failed_files > 0 {
        SNAPSHOT_STATUS_FAILED
    } else {
        SNAPSHOT_STATUS_SUCCESS
    };
    let error_message = if failed_files > 0 {
        Some(PARTIAL_FAILURE_MESSAGE.to_owned())
    } else {
        None
    };
    let release_status = if failed_files == 0 && downloaded_files > 0 {
        Some(RELEASE_STATUS_READY)
    } else {
        snapshot.release_status
    };
    let mut active: rustup_snapshot::ActiveModel = snapshot.into();
    active.total_files = Set(total_files);
    active.downloaded_files = Set(downloaded_files);
    active.failed_files = Set(failed_files);
    active.total_bytes = Set(total_bytes);
    active.downloaded_bytes = Set(downloaded_bytes);
    active.status = Set(status);
    active.error_message = Set(error_message);
    active.release_status = Set(release_status);
    active.updated_at = Set(now);
    active.update(txn).await.map_err(map_db_error)
}

fn merge_response(left: &mut RustupSnapshotImportResponse, right: &RustupSnapshotImportResponse) {
    if right.snapshot_id != 0 {
        left.snapshot_id = right.snapshot_id;
    }
    left.imported_files += right.imported_files;
    left.skipped_files += right.skipped_files;
    left.reused_files += right.reused_files;
    left.metadata_only_files += right.metadata_only_files;
    left.updated_metadata += right.updated_metadata;
    left.duplicate_files += right.duplicate_files;
}

fn validate_multi_volume_manifest(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
) -> Result<(), AppError> {
    if manifest.format != MULTIVOLUME_FORMAT || manifest.version != MULTIVOLUME_VERSION {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryV2MultivolumeFormatInvalid,
        ));
    }
    if manifest.total_volumes <= 0 || manifest.max_volume_size_bytes <= 0 {
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2MultivolumeInvalid,
            "rustup 仓库多卷 manifest 取值不合法",
        ));
    }
    if manifest.volumes.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2MultivolumeInvalid,
            "rustup 仓库多卷 manifest 缺少卷列表",
        ));
    }
    if manifest.total_volumes != manifest.volumes.len() as i32 {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryV2MultivolumeVolumeCountInvalid,
        ));
    }
    let mut indexes = BTreeSet::new();
    let mut names = BTreeSet::new();
    for volume in &manifest.volumes {
        if volume.volume_index < 0
            || volume.volume_index >= manifest.total_volumes
            || volume.file_name.trim().is_empty()
            || volume.size_bytes <= 0
            || volume.sha256.trim().is_empty()
        {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2MultivolumeInvalid,
                "rustup 仓库多卷 manifest 条目不合法",
            ));
        }
        if !is_safe_export_file_name(&volume.file_name)
            || !indexes.insert(volume.volume_index)
            || !names.insert(volume.file_name.clone())
        {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2MultivolumeInvalid,
                "rustup 仓库多卷 manifest 存在重复或不安全文件名",
            ));
        }
    }
    Ok(())
}

fn validate_multi_volume_plans(plans: &[ImportPlan]) -> Result<(), AppError> {
    let Some(first) = plans.first() else {
        return Ok(());
    };
    let expected = first.expected_blobs.clone();
    if let Some(manifest) = first.manifest.as_ref()
        && manifest.counts.blob_files != expected.len() as i64
    {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryV2BlobCountMismatch,
        ));
    }
    let mut observed: BTreeSet<String> = BTreeSet::new();
    let mut observed_bytes = 0_i64;
    for (position, plan) in plans.iter().enumerate() {
        if position > 0
            && (plan.manifest != first.manifest
                || plan.metadata_entries != first.metadata_entries
                || plan.expected_blobs != expected)
        {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2VolumeMetadataMismatch,
            ));
        }
        for entry in &plan.blob_entries {
            if !observed.insert(entry.clone()) {
                return Err(AppError::with_message(
                    ErrorCode::RustupRepositoryV2BlobDuplicate,
                    format!("rustup 仓库多卷重复包含 blob: {entry}"),
                ));
            }
        }
        observed_bytes = super::saturated_add(observed_bytes, plan.blob_bytes);
    }
    if observed != expected {
        let missing: Vec<String> = expected.difference(&observed).cloned().collect();
        return Err(AppError::with_message(
            ErrorCode::RustupRepositoryV2BlobMissing,
            format!("rustup 仓库多卷缺少 blob 条目: {}", missing.join(", ")),
        ));
    }
    if let Some(manifest) = first.manifest.as_ref()
        && manifest.counts.blob_bytes != observed_bytes
    {
        return Err(AppError::new(ErrorCode::RustupRepositoryV2CountMismatch));
    }
    Ok(())
}

fn import_multi_volume_sync(
    storage: &LocalStorage,
    manifest_path: &Path,
    volume_paths: &[(String, PathBuf)],
    selection: Option<&RustupRepositoryImportSelection>,
) -> Result<Vec<ImportPlan>, AppError> {
    let bytes = std::fs::read(manifest_path).map_err(io_error)?;
    let manifest: RustupRepositoryV2MultiVolumeManifest =
        serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(ErrorCode::RustupRepositoryV2MultivolumeFormatInvalid).with_source(error)
        })?;
    validate_multi_volume_manifest(&manifest)?;
    if manifest.total_volumes as usize != volume_paths.len() {
        return Err(AppError::new(
            ErrorCode::RustupRepositoryV2VolumeCountMismatch,
        ));
    }
    let mut by_name: BTreeMap<String, &Path> = BTreeMap::new();
    for (name, path) in volume_paths {
        if !path.is_file() {
            return Err(AppError::new(ErrorCode::RustupRepositoryV2VolumeNotFound));
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2VolumeInvalid,
                "rustup 仓库多卷文件名不合法",
            ));
        }
        if by_name.insert(trimmed.to_owned(), path.as_path()).is_some() {
            return Err(AppError::new(ErrorCode::RustupRepositoryV2VolumeDuplicate));
        }
    }
    let mut ordered: Vec<PathBuf> = Vec::new();
    for volume in &manifest.volumes {
        let name = volume.file_name.trim();
        if name.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupRepositoryV2VolumeInvalid,
                "rustup 仓库多卷 manifest 条目不合法",
            ));
        }
        let Some(path) = by_name.get(name) else {
            return Err(AppError::new(ErrorCode::RustupRepositoryV2VolumeMissing));
        };
        let (size, sha256) = file_digest(path)?;
        if size != volume.size_bytes {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2VolumeSizeMismatch,
            ));
        }
        if !sha256.eq_ignore_ascii_case(volume.sha256.trim()) {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2VolumeSha256Mismatch,
            ));
        }
        ordered.push(path.to_path_buf());
    }
    let mut plans = Vec::new();
    for path in &ordered {
        let mut archive = open_archive(path)?;
        plans.push(parse_archive(storage, &mut archive, selection, false)?);
    }
    validate_multi_volume_plans(&plans)?;
    Ok(plans)
}
