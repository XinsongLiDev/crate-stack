//! rustup 仓库 v2 导入：事务内元数据回填。

use super::importer_parse::{
    find_snapshot_by_version_key, io_error, is_reusable_downloaded_file_async, map_db_error,
    map_txn_error, open_archive, package_file_active, parse_archive, snapshot_identity,
};
use super::*;
use crate::bundle::saturated_add;

impl RustupRepositoryV2Importer {
    /// 在事务中回填快照、包文件、矩阵、发布目录与 channel 指针。
    pub(super) async fn persist(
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
        let id = upsert_bundle_snapshot(txn, snapshot, now).await?;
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
    reconcile_promoted_channels(txn, now).await?;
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
            promoted_channels: Vec::new(),
        });
    }
    Ok(responses)
}

/// 新建或更新快照行，返回快照主键。
async fn upsert_bundle_snapshot<C: ConnectionTrait>(
    txn: &C,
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
        active.manifest_path = Set(Some(normalize_storage_path(&stored.relative_path)));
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
        if is_reusable_downloaded_file_async(model.clone(), file.clone(), storage.clone()).await {
            let mut active = package_file_active(Some(model), file, None, now);
            active.snapshot_id = Set(snapshot_id);
            active.update(txn).await.map_err(map_db_error)?;
            stats.reused_files += 1;
            stats.updated_metadata += 1;
            return Ok(());
        }
    }
    match blob {
        Some(stored) => {
            let mut active = package_file_active(existing.as_ref(), file, Some(stored), now);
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
            let mut active = package_file_active(existing.as_ref(), file, None, now);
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
        storage_path: Set(normalize_storage_path(&stored.relative_path)),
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
            Some(model)
                if crate::channel_service::version_is_newer(&model.version, &snapshot.version) =>
            {
                // 导入旧包不得把本地 channel 指针回退到更旧版本。
                tracing::warn!(
                    channel = %channel,
                    package_version = %snapshot.version,
                    current_version = %model.version,
                    "rustup 导入跳过更旧的 channel 指针"
                );
            }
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

/// 按本地 channel 指针校准快照的提升标记。
///
/// 包里携带的 `promoted_channel` 可能来自更旧的导出，导入后必须与真实指针保持一致，
/// 否则快照列表与再次导出都会带上错误的提升状态。
async fn reconcile_promoted_channels<C: ConnectionTrait>(
    txn: &C,
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    // 只有「已提升」的指针才算数，ready 指针不代表快照被提升。
    let pointers = rustup_channel_pointer::Entity::find()
        .filter(
            rustup_channel_pointer::Column::Status
                .eq(crate::channel_service::POINTER_STATUS_PROMOTED),
        )
        .all(txn)
        .await
        .map_err(map_db_error)?;
    let targets: BTreeMap<&str, i64> = pointers
        .iter()
        .map(|pointer| (pointer.channel.as_str(), pointer.snapshot_id))
        .collect();
    let rows = rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::PromotedChannel.is_not_null())
        .all(txn)
        .await
        .map_err(map_db_error)?;
    for row in rows {
        let current = row.promoted_channel.clone().unwrap_or_default();
        if targets.get(current.as_str()) == Some(&row.id) {
            continue;
        }
        let mut active: rustup_snapshot::ActiveModel = row.into();
        active.promoted_channel = Set(None);
        active.release_status = Set(Some(RELEASE_STATUS_READY));
        active.updated_at = Set(now);
        active.update(txn).await.map_err(map_db_error)?;
    }
    for (channel, snapshot_id) in targets {
        let Some(row) = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(txn)
            .await
            .map_err(map_db_error)?
        else {
            continue;
        };
        if row.promoted_channel.as_deref() == Some(channel) {
            continue;
        }
        if row.promoted_channel.is_some() {
            // 一个快照只能记录一个 channel；已被其他 channel 占用时不覆盖。
            continue;
        }
        let mut active: rustup_snapshot::ActiveModel = row.into();
        active.promoted_channel = Set(Some(channel.to_owned()));
        active.release_status = Set(Some(RELEASE_STATUS_READY));
        active.updated_at = Set(now);
        active.update(txn).await.map_err(map_db_error)?;
    }
    Ok(())
}

/// 只允许 stable、beta、nightly。
pub(super) fn normalize_supported_channel(value: &str) -> Result<String, AppError> {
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
        total_bytes = saturated_add(total_bytes, file.size_bytes);
        if file.status == PACKAGE_FILE_STATUS_DOWNLOADED {
            downloaded_files += 1;
            downloaded_bytes = saturated_add(downloaded_bytes, file.size_bytes);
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

pub(super) fn merge_response(
    left: &mut RustupSnapshotImportResponse,
    right: &RustupSnapshotImportResponse,
) {
    if right.snapshot_id != 0 {
        left.snapshot_id = right.snapshot_id;
    }
    left.imported_files += right.imported_files;
    left.skipped_files += right.skipped_files;
    left.reused_files += right.reused_files;
    left.metadata_only_files += right.metadata_only_files;
    left.updated_metadata += right.updated_metadata;
    left.duplicate_files += right.duplicate_files;
    for channel in &right.promoted_channels {
        if !left.promoted_channels.contains(channel) {
            left.promoted_channels.push(channel.clone());
        }
    }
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
        // 多卷导出的头部只写在首卷：后续卷不带 manifest 与元数据是正常形态，
        // 只要它携带的 blob 都在首卷声明的集合内即可。
        let headless = position > 0 && plan.manifest.is_none() && plan.metadata_entries.is_empty();
        if position > 0 && !headless && plan.manifest != first.manifest {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2VolumeMetadataMismatch,
            ));
        }
        if position > 0
            && !headless
            && (plan.metadata_entries != first.metadata_entries || plan.expected_blobs != expected)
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
        observed_bytes = saturated_add(observed_bytes, plan.blob_bytes);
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

/// 解析多卷包。
///
/// `verify_volumes` 为 true 时逐卷重算大小与 SHA-256，用于外部上传的分卷；
/// 走上传会话时卷在落盘阶段已经校验过，传 false 省掉一遍整卷读盘。
pub(super) fn import_multi_volume_sync(
    storage: &LocalStorage,
    manifest_path: &Path,
    volume_paths: &[(String, PathBuf)],
    selection: Option<&RustupRepositoryImportSelection>,
    verify_volumes: bool,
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
        if verify_volumes {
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
        }
        ordered.push(path.to_path_buf());
    }
    // 首卷写头部，后续卷只有 blob：把首卷得到的 blob 索引继续传给后续卷。
    let mut plans = Vec::new();
    let mut inherited: Option<BTreeMap<String, BlobTarget>> = None;
    for path in &ordered {
        let mut archive = open_archive(path)?;
        let (plan, expectations) =
            parse_archive(storage, &mut archive, selection, false, inherited.as_ref())?;
        inherited = Some(expectations);
        plans.push(plan);
    }
    validate_multi_volume_plans(&plans)?;
    Ok(plans)
}
