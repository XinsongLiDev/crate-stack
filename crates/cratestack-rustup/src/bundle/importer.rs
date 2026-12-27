//! rustup 仓库 v2 离线包导入器。
//!
//! 本模块实现 RustupRepositoryV2Importer 与 `RustupSnapshotImportWriter`：先流式解析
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
use crate::digest::normalize_hash;
use crate::path::{DIST_CACHE_ROOT, dist_cache_path};
use crate::registry::{
    ARTIFACT_KIND_RUSTUP_FILE, ARTIFACT_SOURCE_SYNC, PARTIAL_FAILURE_MESSAGE, RUSTUP_CONTENT_TYPE,
    SNAPSHOT_STATUS_FAILED,
};
use crate::snapshot_sync::SNAPSHOT_MODE_METADATA;
use chrono::{DateTime, FixedOffset};
use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::{
    artifact, rustup_channel_pointer, rustup_package_file, rustup_release_version, rustup_snapshot,
    rustup_target_matrix,
};
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    Set,
};

mod importer_parse;
mod importer_persist;

use importer_parse::{open_archive, parse_archive};
use importer_persist::{import_multi_volume_sync, merge_response};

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
pub(super) struct ImportPlan {
    snapshots: Vec<SnapshotPlan>,
    package_files: Vec<PackageFilePlan>,
    /// (snapshot_version, file.path) -> package_files 下标，避免 blob 回填时线性扫描。
    package_file_index: std::collections::HashMap<(String, Option<String>), usize>,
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
pub(super) struct SnapshotPlan {
    version: String,
    record: RustupRepositoryV2SnapshotRecord,
    manifest_stored: Option<StoredObject>,
}

/// 单个包文件的导入计划。
#[derive(Debug, Clone)]
pub(super) struct PackageFilePlan {
    snapshot_version: String,
    file: RustupSnapshotBundleFile,
    blob: Option<StoredObject>,
}

/// 导入统计。
#[derive(Debug, Clone, Default)]
pub(super) struct ImportStats {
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

/// 导入进度回调：参数为「已完成卷数」与「总卷数」。
pub type ImportProgressFn = std::sync::Arc<dyn Fn(i64, i64) + Send + Sync>;

/// rustup 仓库 v2 导入服务。
#[derive(Clone)]
pub struct RustupRepositoryV2Importer {
    db: DatabaseConnection,
    storage: LocalStorage,
    progress: Option<ImportProgressFn>,
    capacity: Option<cratestack_config::ImportCapacityConfig>,
    /// 复用判定用的 SHA-256 摘要缓存；未注入时逐文件现算。
    sha256: Option<cratestack_platform::sha256_cache::Sha256MtimeCache>,
}

impl std::fmt::Debug for RustupRepositoryV2Importer {
    /// 进度回调不可打印，只列结构与是否注入预检配置。
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RustupRepositoryV2Importer")
            .field("has_progress", &self.progress.is_some())
            .field("capacity", &self.capacity)
            .field("has_sha256_cache", &self.sha256.is_some())
            .finish()
    }
}

impl RustupRepositoryV2Importer {
    /// 构造导入服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self {
            db,
            storage,
            progress: None,
            capacity: None,
            sha256: None,
        }
    }

    /// 注入导入进度回调；多卷导入按卷上报。
    pub fn with_progress(mut self, progress: Option<ImportProgressFn>) -> Self {
        self.progress = progress;
        self
    }

    /// 注入导入磁盘预检配置；未注入时跳过预检。
    pub fn with_capacity(
        mut self,
        capacity: Option<cratestack_config::ImportCapacityConfig>,
    ) -> Self {
        self.capacity = capacity;
        self
    }

    /// 按配置注入 SHA-256 摘要缓存。
    ///
    /// 导入复用判定要确认既有包文件内容仍与包内摘要一致。缓存按 mtime + size
    /// 记录，重复导入同一批文件时不再整读磁盘；未注入时逐文件现算。
    pub fn with_config(mut self, config: &cratestack_config::Config) -> Self {
        self.sha256 = Some(
            cratestack_platform::sha256_cache::Sha256MtimeCache::new(
                self.db.clone(),
                &config.local_scan,
            )
            .with_storage_root(self.storage.root()),
        );
        self
    }

    /// 注入调用方共享的 SHA-256 摘要缓存。
    #[must_use]
    pub fn with_sha256_cache(
        mut self,
        cache: cratestack_platform::sha256_cache::Sha256MtimeCache,
    ) -> Self {
        self.sha256 = Some(cache);
        self
    }

    /// 上报导入进度；未注入回调时为空操作。
    fn report_progress(&self, completed: i64, total: i64) {
        if let Some(callback) = self.progress.as_ref() {
            callback(completed, total);
        }
    }

    /// 导入前检查目标磁盘可用空间。
    ///
    /// 包里是压缩过的 tar，落盘后是解压后的 blob，峰值按安全系数放大估算。
    async fn ensure_capacity(&self, expected_bytes: i64) -> Result<(), AppError> {
        let Some(config) = self.capacity.as_ref() else {
            return Ok(());
        };
        cratestack_infra::storage::ensure_import_capacity(
            &self.storage.root(),
            expected_bytes,
            config,
        )
        .await
    }

    /// 导入单卷 v2 包。
    ///
    /// `selection.promote_channels` 非空时，导入完成后按顺序尝试提升到这些 channel；
    /// 提升属于尽力而为：目标 channel 已有同版本或更新版本时跳过，失败只记录日志，
    /// 实际提升结果见响应中的 `promotedChannels`。
    pub async fn import_bundle(
        &self,
        path: PathBuf,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        let path_for_metadata = path.clone();
        let declared_bytes = tokio::task::spawn_blocking(move || {
            std::fs::metadata(&path_for_metadata)
                .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX))
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        self.ensure_capacity(declared_bytes).await?;
        let storage = self.storage.clone();
        let parse_selection = selection.clone();
        let (plan, _) = tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&path)?;
            parse_archive(&storage, &mut archive, parse_selection.as_ref(), true, None)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let mut responses = self.persist(plan).await?;
        self.apply_promotions(&mut responses, selection.as_ref())
            .await?;
        Ok(responses)
    }

    /// 导入多卷 v2 包。
    ///
    /// 分卷来自外部上传，导入前会逐卷重算 SHA-256 校验。
    pub async fn import_multi_volume(
        &self,
        manifest_path: PathBuf,
        volume_paths: Vec<(String, PathBuf)>,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        self.import_multi_volume_inner(manifest_path, volume_paths, selection, true)
            .await
    }

    /// 导入已上传会话的分卷。
    ///
    /// 分卷在上传阶段（整卷直传或分片合并）已经校验过大小与 SHA-256，
    /// 这里跳过重复的整卷摘要，避免 20 GB 级包多算一遍。
    pub async fn import_upload_session_volumes(
        &self,
        manifest_path: PathBuf,
        volume_paths: Vec<(String, PathBuf)>,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        self.import_multi_volume_inner(manifest_path, volume_paths, selection, false)
            .await
    }

    async fn import_multi_volume_inner(
        &self,
        manifest_path: PathBuf,
        volume_paths: Vec<(String, PathBuf)>,
        selection: Option<RustupRepositoryImportSelection>,
        verify_volumes: bool,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        if !matches!(
            tokio::fs::metadata(&manifest_path).await,
            Ok(metadata) if metadata.is_file()
        ) {
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        if volume_paths.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportRegistryLimitExceeded,
                "rustup 仓库多卷导入缺少卷文件",
            ));
        }
        let paths_for_metadata: Vec<PathBuf> =
            volume_paths.iter().map(|(_, path)| path.clone()).collect();
        let lengths = tokio::task::spawn_blocking(move || {
            paths_for_metadata
                .iter()
                .map(|path| {
                    std::fs::metadata(path)
                        .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX))
                        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))
                })
                .collect::<Result<Vec<i64>, AppError>>()
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let volume_bytes = lengths
            .into_iter()
            .fold(0_i64, |sum, len| sum.saturating_add(len));
        self.ensure_capacity(volume_bytes).await?;
        let storage = self.storage.clone();
        let parse_selection = selection.clone();
        let plans = tokio::task::spawn_blocking(move || {
            import_multi_volume_sync(
                &storage,
                &manifest_path,
                &volume_paths,
                parse_selection.as_ref(),
                verify_volumes,
            )
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let total = i64::try_from(plans.len()).unwrap_or(i64::MAX);
        let mut merged: Vec<RustupSnapshotImportResponse> = Vec::new();
        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        let mut done = 0_i64;
        for (position, plan) in plans.into_iter().enumerate() {
            // 每卷一个独立事务，失败时前面的卷已经落库；把进度写进错误消息，
            // 让调用方知道重试必须从完整包开始，而不是接着上次继续。
            let persisted = self.persist(plan).await.map_err(|error| {
                AppError::with_message(
                    error.code(),
                    format!(
                        "第 {} 卷导入失败（共 {} 卷，已完成 {} 卷导入）: {}",
                        position + 1,
                        total,
                        done,
                        error.message()
                    ),
                )
            })?;
            for response in persisted {
                match index.get(&response.version) {
                    Some(position) => merge_response(&mut merged[*position], &response),
                    None => {
                        index.insert(response.version.clone(), merged.len());
                        merged.push(response);
                    }
                }
            }
            done = i64::try_from(position + 1).unwrap_or(i64::MAX);
            self.report_progress(done, total);
        }
        self.apply_promotions(&mut merged, selection.as_ref())
            .await?;
        Ok(merged)
    }

    /// 按导入选择里的 promoteChannels 尽力提升，并回填实际成功的 channel。
    async fn apply_promotions(
        &self,
        responses: &mut [RustupSnapshotImportResponse],
        selection: Option<&RustupRepositoryImportSelection>,
    ) -> Result<(), AppError> {
        let Some(selection) = selection else {
            return Ok(());
        };
        let channels = crate::channel_service::normalize_channels(&selection.promote_channels)?;
        if channels.is_empty() {
            return Ok(());
        }
        let service = crate::channel_service::RustupChannelService::for_promotion(
            self.db.clone(),
            self.storage.clone(),
        );
        for response in responses.iter_mut() {
            for channel in &channels {
                match service
                    .promote_if_newer(response.snapshot_id, channel)
                    .await
                {
                    Ok(Some(_)) => response.promoted_channels.push(channel.clone()),
                    Ok(None) => {}
                    Err(error) => tracing::warn!(
                        snapshot_id = response.snapshot_id,
                        version = %response.version,
                        channel = %channel,
                        error = %error,
                        "导入后自动提升 channel 失败"
                    ),
                }
            }
        }
        Ok(())
    }
}
