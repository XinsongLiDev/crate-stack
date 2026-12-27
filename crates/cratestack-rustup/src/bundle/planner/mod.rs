//! rustup 仓库 v2 离线包导出计划器。
//!
//! 选定快照、写出 7 个 zstd JSONL 元数据
//! 临时文件、收集 blob 与缓存文件清单，并冻结成一份导出计划供写入器流式打包。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::{
    rustup_channel_pointer, rustup_package_file, rustup_release_version, rustup_snapshot,
    rustup_target_matrix,
};
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::sha256_cache::Sha256MtimeCache;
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
    RustupSnapshotBundleSnapshot, RustupVersionChainRule, RustupVersionChainSelection,
    RustupVersionChainSelector, SNAPSHOTS_METADATA_ENTRY, UPDATE_CACHE_BLOB_PREFIX,
    UPDATE_CACHE_METADATA_ENTRY, ZSTD_METADATA_COMPRESSION_LEVEL, file_digest,
    file_matches_archive_formats, is_safe_relative_path, normalize_archive_formats,
    normalize_storage_path, normalize_version_list, safe_filename, saturated_add,
    should_roll_volume, tar_entry_bytes, validate_v2_entry_path,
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
    pub fn with_config(self, config: &cratestack_config::Config) -> Self {
        let cache = Sha256MtimeCache::new(self.db.clone(), &config.local_scan)
            .with_storage_root(self.storage.root());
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
                ErrorCode::CargoExportRegistryLimitExceeded,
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
                        ErrorCode::CargoExportRegistryLimitExceeded,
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
                    return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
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
                        ErrorCode::CargoExportRegistryLimitExceeded,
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
                        ErrorCode::CargoExportRegistryLimitExceeded,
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
                    return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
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
        Some(_) => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
    }
}

/// 导出预检结果：只统计体积与数量，不产生制品。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

mod helpers;

use helpers::*;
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
