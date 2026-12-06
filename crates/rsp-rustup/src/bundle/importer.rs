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
    ///
    /// `selection.promote_channels` 非空时，导入完成后按顺序尝试提升到这些 channel；
    /// 提升属于尽力而为：目标 channel 已有同版本或更新版本时跳过，失败只记录日志，
    /// 实际提升结果见响应中的 `promotedChannels`。
    pub async fn import_bundle(
        &self,
        path: PathBuf,
        selection: Option<RustupRepositoryImportSelection>,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        let storage = self.storage.clone();
        let parse_selection = selection.clone();
        let plan = tokio::task::spawn_blocking(move || {
            let mut archive = open_archive(&path)?;
            parse_archive(&storage, &mut archive, parse_selection.as_ref(), true)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let mut responses = self.persist(plan).await?;
        self.apply_promotions(&mut responses, selection.as_ref())
            .await?;
        Ok(responses)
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
        let parse_selection = selection.clone();
        let plans = tokio::task::spawn_blocking(move || {
            import_multi_volume_sync(
                &storage,
                &manifest_path,
                &volume_paths,
                parse_selection.as_ref(),
            )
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
