//! rustup 仓库 v2 离线包导出计划器。
//!
//! 选定快照、写出 7 个 zstd JSONL 元数据
//! 临时文件、收集 blob 与缓存文件清单，并冻结成一份导出计划供写入器流式打包。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::{
    rustup_channel_pointer, rustup_package_file, rustup_release_version, rustup_snapshot,
    rustup_target_matrix,
};
use rsp_infra::storage::LocalStorage;
use rsp_platform::sha256_cache::Sha256MtimeCache;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};

use super::{
    CHANNEL_POINTERS_METADATA_ENTRY, DEFAULT_RUSTUP_REPOSITORY_CODE, DIST_BLOB_PREFIX,
    DIST_CACHE_BLOB_PREFIX, DIST_CACHE_METADATA_ENTRY, EXPORT_MODE_ALL,
    EXPORT_MODE_CHANNEL_POINTERS, EXPORT_MODE_VERSIONS, FEATURE_MANIFEST_FIRST, FEATURE_RAW_BLOBS,
    FEATURE_SINGLE_LAYER_TAR, FEATURE_VERSION_CHAIN_SELECTION, FEATURE_ZSTD_JSONL,
    MANIFEST_BLOB_PREFIX, MATRIX_METADATA_ENTRY, METADATA_TMP_DIRECTORY,
    PACKAGE_FILES_METADATA_ENTRY, RELEASE_CATALOG_METADATA_ENTRY, REPOSITORY_V2_FORMAT,
    REPOSITORY_V2_VERSION, RustupExportMetadataFile, RustupRepositoryCacheFile,
    RustupRepositoryExportBlob, RustupRepositoryExportPlan, RustupRepositoryExportSelection,
    RustupRepositoryV2Counts, RustupRepositoryV2Manifest, RustupRepositoryV2MatrixEntryRecord,
    RustupRepositoryV2MetadataFiles, RustupRepositoryV2PackageFileRecord,
    RustupRepositoryV2SnapshotRecord, RustupSnapshotBundleFile, RustupSnapshotBundleMatrixEntry,
    RustupSnapshotBundleSnapshot, RustupVersionChainSelection, RustupVersionChainSelector,
    SNAPSHOTS_METADATA_ENTRY, UPDATE_CACHE_BLOB_PREFIX, UPDATE_CACHE_METADATA_ENTRY,
    ZSTD_METADATA_COMPRESSION_LEVEL, file_digest, file_matches_archive_formats,
    normalize_archive_formats, normalize_storage_path, normalize_version_list, safe_filename,
    saturated_add, should_roll_volume, tar_entry_bytes, validate_v2_entry_path,
};

/// dist 缓存根目录相对路径。
pub const DIST_CACHE_ROOT_PATH: &str = "rustup/dist-cache";
/// update 缓存根目录相对路径。
pub const UPDATE_CACHE_ROOT_PATH: &str = "rustup/update-cache";

/// 发布目录元数据记录，字段顺序。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupReleaseCatalogEntryRecord {
    /// 记录 ID。
    pub id: i64,
    /// Rust 版本。
    pub version: String,
    /// 所属 channel。
    pub channel: String,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 公告链接。
    pub announcement_url: Option<String>,
    /// manifest 路径。
    pub manifest_path: String,
    /// 是否可用。
    pub available: bool,
    /// 来源标记。
    pub source: String,
}

impl RustupReleaseCatalogEntryRecord {
    /// 由实体模型构造记录。
    pub fn from_model(model: &rustup_release_version::Model) -> Self {
        Self {
            id: model.id,
            version: model.version.clone(),
            channel: model.channel.clone(),
            release_date: model.release_date.clone(),
            announcement_url: model.announcement_url.clone(),
            manifest_path: model.manifest_path.clone(),
            available: model.available,
            source: model.source.clone(),
        }
    }
}

/// channel 指针元数据记录，字段顺序。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupChannelPointerEntryRecord {
    /// 记录 ID。
    pub id: i64,
    /// channel 名称。
    pub channel: String,
    /// Rust 版本。
    pub version: String,
    /// 绑定快照 ID。
    pub snapshot_id: i64,
    /// 指针状态 code。
    pub status: i32,
    /// manifest 路径。
    pub manifest_path: Option<String>,
    /// 说明。
    pub description: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

impl RustupChannelPointerEntryRecord {
    /// 由实体模型构造记录。
    pub fn from_model(model: &rustup_channel_pointer::Model) -> Self {
        Self {
            id: model.id,
            channel: model.channel.clone(),
            version: model.version.clone(),
            snapshot_id: model.snapshot_id,
            status: model.status,
            manifest_path: model.manifest_path.clone(),
            description: model.description.clone(),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// 单个快照的导出素材。
#[derive(Debug, Clone)]
pub struct SnapshotBundle {
    /// 快照实体。
    pub snapshot: rustup_snapshot::Model,
    /// 可用包文件（按包名、文件名升序）。
    pub files: Vec<rustup_package_file::Model>,
    /// 可用矩阵条目（按 host、target、component 升序）。
    pub matrix: Vec<rustup_target_matrix::Model>,
}

/// 导出计划器。
#[derive(Debug, Clone)]
pub struct RustupRepositoryExportPlanner {
    db: DatabaseConnection,
    storage: LocalStorage,
    sha256: Option<Sha256MtimeCache>,
}

impl RustupRepositoryExportPlanner {
    /// 构造计划器。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self {
            db,
            storage,
            sha256: None,
        }
    }

    /// 注入 SHA-256 摘要缓存。
    ///
    /// dist / update 缓存文件的摘要要写进包头（缓存文件清单元数据），因此必须在
    /// 写包之前算出。注入缓存后，命中 mtime + size 记录的摘要不再重读磁盘，
    /// 重复导出同一批缓存文件时省掉一遍完整读取。
    pub fn with_sha256_cache(mut self, cache: Sha256MtimeCache) -> Self {
        self.sha256 = Some(cache);
        self
    }

    /// 按配置注入 SHA-256 摘要缓存。
    pub fn with_config(self, config: &rsp_config::Config) -> Self {
        let cache = Sha256MtimeCache::new(self.db.clone(), &config.local_scan);
        self.with_sha256_cache(cache)
    }

    /// 预取 dist / update 缓存文件的摘要。
    ///
    /// 未注入缓存时返回空表，调用方回退到逐文件现算。筛选条件与
    /// `collect_cache_files` 保持一致（后缀、版本链），只是不排除已打包的 blob，
    /// 因此最坏情况是多算几个文件的摘要，不会漏算。
    async fn prefetch_cache_digests(
        &self,
        rules_by_release_date: &BTreeMap<String, Vec<super::RustupVersionChainRule>>,
        chain: &RustupVersionChainSelector,
    ) -> Result<CacheDigests, AppError> {
        let Some(cache) = self.sha256.as_ref() else {
            return Ok(CacheDigests::new());
        };
        let plans = [
            (DIST_CACHE_ROOT_PATH, Some(".sha256")),
            (UPDATE_CACHE_ROOT_PATH, None),
        ];
        let mut digests = CacheDigests::new();
        for (root, suffix) in plans {
            let candidates = list_cache_candidates(
                &self.storage,
                Path::new(root),
                suffix,
                rules_by_release_date,
                chain,
            )?;
            for (storage_path, path, size) in candidates {
                let sha256 = cache.sha256(&path, true).await?;
                digests.insert(storage_path, (size, sha256));
            }
        }
        Ok(digests)
    }

    /// 构建冻结的导出计划。
    pub async fn build_plan(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
    ) -> Result<RustupRepositoryExportPlan, AppError> {
        self.plan_inner(selection, false).await
    }

    /// 预检：按同样的筛选条件统计产物体积，不保留元数据临时文件。
    pub async fn precheck(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
        max_volume_size_bytes: Option<i64>,
    ) -> Result<RustupExportPrecheck, AppError> {
        let plan = self.plan_inner(selection, true).await?;
        let counts = &plan.manifest.counts;
        let volumes = max_volume_size_bytes.map(|limit| {
            estimate_volume_count(
                &plan.manifest_bytes,
                &plan.metadata_entry_sizes,
                &plan.blobs,
                limit,
            )
        });
        Ok(RustupExportPrecheck {
            snapshot_count: counts.snapshots,
            versions: plan.versions,
            package_files: counts.package_files,
            blob_files: counts.blob_files,
            metadata_only_files: counts.metadata_only_files,
            blob_bytes: counts.blob_bytes,
            estimated_bytes: plan.estimated_bytes,
            max_volume_size_bytes,
            estimated_volumes: volumes,
            selected_versions: plan.manifest.selected_versions,
            version_selections: plan.manifest.version_selections,
        })
    }

    async fn plan_inner(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
        precheck: bool,
    ) -> Result<RustupRepositoryExportPlan, AppError> {
        let fallback = RustupRepositoryExportSelection::default();
        let selection = selection.unwrap_or(&fallback);
        let mode = resolve_export_mode(selection.mode)?;
        let downloaded_only = selection.downloaded_only.unwrap_or(true);
        let include_release_catalog = selection.include_release_catalog.unwrap_or(true);
        let include_channel_pointers = selection.include_channel_pointers.unwrap_or(true);
        let chain = RustupVersionChainSelector::of(&selection.version_selections)?;
        let archive_formats = normalize_archive_formats(&selection.archive_formats)?;
        let snapshots = self
            .select_snapshots(mode, &selection.versions, &chain)
            .await?;
        if snapshots.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupExportSnapshotsEmpty,
                "没有可导出的 rustup 快照",
            ));
        }
        // 整批取回包文件与矩阵条目，避免按快照逐个查询（N+1）。
        let snapshot_ids: Vec<i64> = snapshots.iter().map(|snapshot| snapshot.id).collect();
        let mut files_by_snapshot: HashMap<i64, Vec<rustup_package_file::Model>> = HashMap::new();
        if !snapshot_ids.is_empty() {
            for row in rustup_package_file::Entity::find()
                .filter(rustup_package_file::Column::SnapshotId.is_in(snapshot_ids.clone()))
                .filter(rustup_package_file::Column::Available.eq(true))
                .order_by_asc(rustup_package_file::Column::SnapshotId)
                .order_by_asc(rustup_package_file::Column::PackageName)
                .order_by_asc(rustup_package_file::Column::FileName)
                .all(&self.db)
                .await
                .map_err(map_db_error)?
            {
                files_by_snapshot
                    .entry(row.snapshot_id)
                    .or_default()
                    .push(row);
            }
        }
        let mut matrix_by_snapshot: HashMap<i64, Vec<rustup_target_matrix::Model>> = HashMap::new();
        if !snapshot_ids.is_empty() {
            for row in rustup_target_matrix::Entity::find()
                .filter(rustup_target_matrix::Column::SnapshotId.is_in(snapshot_ids))
                .filter(rustup_target_matrix::Column::Available.eq(true))
                .order_by_asc(rustup_target_matrix::Column::SnapshotId)
                .order_by_asc(rustup_target_matrix::Column::HostTriple)
                .order_by_asc(rustup_target_matrix::Column::TargetTriple)
                .order_by_asc(rustup_target_matrix::Column::ComponentName)
                .all(&self.db)
                .await
                .map_err(map_db_error)?
            {
                matrix_by_snapshot
                    .entry(row.snapshot_id)
                    .or_default()
                    .push(row);
            }
        }
        let mut bundles = Vec::with_capacity(snapshots.len());
        for snapshot in snapshots {
            let files = files_by_snapshot.remove(&snapshot.id).unwrap_or_default();
            let matrix = matrix_by_snapshot.remove(&snapshot.id).unwrap_or_default();
            bundles.push(SnapshotBundle {
                snapshot,
                files,
                matrix,
            });
        }
        let release_entries = if include_release_catalog {
            rustup_release_version::Entity::find()
                .order_by_desc(rustup_release_version::Column::ReleaseDate)
                .order_by_desc(rustup_release_version::Column::Version)
                .all(&self.db)
                .await
                .map_err(map_db_error)?
                .iter()
                .map(RustupReleaseCatalogEntryRecord::from_model)
                .collect()
        } else {
            Vec::new()
        };
        let pointer_entries = if include_channel_pointers {
            let ids: BTreeSet<i64> = bundles.iter().map(|bundle| bundle.snapshot.id).collect();
            rustup_channel_pointer::Entity::find()
                .order_by_asc(rustup_channel_pointer::Column::Channel)
                .all(&self.db)
                .await
                .map_err(map_db_error)?
                .iter()
                .filter(|pointer| ids.contains(&pointer.snapshot_id))
                .map(RustupChannelPointerEntryRecord::from_model)
                .collect()
        } else {
            Vec::new()
        };
        // 缓存文件的摘要要进包头，而写包在阻塞线程里完成；先在 async 侧把可复用的
        // 摘要取出来（命中 mtime + size 记录时不读盘），未命中的文件留给阻塞线程现算。
        let rules_by_release_date = build_chain_rules_by_release_date(&bundles, &chain);
        let cache_digests = self
            .prefetch_cache_digests(&rules_by_release_date, &chain)
            .await?;
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || {
            build_plan_files(
                storage,
                mode,
                downloaded_only,
                include_release_catalog,
                include_channel_pointers,
                bundles,
                release_entries,
                pointer_entries,
                chain,
                archive_formats,
                precheck,
                cache_digests,
                rules_by_release_date,
            )
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?
    }

    async fn select_snapshots(
        &self,
        mode: i32,
        versions: &[String],
        chain: &RustupVersionChainSelector,
    ) -> Result<Vec<rustup_snapshot::Model>, AppError> {
        match mode {
            EXPORT_MODE_ALL => rustup_snapshot::Entity::find()
                .order_by_asc(rustup_snapshot::Column::Version)
                .all(&self.db)
                .await
                .map_err(map_db_error),
            EXPORT_MODE_VERSIONS => {
                let requested = if chain.has_selections() {
                    chain.selected_versions()
                } else {
                    normalize_version_list(versions)?
                };
                if requested.is_empty() {
                    return Err(AppError::with_message(
                        ErrorCode::RustupExportVersionsEmpty,
                        "指定版本导出必须选择至少一个版本",
                    ));
                }
                let rows = rustup_snapshot::Entity::find()
                    .filter(rustup_snapshot::Column::Version.is_in(requested.clone()))
                    .all(&self.db)
                    .await
                    .map_err(map_db_error)?;
                let by_version: BTreeMap<String, rustup_snapshot::Model> = rows
                    .into_iter()
                    .map(|row| (row.version.clone(), row))
                    .collect();
                let missing: Vec<&String> = requested
                    .iter()
                    .filter(|version| !by_version.contains_key(*version))
                    .collect();
                if !missing.is_empty() {
                    return Err(AppError::new(ErrorCode::RustupExportVersionNotFound));
                }
                Ok(requested
                    .iter()
                    .filter_map(|version| by_version.get(version).cloned())
                    .collect())
            }
            _ => {
                let pointers = rustup_channel_pointer::Entity::find()
                    .order_by_asc(rustup_channel_pointer::Column::Channel)
                    .all(&self.db)
                    .await
                    .map_err(map_db_error)?;
                if pointers.is_empty() {
                    return Err(AppError::with_message(
                        ErrorCode::RustupExportChannelPointersEmpty,
                        "当前没有可导出的 rustup channel 指针",
                    ));
                }
                let mut ids: Vec<i64> = Vec::new();
                for pointer in &pointers {
                    if !ids.contains(&pointer.snapshot_id) {
                        ids.push(pointer.snapshot_id);
                    }
                }
                if ids.is_empty() {
                    return Err(AppError::with_message(
                        ErrorCode::RustupExportChannelPointersEmpty,
                        "当前 channel 指针未绑定快照",
                    ));
                }
                let rows = rustup_snapshot::Entity::find()
                    .filter(rustup_snapshot::Column::Id.is_in(ids.clone()))
                    .all(&self.db)
                    .await
                    .map_err(map_db_error)?;
                let by_id: BTreeMap<i64, rustup_snapshot::Model> =
                    rows.into_iter().map(|row| (row.id, row)).collect();
                let snapshots: Vec<rustup_snapshot::Model> =
                    ids.iter().filter_map(|id| by_id.get(id).cloned()).collect();
                if snapshots.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::RustupExportChannelSnapshotNotFound,
                    ));
                }
                Ok(snapshots)
            }
        }
    }
}

/// 归一化导出模式 code。
pub fn resolve_export_mode(mode: Option<i32>) -> Result<i32, AppError> {
    match mode {
        None => Ok(EXPORT_MODE_ALL),
        Some(value) if (EXPORT_MODE_ALL..=EXPORT_MODE_CHANNEL_POINTERS).contains(&value) => {
            Ok(value)
        }
        Some(_) => Err(AppError::new(ErrorCode::RustupExportModeInvalid)),
    }
}

/// 导出预检结果：只统计体积与数量，不产生制品。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupExportPrecheck {
    /// 参与导出的快照数量。
    pub snapshot_count: i64,
    /// 参与导出的版本列表。
    pub versions: Vec<String>,
    /// 入选的包文件行数（含仅元数据行）。
    pub package_files: i64,
    /// 实际打包的 blob 文件数。
    pub blob_files: i64,
    /// 仅写元数据、不打包内容的文件数。
    pub metadata_only_files: i64,
    /// blob 总字节数。
    pub blob_bytes: i64,
    /// 含元数据与 tar 开销的预估总体积。
    pub estimated_bytes: i64,
    /// 传入的单卷上限，缺省为空表示单卷。
    pub max_volume_size_bytes: Option<i64>,
    /// 按单卷上限估算的卷数。
    pub estimated_volumes: Option<i64>,
    /// 规范化后的选中版本。
    pub selected_versions: Vec<String>,
    /// 规范化后的版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
}

/// 包文件元数据流式写出统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PackageFileStats {
    total_count: i64,
    blob_count: i64,
    total_blob_bytes: i64,
    metadata_only_count: i64,
    max_blob_file_size: i64,
}

#[allow(clippy::too_many_arguments)]
fn build_plan_files(
    storage: LocalStorage,
    mode: i32,
    downloaded_only: bool,
    include_release_catalog: bool,
    include_channel_pointers: bool,
    bundles: Vec<SnapshotBundle>,
    release_entries: Vec<RustupReleaseCatalogEntryRecord>,
    pointer_entries: Vec<RustupChannelPointerEntryRecord>,
    chain: RustupVersionChainSelector,
    archive_formats: Vec<String>,
    precheck: bool,
    cache_digests: CacheDigests,
    rules_by_release_date: BTreeMap<String, Vec<super::RustupVersionChainRule>>,
) -> Result<RustupRepositoryExportPlan, AppError> {
    let mut blobs: Vec<RustupRepositoryExportBlob> = Vec::new();
    let mut snapshot_records: Vec<RustupRepositoryV2SnapshotRecord> = Vec::new();
    let mut matrix_records: Vec<RustupRepositoryV2MatrixEntryRecord> = Vec::new();
    let mut package_records: Vec<RustupRepositoryV2PackageFileRecord> = Vec::new();
    let mut stats = PackageFileStats::default();
    let mut covered_paths: HashSet<String> = HashSet::new();
    let mut packed_blob_paths: HashSet<String> = HashSet::new();
    let mut versions: Vec<String> = Vec::new();

    for bundle in &bundles {
        let snapshot = &bundle.snapshot;
        versions.push(snapshot.version.clone());
        let manifest_source = resolve_manifest_source(&storage, snapshot.manifest_path.as_deref())?;
        let manifest_entry = manifest_source.as_ref().map(|source| {
            let file_name = source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    format!("channel-rust-{}.toml", safe_filename(&snapshot.version))
                });
            format!(
                "{MANIFEST_BLOB_PREFIX}{}/{}",
                safe_filename(&snapshot.version),
                safe_filename(&file_name)
            )
        });
        if let (Some(entry_path), Some(source)) =
            (manifest_entry.as_ref(), manifest_source.as_ref())
        {
            let size = file_size(source)?;
            blobs.push(RustupRepositoryExportBlob {
                entry_path: entry_path.clone(),
                source_path: source.clone(),
                size_bytes: size,
            });
        }
        snapshot_records.push(RustupRepositoryV2SnapshotRecord {
            version: snapshot.version.clone(),
            snapshot: RustupSnapshotBundleSnapshot {
                requested_version: snapshot.requested_version.clone(),
                version: snapshot.version.clone(),
                channel: Some(snapshot.channel.clone()),
                release_date: snapshot.release_date.clone(),
                sync_mode: Some(snapshot.sync_mode),
                release_status: snapshot.release_status,
                promoted_channel: snapshot.promoted_channel.clone(),
                manifest_path: snapshot.manifest_path.clone(),
                manifest_entry,
            },
        });
        for entry in &bundle.matrix {
            if !chain.includes_matrix(
                &snapshot.version,
                Some(entry.host_triple.as_str()),
                Some(entry.target_triple.as_str()),
                &entry.component_name,
            ) {
                continue;
            }
            matrix_records.push(RustupRepositoryV2MatrixEntryRecord {
                snapshot_version: snapshot.version.clone(),
                entry: RustupSnapshotBundleMatrixEntry {
                    host_triple: entry.host_triple.clone(),
                    target_triple: entry.target_triple.clone(),
                    component_name: entry.component_name.clone(),
                    component_kind: entry.component_kind.clone(),
                    available: Some(entry.available),
                },
            });
        }
        for file in &bundle.files {
            if !chain.includes_package(
                &snapshot.version,
                file.host_triple.as_deref(),
                file.target_triple.as_deref(),
                &file.package_name,
            ) {
                continue;
            }
            if !file_matches_archive_formats(&file.file_name, &archive_formats) {
                continue;
            }
            let prepared = prepare_bundle_file(&storage, file, &snapshot.version, downloaded_only)?;
            let Some((bundle_file, mut blob)) = prepared else {
                continue;
            };
            // 同一 storage_path 在一个快照内可能出现多行（不同上游镜像），
            // blob 只能打进包一次，其余行降级为仅元数据记录。
            if let Some(storage_path) = bundle_file.storage_path.as_deref()
                && !storage_path.trim().is_empty()
                && !packed_blob_paths.insert(normalize_storage_path(Path::new(storage_path.trim())))
            {
                blob = None;
            }
            stats.total_count += 1;
            match blob {
                Some((entry_path, source_path, size)) => {
                    stats.blob_count += 1;
                    stats.total_blob_bytes = saturated_add(stats.total_blob_bytes, size);
                    stats.max_blob_file_size = stats.max_blob_file_size.max(size);
                    blobs.push(RustupRepositoryExportBlob {
                        entry_path,
                        source_path,
                        size_bytes: size,
                    });
                }
                None => stats.metadata_only_count += 1,
            }
            if let Some(storage_path) = bundle_file.storage_path.as_deref()
                && !storage_path.trim().is_empty()
            {
                covered_paths.insert(normalize_storage_path(Path::new(storage_path.trim())));
            }
            package_records.push(RustupRepositoryV2PackageFileRecord {
                snapshot_version: snapshot.version.clone(),
                file: bundle_file,
            });
        }
    }

    for record in &snapshot_records {
        if let Some(manifest_path) = record.snapshot.manifest_path.as_deref()
            && !manifest_path.trim().is_empty()
        {
            covered_paths.insert(normalize_storage_path(Path::new(manifest_path.trim())));
        }
    }

    let dist_cache_files = collect_cache_files(
        &storage,
        Path::new(DIST_CACHE_ROOT_PATH),
        DIST_CACHE_BLOB_PREFIX,
        Some(".sha256"),
        &covered_paths,
        &rules_by_release_date,
        &chain,
        &cache_digests,
    )?;
    let update_cache_files = collect_cache_files(
        &storage,
        Path::new(UPDATE_CACHE_ROOT_PATH),
        UPDATE_CACHE_BLOB_PREFIX,
        None,
        &covered_paths,
        &rules_by_release_date,
        &chain,
        &cache_digests,
    )?;
    for cache_file in dist_cache_files.iter().chain(update_cache_files.iter()) {
        let source = storage.resolve(Path::new(&cache_file.storage_path))?;
        blobs.push(RustupRepositoryExportBlob {
            entry_path: cache_file.path.clone(),
            source_path: source,
            size_bytes: cache_file.size_bytes.unwrap_or_default(),
        });
    }

    let mut blob_file_count = stats.blob_count;
    for record in &snapshot_records {
        if record
            .snapshot
            .manifest_entry
            .as_deref()
            .is_some_and(|entry| !entry.trim().is_empty())
        {
            blob_file_count += 1;
        }
    }
    blob_file_count += dist_cache_files.len() as i64 + update_cache_files.len() as i64;
    let blob_bytes_total = saturated_add(
        stats.total_blob_bytes,
        saturated_add(
            saturated_add(
                count_snapshot_manifest_bytes(&storage, &snapshot_records)?,
                count_cache_bytes(&dist_cache_files),
            ),
            count_cache_bytes(&update_cache_files),
        ),
    );
    if stats.total_count <= 0 {
        return Err(AppError::new(ErrorCode::RustupExportBlobsFilteredEmpty));
    }
    if downloaded_only && (blob_file_count <= 0 || blob_bytes_total <= 0) {
        return Err(AppError::new(ErrorCode::RustupExportBlobsEmpty));
    }

    let manifest = RustupRepositoryV2Manifest {
        format: REPOSITORY_V2_FORMAT.to_owned(),
        version: REPOSITORY_V2_VERSION,
        repository_code: DEFAULT_RUSTUP_REPOSITORY_CODE.to_owned(),
        created_at: Utc::now().fixed_offset(),
        downloaded_only,
        selection_mode: mode,
        selected_versions: versions.clone(),
        version_selections: chain.normalized_selections(),
        features: vec![
            FEATURE_SINGLE_LAYER_TAR.to_owned(),
            FEATURE_ZSTD_JSONL.to_owned(),
            FEATURE_RAW_BLOBS.to_owned(),
            FEATURE_MANIFEST_FIRST.to_owned(),
            FEATURE_VERSION_CHAIN_SELECTION.to_owned(),
        ],
        required_features: vec![
            FEATURE_SINGLE_LAYER_TAR.to_owned(),
            FEATURE_ZSTD_JSONL.to_owned(),
            FEATURE_RAW_BLOBS.to_owned(),
        ],
        metadata: RustupRepositoryV2MetadataFiles::default(),
        counts: RustupRepositoryV2Counts {
            snapshots: snapshot_records.len() as i64,
            package_files: stats.total_count,
            matrix_entries: matrix_records.len() as i64,
            release_catalog_entries: if include_release_catalog {
                release_entries.len() as i64
            } else {
                0
            },
            channel_pointers: if include_channel_pointers {
                pointer_entries.len() as i64
            } else {
                0
            },
            dist_cache_files: dist_cache_files.len() as i64,
            update_cache_files: update_cache_files.len() as i64,
            blob_files: blob_file_count,
            metadata_only_files: stats.metadata_only_count,
            blob_bytes: blob_bytes_total,
        },
    };
    let manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|error| AppError::new(ErrorCode::RustupExportJsonInvalid).with_source(error))?;

    let mut metadata_entries: Vec<RustupExportMetadataFile> = Vec::new();
    let mut metadata_entry_sizes: Vec<i64> = Vec::new();
    // 预检不落盘：只为每个元数据条目算出压缩后的字节数，避免在磁盘上留下无用产物。
    // 导出时写出临时文件，体积与预检完全一致（同一份 zstd 参数与 JSONL 拼装）。
    macro_rules! push_metadata {
        ($prefix:expr, $entry:expr, $records:expr) => {{
            if precheck {
                metadata_entry_sizes.push(measure_metadata_file($records)?);
            } else {
                let entry = write_metadata_file(&storage, $prefix, $entry, $records)?;
                metadata_entry_sizes.push(entry.size_bytes);
                metadata_entries.push(entry);
            }
        }};
    }
    let result = (|| -> Result<(), AppError> {
        push_metadata!(
            "rustup-v2-snapshots-",
            SNAPSHOTS_METADATA_ENTRY,
            &snapshot_records
        );
        push_metadata!(
            "rustup-v2-package-files-",
            PACKAGE_FILES_METADATA_ENTRY,
            &package_records
        );
        push_metadata!("rustup-v2-matrix-", MATRIX_METADATA_ENTRY, &matrix_records);
        push_metadata!(
            "rustup-v2-release-catalog-",
            RELEASE_CATALOG_METADATA_ENTRY,
            &release_entries
        );
        push_metadata!(
            "rustup-v2-channel-pointers-",
            CHANNEL_POINTERS_METADATA_ENTRY,
            &pointer_entries
        );
        push_metadata!(
            "rustup-v2-dist-cache-",
            DIST_CACHE_METADATA_ENTRY,
            &dist_cache_files
        );
        push_metadata!(
            "rustup-v2-update-cache-",
            UPDATE_CACHE_METADATA_ENTRY,
            &update_cache_files
        );
        Ok(())
    })();
    if let Err(error) = result {
        cleanup_metadata_files(&metadata_entries);
        return Err(error);
    }

    let metadata_bytes: i64 = metadata_entry_sizes.iter().sum();
    let estimated_bytes = saturated_add(
        blob_bytes_total,
        saturated_add(metadata_bytes, blob_file_count.saturating_mul(1024)),
    );
    Ok(RustupRepositoryExportPlan {
        manifest,
        manifest_bytes,
        metadata_entries,
        blobs,
        versions,
        blob_bytes: blob_bytes_total,
        metadata_entry_sizes,
        estimated_bytes,
    })
}

/// 按导出器的切卷规则模拟计算卷数。
///
/// 首卷先写入 manifest 与 7 个元数据（头部只写一次），后续卷只装 blob；
/// 判据与 `should_roll_volume` 共用，因此预检卷数与真实产物一致。
fn estimate_volume_count(
    manifest_bytes: &[u8],
    metadata_entry_sizes: &[i64],
    blobs: &[RustupRepositoryExportBlob],
    limit: i64,
) -> i64 {
    let limit = limit.max(1);
    let mut header_size = tar_entry_bytes(manifest_bytes.len() as i64);
    for size in metadata_entry_sizes {
        header_size = saturated_add(header_size, tar_entry_bytes(*size));
    }
    let mut current = header_size;
    let mut volumes = 1_i64;
    for blob in blobs {
        let entry_bytes = tar_entry_bytes(blob.size_bytes);
        if should_roll_volume(current, header_size, entry_bytes, limit) {
            volumes = volumes.saturating_add(1);
            current = 0;
            header_size = 0;
        }
        current = saturated_add(current, entry_bytes);
    }
    volumes
}

fn resolve_manifest_source(
    storage: &LocalStorage,
    manifest_path: Option<&str>,
) -> Result<Option<PathBuf>, AppError> {
    let Some(raw) = manifest_path.map(str::trim).filter(|item| !item.is_empty()) else {
        return Ok(None);
    };
    let source = storage.resolve(Path::new(raw))?;
    Ok(source.is_file().then_some(source))
}

fn file_size(path: &Path) -> Result<i64, AppError> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok(i64::try_from(metadata.len()).unwrap_or(i64::MAX))
}

type PreparedBundleFile = (RustupSnapshotBundleFile, Option<(String, PathBuf, i64)>);

fn prepare_bundle_file(
    storage: &LocalStorage,
    file: &rustup_package_file::Model,
    snapshot_version: &str,
    downloaded_only: bool,
) -> Result<Option<PreparedBundleFile>, AppError> {
    let mut entry_path: Option<String> = None;
    let mut size_bytes: Option<i64> = None;
    let mut source_path: Option<PathBuf> = None;
    if let Some(storage_path) = file.storage_path.as_deref()
        && !storage_path.trim().is_empty()
    {
        {
            let source = storage.resolve(Path::new(storage_path.trim()))?;
            if source.is_file() {
                let unique = file.id.to_string();
                let blob_path = format!(
                    "{DIST_BLOB_PREFIX}{}/{}-{}",
                    safe_filename(snapshot_version),
                    safe_filename(&unique),
                    safe_filename(&file.file_name)
                );
                validate_v2_entry_path(&blob_path)?;
                size_bytes = Some(file_size(&source)?);
                entry_path = Some(blob_path);
                source_path = Some(source);
            }
        }
    }
    if entry_path.is_none() && downloaded_only {
        return Ok(None);
    }
    if entry_path.is_none() {
        size_bytes = Some(file.size_bytes);
    }
    let blob = match (entry_path.clone(), source_path) {
        (Some(entry), Some(source)) => Some((entry, source, size_bytes.unwrap_or_default())),
        _ => None,
    };
    Ok(Some((
        RustupSnapshotBundleFile {
            path: entry_path,
            package_name: file.package_name.clone(),
            component_kind: file.component_kind.clone(),
            host_triple: file.host_triple.clone(),
            target_triple: file.target_triple.clone(),
            file_name: file.file_name.clone(),
            upstream_url: file.upstream_url.clone(),
            storage_path: file.storage_path.clone(),
            sha256: file.sha256.clone(),
            size_bytes,
            available: Some(file.available),
            status: Some(file.status),
        },
        blob,
    )))
}

fn build_chain_rules_by_release_date(
    bundles: &[SnapshotBundle],
    chain: &RustupVersionChainSelector,
) -> BTreeMap<String, Vec<super::RustupVersionChainRule>> {
    let mut rules: BTreeMap<String, Vec<super::RustupVersionChainRule>> = BTreeMap::new();
    for bundle in bundles {
        let Some(release_date) = bundle.snapshot.release_date.as_deref() else {
            continue;
        };
        rules
            .entry(release_date.to_owned())
            .or_insert_with(|| chain.rules_for(&bundle.snapshot.version));
    }
    rules
}

/// 缓存文件摘要表：存储相对路径 → (字节数, SHA-256)。
type CacheDigests = HashMap<String, (i64, String)>;

/// 按后缀与版本链列出缓存根下的候选文件。
///
/// 预取摘要与收集 blob 共用这份筛选，避免两处条件漂移导致摘要漏算。
fn list_cache_candidates(
    storage: &LocalStorage,
    cache_root: &Path,
    suffix: Option<&str>,
    rules_by_release_date: &BTreeMap<String, Vec<super::RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
) -> Result<Vec<(String, PathBuf, i64)>, AppError> {
    let root = storage.resolve(cache_root)?;
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut collected: Vec<(String, PathBuf, i64)> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            let path = entry.path();
            let metadata = entry
                .metadata()
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if let Some(suffix) = suffix
                && !file_name.ends_with(suffix)
            {
                continue;
            }
            let relative = path
                .strip_prefix(&root)
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            let relative = relative.to_string_lossy().replace('\\', "/");
            if !super::is_safe_relative_path(&relative) {
                continue;
            }
            if !is_cache_path_selected(&relative, rules_by_release_date, chain) {
                continue;
            }
            let storage_path = format!(
                "{}/{}",
                cache_root.to_string_lossy().replace('\\', "/"),
                relative
            );
            let size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
            collected.push((storage_path, path, size));
        }
    }
    collected.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(collected)
}

/// 收集缓存文件清单。
///
/// 摘要优先取自预取表（命中 mtime + size 记录时无需重读磁盘），
/// 未命中才现算，因此每个文件最多读一遍。
#[allow(clippy::too_many_arguments)]
fn collect_cache_files(
    storage: &LocalStorage,
    cache_root: &Path,
    entry_prefix: &str,
    suffix: Option<&str>,
    excluded: &HashSet<String>,
    rules_by_release_date: &BTreeMap<String, Vec<super::RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
    cache_digests: &CacheDigests,
) -> Result<Vec<RustupRepositoryCacheFile>, AppError> {
    let candidates =
        list_cache_candidates(storage, cache_root, suffix, rules_by_release_date, chain)?;
    let mut collected: Vec<RustupRepositoryCacheFile> = Vec::new();
    for (storage_path, path, size) in candidates {
        if excluded.contains(&storage_path) {
            continue;
        }
        let sha256 = match cache_digests.get(&storage_path) {
            Some((_, sha256)) => sha256.clone(),
            None => file_digest(&path)?.1,
        };
        collected.push(RustupRepositoryCacheFile {
            path: format!(
                "{entry_prefix}{}",
                cache_entry_relative(cache_root, &storage_path)
            ),
            storage_path,
            size_bytes: Some(size),
            sha256: Some(sha256),
        });
    }
    Ok(collected)
}

/// 由存储相对路径还原「相对缓存根」的部分，用于生成包内条目路径。
fn cache_entry_relative(cache_root: &Path, storage_path: &str) -> String {
    let prefix = format!("{}/", cache_root.to_string_lossy().replace('\\', "/"));
    storage_path
        .strip_prefix(&prefix)
        .unwrap_or(storage_path)
        .to_owned()
}

fn is_cache_path_selected(
    relative: &str,
    rules_by_release_date: &BTreeMap<String, Vec<super::RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
) -> bool {
    if !chain.has_selections() {
        return true;
    }
    let Some(remainder) = relative.strip_prefix("dist/") else {
        return true;
    };
    let Some((release_directory, rest)) = remainder.split_once('/') else {
        return true;
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest);
    if let Some(rules) = rules_by_release_date.get(release_directory) {
        return rules.iter().any(|rule| rule.includes_file_name(file_name));
    }
    if is_release_directory(release_directory) {
        return false;
    }
    if rules_by_release_date.is_empty() {
        return chain.selected_versions().iter().any(|version| {
            file_name.contains(version.as_str())
                && chain.includes_cache_file_name(version.as_str(), file_name)
        });
    }
    true
}

fn is_release_directory(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 => *byte == b'-',
        _ => byte.is_ascii_digit(),
    })
}

fn count_snapshot_manifest_bytes(
    storage: &LocalStorage,
    records: &[RustupRepositoryV2SnapshotRecord],
) -> Result<i64, AppError> {
    let mut total = 0_i64;
    for record in records {
        let Some(entry) = record.snapshot.manifest_entry.as_deref() else {
            continue;
        };
        if entry.trim().is_empty() {
            continue;
        }
        let Some(manifest_path) = record.snapshot.manifest_path.as_deref() else {
            continue;
        };
        if manifest_path.trim().is_empty() {
            continue;
        }
        let source = storage.resolve(Path::new(manifest_path.trim()))?;
        if source.is_file() {
            total = saturated_add(total, file_size(&source)?);
        }
    }
    Ok(total)
}

fn count_cache_bytes(files: &[RustupRepositoryCacheFile]) -> i64 {
    files
        .iter()
        .map(|file| file.size_bytes.unwrap_or_default())
        .sum()
}

/// 只累计字节数、不落盘的写入器，供预检估算元数据压缩体积。
#[derive(Default)]
struct CountingWriter {
    len: i64,
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.len = self.len.saturating_add(buf.len() as i64);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 按 JSONL 逐行写入压缩流，导出与预检共用，保证两者体积一致。
fn write_metadata_records<T: Serialize>(
    encoder: &mut impl Write,
    records: &[T],
) -> Result<(), AppError> {
    for record in records {
        let line = serde_json::to_vec(record).map_err(|error| {
            AppError::new(ErrorCode::RustupExportJsonInvalid).with_source(error)
        })?;
        encoder
            .write_all(&line)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        encoder
            .write_all(b"\n")
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    }
    Ok(())
}

/// 预检：只计算元数据条目的压缩字节数，不创建临时文件。
fn measure_metadata_file<T: Serialize>(records: &[T]) -> Result<i64, AppError> {
    let mut encoder =
        zstd::Encoder::new(CountingWriter::default(), ZSTD_METADATA_COMPRESSION_LEVEL)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    write_metadata_records(&mut encoder, records)?;
    let writer = encoder
        .finish()
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok(writer.len)
}

fn write_metadata_file<T: Serialize>(
    storage: &LocalStorage,
    prefix: &str,
    entry_path: &str,
    records: &[T],
) -> Result<RustupExportMetadataFile, AppError> {
    let temp_dir = storage.resolve(Path::new(METADATA_TMP_DIRECTORY))?;
    std::fs::create_dir_all(&temp_dir)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    let temp_path = temp_dir.join(format!("{prefix}{}.jsonl.zst", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), AppError> {
        let file = std::fs::File::create(&temp_path)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let mut encoder = zstd::Encoder::new(file, ZSTD_METADATA_COMPRESSION_LEVEL)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        write_metadata_records(&mut encoder, records)?;
        encoder
            .finish()
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp_path);
        return Err(error);
    }
    let size_bytes = file_size(&temp_path)?;
    Ok(RustupExportMetadataFile {
        entry_path: entry_path.to_owned(),
        temp_path,
        size_bytes,
    })
}

fn cleanup_metadata_files(entries: &[RustupExportMetadataFile]) {
    for entry in entries {
        let _ = std::fs::remove_file(&entry.temp_path);
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 导出计划查询失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(size_bytes: i64) -> RustupRepositoryExportBlob {
        RustupRepositoryExportBlob {
            entry_path: format!("blobs/dist/x/{size_bytes}.tar.xz"),
            source_path: PathBuf::from("/dev/null"),
            size_bytes,
        }
    }

    #[test]
    fn tar_entry_bytes_counts_header_and_padding() {
        // 空条目仍占一个头；内容按 512 向上取整后再加 512 字节头。
        assert_eq!(tar_entry_bytes(0), 512);
        assert_eq!(tar_entry_bytes(1), 1024);
        assert_eq!(tar_entry_bytes(512), 1024);
        assert_eq!(tar_entry_bytes(513), 1536);
        assert_eq!(tar_entry_bytes(-1), 512);
    }

    #[test]
    fn should_roll_volume_requires_a_blob_before_rolling() {
        let limit = 4096;
        // 还没有写入任何 blob 时不切卷，否则会产出空卷。
        assert!(!should_roll_volume(1024, 1024, 4096, limit));
        // 已写入 blob 且加上下一个条目与预留开销后超限才切卷。
        assert!(should_roll_volume(2048, 1024, 2048, limit));
        assert!(!should_roll_volume(1024, 1024, 1024, limit));
    }

    #[test]
    fn estimate_volume_count_matches_greedy_rolling() {
        let manifest = vec![0_u8; 1024];
        let metadata = vec![1024_i64, 512];
        // 头部 = 1536（1024 内容） + 1536（1024 内容） + 1024（512 内容） = 4096。
        assert_eq!(
            estimate_volume_count(&manifest, &metadata, &[], 4096),
            1,
            "只有头部时始终是一卷"
        );
        // 单个 2000 字节 blob 占 2560 字节：首卷头部已达 4096，写入后不切卷。
        assert_eq!(
            estimate_volume_count(&manifest, &metadata, &[blob(2000)], 4096),
            1
        );
        // 第二个 blob 必须新开一卷：5120 + 2560 + 1024 > 4096。
        assert_eq!(
            estimate_volume_count(&manifest, &metadata, &[blob(2000), blob(2000)], 4096),
            2
        );
    }

    #[test]
    fn estimate_volume_count_never_returns_zero() {
        assert_eq!(estimate_volume_count(&[], &[], &[], 1), 1);
    }
}
