//! rustup 仓库 v2 导入：事务内元数据回填。

use std::collections::{HashMap, HashSet};

use sea_orm::QueryOrder;

use super::importer_parse::{
    compute_reusable_digest, find_snapshot_by_version_key, io_error, map_db_error, map_txn_error,
    open_archive, package_file_active, parse_archive, reusable_target, snapshot_identity,
};
use super::*;
use crate::bundle::saturated_add;

impl RustupRepositoryV2Importer {
    /// 在事务中回填快照、包文件、矩阵、发布目录与 channel 指针。
    pub(super) async fn persist(
        &self,
        plan: ImportPlan,
    ) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
        // 复用判定需要读取文件摘要（含 SHA-256 缓存回填），必须在写事务之外完成：
        // SQLite 的写事务持有唯一写锁，事务内再向缓存表写入会自锁（BUSY）。
        let reusable_digests = self.precompute_reusable_digests(&plan).await?;
        transaction_write(&self.db, move |txn| {
            Box::pin(async move { persist_in_transaction(txn, reusable_digests, plan).await })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 预先解析既有快照与包文件，并计算可复用文件的摘要。
    async fn precompute_reusable_digests(
        &self,
        plan: &ImportPlan,
    ) -> Result<HashMap<(i64, String), String>, AppError> {
        let mut snapshot_ids: BTreeMap<String, i64> = BTreeMap::new();
        for snapshot in &plan.snapshots {
            let record = &snapshot.record.snapshot;
            let version_key =
                snapshot_identity(record.requested_version.as_deref(), &record.version);
            if let Some(existing) = find_snapshot_by_version_key(&self.db, &version_key).await? {
                snapshot_ids.insert(snapshot.version.clone(), existing.id);
            }
        }
        let existing_files =
            preload_package_files(&self.db, &plan.package_files, &snapshot_ids).await?;
        let mut digests = HashMap::new();
        for item in &plan.package_files {
            let Some(&snapshot_id) = snapshot_ids.get(&item.snapshot_version) else {
                continue;
            };
            let key = (snapshot_id, item.file.upstream_url.clone());
            let Some(existing) = existing_files.get(&key) else {
                continue;
            };
            if reusable_target(existing, &item.file, &self.storage).is_none() {
                continue;
            }
            if let Some(digest) = compute_reusable_digest(
                existing.clone(),
                item.file.clone(),
                self.storage.clone(),
                self.sha256.as_ref(),
            )
            .await
            {
                digests.insert(key, digest);
            }
        }
        Ok(digests)
    }
}

async fn persist_in_transaction<C: ConnectionTrait>(
    txn: &C,
    mut reusable_digests: HashMap<(i64, String), String>,
    plan: ImportPlan,
) -> Result<Vec<RustupSnapshotImportResponse>, AppError> {
    let now = cratestack_common::time::now().fixed_offset();
    let mut order: Vec<String> = Vec::new();
    let mut snapshot_ids: BTreeMap<String, i64> = BTreeMap::new();
    for snapshot in &plan.snapshots {
        let id = upsert_bundle_snapshot(txn, snapshot, now).await?;
        if snapshot_ids.insert(snapshot.version.clone(), id).is_none() {
            order.push(snapshot.version.clone());
        }
    }
    // 多卷包的首卷携带快照元数据，后续卷只有 blob 与继承的包文件/矩阵记录。
    // 这些记录引用的快照已在首卷落库，需按键补齐，否则后续卷会跳过更新与计数刷新。
    let mut missing_snapshot_versions: BTreeSet<String> = BTreeSet::new();
    for item in &plan.package_files {
        if !snapshot_ids.contains_key(&item.snapshot_version) {
            missing_snapshot_versions.insert(item.snapshot_version.clone());
        }
    }
    for record in &plan.matrix {
        if !snapshot_ids.contains_key(&record.snapshot_version) {
            missing_snapshot_versions.insert(record.snapshot_version.clone());
        }
    }
    for version in missing_snapshot_versions {
        let version_key = snapshot_identity(None, &version);
        let existing = rustup_snapshot::Entity::find()
            .filter(
                sea_orm::Condition::any()
                    .add(rustup_snapshot::Column::VersionKey.eq(version_key))
                    .add(rustup_snapshot::Column::Version.eq(version.clone())),
            )
            .order_by(rustup_snapshot::Column::Id, sea_orm::Order::Asc)
            .one(txn)
            .await
            .map_err(map_db_error)?;
        if let Some(model) = existing {
            snapshot_ids.insert(version.clone(), model.id);
            order.push(version);
        }
    }
    let mut stats: BTreeMap<String, ImportStats> = BTreeMap::new();
    // 整批预取既有包文件、矩阵行与制品摘要，避免逐条查询（N+1）。
    let mut existing_files = preload_package_files(txn, &plan.package_files, &snapshot_ids).await?;
    let mut known_artifacts = preload_imported_artifacts(txn, &plan.package_files).await?;
    for item in &plan.package_files {
        let Some(&snapshot_id) = snapshot_ids.get(&item.snapshot_version) else {
            continue;
        };
        let entry = stats.entry(item.snapshot_version.clone()).or_default();
        // 用 get 而非 remove：同一批内重复条目仍要命中既有行，否则会撞唯一索引。
        let key = (snapshot_id, item.file.upstream_url.clone());
        let existing = existing_files.get(&key).cloned();
        let stored = upsert_bundle_package_file(
            txn,
            &mut reusable_digests,
            snapshot_id,
            &item.snapshot_version,
            &item.file,
            item.blob.as_ref(),
            existing,
            &mut known_artifacts,
            entry,
            now,
        )
        .await?;
        if let Some(model) = stored {
            existing_files.insert(key, model);
        }
    }
    let mut existing_matrix = preload_matrix(txn, &plan.matrix, &snapshot_ids).await?;
    for record in &plan.matrix {
        let Some(&snapshot_id) = snapshot_ids.get(&record.snapshot_version) else {
            continue;
        };
        let entry = stats.entry(record.snapshot_version.clone()).or_default();
        let key = matrix_key(snapshot_id, &record.entry);
        let existing = existing_matrix.get(&key).cloned();
        if let Some(model) =
            upsert_bundle_matrix_entry(txn, snapshot_id, &record.entry, existing, entry, now)
                .await?
        {
            existing_matrix.insert(key, model);
        }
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
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 仓库 v2 快照元数据不合法",
        ));
    }
    let version_key = snapshot_identity(record.requested_version.as_deref(), &record.version);
    let existing = find_snapshot_by_version_key(txn, &version_key).await?;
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

/// 单条查询语句里绑定的快照数量上限，避免超出数据库参数上限。
const SNAPSHOT_CHUNK: usize = 500;

/// 单条查询语句里绑定的摘要数量上限。
const SHA_CHUNK: usize = 500;

/// 预取本次导入涉及的既有包文件，键为 (snapshot_id, upstream_url)。
async fn preload_package_files<C: ConnectionTrait>(
    txn: &C,
    files: &[PackageFilePlan],
    snapshot_ids: &BTreeMap<String, i64>,
) -> Result<HashMap<(i64, String), rustup_package_file::Model>, AppError> {
    let mut map = HashMap::new();
    let snapshot_id_list: Vec<i64> = snapshot_ids
        .values()
        .copied()
        .collect::<std::collections::BTreeSet<i64>>()
        .into_iter()
        .collect();
    if snapshot_id_list.is_empty() || files.is_empty() {
        return Ok(map);
    }
    let urls: Vec<String> = files
        .iter()
        .map(|item| item.file.upstream_url.clone())
        .collect::<std::collections::BTreeSet<String>>()
        .into_iter()
        .collect();
    for snapshot_chunk in snapshot_id_list.chunks(SNAPSHOT_CHUNK) {
        for url_chunk in urls.chunks(SHA_CHUNK) {
            for model in rustup_package_file::Entity::find()
                .filter(rustup_package_file::Column::SnapshotId.is_in(snapshot_chunk.to_vec()))
                .filter(rustup_package_file::Column::UpstreamUrl.is_in(url_chunk.to_vec()))
                .all(txn)
                .await
                .map_err(map_db_error)?
            {
                map.insert((model.snapshot_id, model.upstream_url.clone()), model);
            }
        }
    }
    Ok(map)
}

/// 预取本次导入涉及的全部 rustup 制品摘要。
async fn preload_imported_artifacts<C: ConnectionTrait>(
    txn: &C,
    files: &[PackageFilePlan],
) -> Result<HashSet<String>, AppError> {
    let shas: Vec<String> = files
        .iter()
        .filter_map(|item| item.blob.as_ref())
        .map(|blob| blob.sha256.trim().to_ascii_lowercase())
        .filter(|sha| !sha.is_empty())
        .collect::<std::collections::BTreeSet<String>>()
        .into_iter()
        .collect();
    let mut known = HashSet::new();
    for chunk in shas.chunks(SHA_CHUNK) {
        for model in artifact::Entity::find()
            .filter(artifact::Column::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
            .filter(artifact::Column::Sha256.is_in(chunk.to_vec()))
            .all(txn)
            .await
            .map_err(map_db_error)?
        {
            known.insert(model.sha256.trim().to_ascii_lowercase());
        }
    }
    Ok(known)
}

/// 矩阵行的唯一键：(snapshot_id, host_triple, target_triple, component_name)。
type MatrixKey = (i64, String, String, String);

fn matrix_key(snapshot_id: i64, entry: &RustupSnapshotBundleMatrixEntry) -> MatrixKey {
    (
        snapshot_id,
        entry.host_triple.clone(),
        entry.target_triple.clone(),
        entry.component_name.clone(),
    )
}

/// 预取本次导入涉及的既有矩阵行。
async fn preload_matrix<C: ConnectionTrait>(
    txn: &C,
    records: &[RustupRepositoryV2MatrixEntryRecord],
    snapshot_ids: &BTreeMap<String, i64>,
) -> Result<HashMap<MatrixKey, rustup_target_matrix::Model>, AppError> {
    let mut map = HashMap::new();
    let snapshot_id_list: Vec<i64> = snapshot_ids
        .values()
        .copied()
        .collect::<std::collections::BTreeSet<i64>>()
        .into_iter()
        .collect();
    if snapshot_id_list.is_empty() || records.is_empty() {
        return Ok(map);
    }
    for chunk in snapshot_id_list.chunks(SNAPSHOT_CHUNK) {
        for model in rustup_target_matrix::Entity::find()
            .filter(rustup_target_matrix::Column::SnapshotId.is_in(chunk.to_vec()))
            .all(txn)
            .await
            .map_err(map_db_error)?
        {
            map.insert(
                (
                    model.snapshot_id,
                    model.host_triple.clone(),
                    model.target_triple.clone(),
                    model.component_name.clone(),
                ),
                model,
            );
        }
    }
    Ok(map)
}

// 参数与包文件表字段、复用摘要集合和事务上下文一一对应，拆结构体反而遮挡事务边界。
#[allow(clippy::too_many_arguments)]
async fn upsert_bundle_package_file<C: ConnectionTrait>(
    txn: &C,
    reusable_digests: &mut HashMap<(i64, String), String>,
    snapshot_id: i64,
    snapshot_version: &str,
    file: &RustupSnapshotBundleFile,
    blob: Option<&StoredObject>,
    existing: Option<rustup_package_file::Model>,
    known_artifacts: &mut HashSet<String>,
    stats: &mut ImportStats,
    now: DateTime<FixedOffset>,
) -> Result<Option<rustup_package_file::Model>, AppError> {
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
            return Ok(None);
        }
        let expected = normalize_hash(file.sha256.as_deref());
        let digest_key = (snapshot_id, file.upstream_url.clone());
        let reusable = expected.is_some()
            && reusable_digests
                .get(&digest_key)
                .is_some_and(|digest| Some(digest.as_str()) == expected.as_deref());
        if reusable {
            let mut active = package_file_active(Some(model), file, None, now);
            active.snapshot_id = Set(snapshot_id);
            let updated = active.update(txn).await.map_err(map_db_error)?;
            stats.reused_files += 1;
            stats.updated_metadata += 1;
            return Ok(Some(updated));
        }
    }
    let stored_model = match blob {
        Some(stored) => {
            let mut active = package_file_active(existing.as_ref(), file, Some(stored), now);
            active.snapshot_id = Set(snapshot_id);
            let model = match &existing {
                Some(_) => {
                    let updated = active.update(txn).await.map_err(map_db_error)?;
                    stats.updated_metadata += 1;
                    updated
                }
                None => active.insert(txn).await.map_err(map_db_error)?,
            };
            register_imported_artifact(
                txn,
                Some(file.package_name.as_str()),
                Some(snapshot_version),
                &file.file_name,
                stored,
                known_artifacts,
                now,
            )
            .await?;
            reusable_digests.insert(
                (snapshot_id, file.upstream_url.clone()),
                stored.sha256.trim().to_ascii_lowercase(),
            );
            stats.imported_files += 1;
            model
        }
        None => {
            let mut active = package_file_active(existing.as_ref(), file, None, now);
            active.snapshot_id = Set(snapshot_id);
            let model = match &existing {
                Some(_) => active.update(txn).await.map_err(map_db_error)?,
                None => active.insert(txn).await.map_err(map_db_error)?,
            };
            let downloaded = existing
                .as_ref()
                .is_some_and(|model| model.status == PACKAGE_FILE_STATUS_DOWNLOADED);
            if downloaded {
                stats.reused_files += 1;
            } else {
                stats.metadata_only_files += 1;
            }
            stats.updated_metadata += 1;
            model
        }
    };
    Ok(Some(stored_model))
}

/// 在调用方事务内登记 rustup 制品。
///
/// `known_artifacts` 是调用方预取的既有摘要集合，命中即跳过，避免逐条查询。
async fn register_imported_artifact<C: ConnectionTrait>(
    txn: &C,
    package_name: Option<&str>,
    package_version: Option<&str>,
    file_name: &str,
    stored: &StoredObject,
    known_artifacts: &mut HashSet<String>,
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    let sha256 = stored.sha256.trim().to_ascii_lowercase();
    if sha256.is_empty() || known_artifacts.contains(&sha256) {
        return Ok(());
    }
    let active = artifact::ActiveModel {
        kind: Set(ARTIFACT_KIND_RUSTUP_FILE),
        source: Set(ARTIFACT_SOURCE_SYNC),
        package_name: Set(package_name.map(str::to_owned)),
        package_version: Set(package_version.map(str::to_owned)),
        file_name: Set(file_name.to_owned()),
        storage_path: Set(normalize_storage_path(&stored.relative_path)),
        size_bytes: Set(
            i64::try_from(stored.size).map_err(|_| AppError::new(ErrorCode::InternalError))?
        ),
        sha256: Set(sha256.clone()),
        content_type: Set(Some(RUSTUP_CONTENT_TYPE.to_owned())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(txn).await.map_err(map_db_error)?;
    known_artifacts.insert(sha256);
    Ok(())
}

async fn upsert_bundle_matrix_entry<C: ConnectionTrait>(
    txn: &C,
    snapshot_id: i64,
    entry: &RustupSnapshotBundleMatrixEntry,
    existing: Option<rustup_target_matrix::Model>,
    stats: &mut ImportStats,
    now: DateTime<FixedOffset>,
) -> Result<Option<rustup_target_matrix::Model>, AppError> {
    match existing {
        Some(model) => {
            let mut active: rustup_target_matrix::ActiveModel = model.into();
            active.component_kind = Set(entry.component_kind.clone());
            active.available = Set(entry.available.unwrap_or(false));
            active.updated_at = Set(now);
            let updated = active.update(txn).await.map_err(map_db_error)?;
            stats.updated_metadata += 1;
            Ok(Some(updated))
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
            let inserted = active.insert(txn).await.map_err(map_db_error)?;
            Ok(Some(inserted))
        }
    }
}

async fn upsert_release_catalog<C: ConnectionTrait>(
    txn: &C,
    entries: &[RustupReleaseCatalogEntryRecord],
    now: DateTime<FixedOffset>,
) -> Result<(), AppError> {
    // 整批取回已有发布目录与快照，避免逐条查询（N+1）。
    let versions: Vec<String> = entries
        .iter()
        .map(|entry| entry.version.trim().to_owned())
        .filter(|version| !version.is_empty())
        .collect();
    let mut existing: HashMap<String, rustup_release_version::Model> = HashMap::new();
    let mut manifest_by_version: HashMap<String, Option<String>> = HashMap::new();
    if !versions.is_empty() {
        for model in rustup_release_version::Entity::find()
            .filter(rustup_release_version::Column::Version.is_in(versions.clone()))
            .all(txn)
            .await
            .map_err(map_db_error)?
        {
            existing.insert(model.version.clone(), model);
        }
        for model in rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::Version.is_in(versions))
            .all(txn)
            .await
            .map_err(map_db_error)?
        {
            manifest_by_version.insert(model.version.clone(), model.manifest_path);
        }
    }
    for entry in entries {
        let version = entry.version.trim();
        if version.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "rustup 仓库发布目录条目不合法",
            ));
        }
        let imported_manifest = manifest_by_version
            .get(version)
            .cloned()
            .flatten()
            .and_then(|value| trim_to_none(Some(value.as_str())));
        let manifest_path = imported_manifest
            .or_else(|| trim_to_none(Some(entry.manifest_path.as_str())))
            .unwrap_or_else(|| format!("channel-rust-{version}.toml"));
        let channel = trim_to_none(Some(entry.channel.as_str()))
            .unwrap_or_else(|| VERSION_CHANNEL.to_owned());
        let source =
            trim_to_none(Some(entry.source.as_str())).unwrap_or_else(|| "import".to_owned());
        match existing.get(version).cloned() {
            Some(model) => {
                let mut active: rustup_release_version::ActiveModel = model.into();
                active.channel = Set(channel);
                active.release_date = Set(entry.release_date.clone());
                active.announcement_url = Set(entry.announcement_url.clone());
                active.manifest_path = Set(manifest_path);
                active.available = Set(entry.available);
                active.source = Set(source);
                active.updated_at = Set(now);
                let model = active.update(txn).await.map_err(map_db_error)?;
                existing.insert(model.version.clone(), model);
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
                let model = active.insert(txn).await.map_err(map_db_error)?;
                existing.insert(model.version.clone(), model);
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
    // 整批取回快照与已有指针，避免逐条查询（N+1）。
    let versions: Vec<String> = entries
        .iter()
        .map(|entry| entry.version.trim().to_owned())
        .filter(|version| !version.is_empty())
        .collect();
    let mut snapshots: HashMap<String, rustup_snapshot::Model> = HashMap::new();
    if !versions.is_empty() {
        for model in rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::Version.is_in(versions))
            .order_by_asc(rustup_snapshot::Column::Id)
            .all(txn)
            .await
            .map_err(map_db_error)?
        {
            snapshots.entry(model.version.clone()).or_insert(model);
        }
    }
    let mut existing: HashMap<String, rustup_channel_pointer::Model> = HashMap::new();
    for model in rustup_channel_pointer::Entity::find()
        .all(txn)
        .await
        .map_err(map_db_error)?
    {
        existing.insert(model.channel.clone(), model);
    }
    for entry in entries {
        if entry.channel.trim().is_empty() || entry.version.trim().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "rustup 仓库 channel 指针条目不合法",
            ));
        }
        let Some(snapshot) = snapshots.get(entry.version.trim()).cloned() else {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "rustup 仓库 channel 指针缺少对应快照",
            ));
        };
        let channel = normalize_supported_channel(&entry.channel)?;
        match existing.get(channel.as_str()).cloned() {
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
                let model = active.update(txn).await.map_err(map_db_error)?;
                existing.insert(model.channel.clone(), model);
            }
            None => {
                let active = rustup_channel_pointer::ActiveModel {
                    channel: Set(channel.clone()),
                    version: Set(snapshot.version.clone()),
                    snapshot_id: Set(snapshot.id),
                    status: Set(entry.status),
                    manifest_path: Set(snapshot.manifest_path.clone()),
                    description: Set(entry.description.clone()),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                let model = active.insert(txn).await.map_err(map_db_error)?;
                existing.insert(model.channel.clone(), model);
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
            ErrorCode::CargoExportFileNameInvalid,
            "rustup channel 不能为空",
        ));
    }
    if !crate::channel_service::SUPPORTED_CHANNELS.contains(&normalized.as_str()) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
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
    .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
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
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    if manifest.total_volumes <= 0 || manifest.max_volume_size_bytes <= 0 {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 仓库多卷 manifest 取值不合法",
        ));
    }
    if manifest.volumes.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 仓库多卷 manifest 缺少卷列表",
        ));
    }
    if i32::try_from(manifest.volumes.len()).ok() != Some(manifest.total_volumes) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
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
                ErrorCode::CargoExportFileNameInvalid,
                "rustup 仓库多卷 manifest 条目不合法",
            ));
        }
        if !is_safe_export_file_name(&volume.file_name)
            || !indexes.insert(volume.volume_index)
            || !names.insert(volume.file_name.clone())
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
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
        && i64::try_from(expected.len()).ok() != Some(manifest.counts.blob_files)
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let mut observed: BTreeSet<String> = BTreeSet::new();
    let mut observed_bytes = 0_i64;
    for (position, plan) in plans.iter().enumerate() {
        // 多卷导出的头部只写在首卷：后续卷不带 manifest 与元数据是正常形态，
        // 只要它携带的 blob 都在首卷声明的集合内即可。
        let headless = position > 0 && plan.manifest.is_none() && plan.metadata_entries.is_empty();
        if position > 0 && !headless && plan.manifest != first.manifest {
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        if position > 0
            && !headless
            && (plan.metadata_entries != first.metadata_entries || plan.expected_blobs != expected)
        {
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        for entry in &plan.blob_entries {
            if !observed.insert(entry.clone()) {
                return Err(AppError::with_message(
                    ErrorCode::CargoOwnerLast,
                    format!("rustup 仓库多卷重复包含 blob: {entry}"),
                ));
            }
        }
        observed_bytes = saturated_add(observed_bytes, plan.blob_bytes);
    }
    if observed != expected {
        let missing: Vec<String> = expected.difference(&observed).cloned().collect();
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            format!("rustup 仓库多卷缺少 blob 条目: {}", missing.join(", ")),
        ));
    }
    if let Some(manifest) = first.manifest.as_ref()
        && manifest.counts.blob_bytes != observed_bytes
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(())
}

/// 将上传的分卷映射为清单顺序的本地路径。
///
/// 兼容旧客户端对分卷文件名的严格要求，同时支持改名上传：
/// 1. 优先按上传文件 basename 与清单 `volumes[].fileName` 精确匹配；
/// 2. 未精确匹配时按内容 SHA-256 匹配清单中唯一未占用的分卷，摘要命中多个候选直接拒绝；
/// 3. 仍无法匹配时，按上传顺序与剩余分卷的 `volumeIndex` 升序一一配对，并严格校验大小与 SHA-256。
///
/// 任何分卷最多被占用一次，缺少清单声明的分卷返回 `40004`。
fn resolve_multi_volume_paths(
    manifest: &RustupRepositoryV2MultiVolumeManifest,
    volume_paths: &[(String, PathBuf)],
    verify_volumes: bool,
) -> Result<Vec<PathBuf>, AppError> {
    let total = manifest.volumes.len();
    let mut slots: Vec<Option<usize>> = vec![None; total];
    let mut occupied = vec![false; total];
    let mut matched = vec![false; volume_paths.len()];
    let mut digests: Vec<Option<(i64, String)>> = vec![None; volume_paths.len()];
    let mut by_name: HashMap<&str, usize> = HashMap::with_capacity(total);
    for (position, volume) in manifest.volumes.iter().enumerate() {
        by_name.insert(volume.file_name.trim(), position);
    }
    // 1. 精确 basename 匹配优先，保持既有客户端的匹配结果不变。
    for (upload_index, (raw_name, _)) in volume_paths.iter().enumerate() {
        let name = raw_name.trim();
        let Some(&position) = by_name.get(name) else {
            continue;
        };
        if occupied[position] {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("rustup 仓库多卷重复上传分卷: {name}"),
            ));
        }
        occupied[position] = true;
        slots[position] = Some(upload_index);
        matched[upload_index] = true;
    }
    // 2. 按内容摘要匹配唯一未占用的分卷。
    for (upload_index, (raw_name, path)) in volume_paths.iter().enumerate() {
        if matched[upload_index] {
            continue;
        }
        let name = raw_name.trim();
        let digest = file_digest(path)?;
        let mut candidates = manifest
            .volumes
            .iter()
            .enumerate()
            .filter(|(position, volume)| {
                !occupied[*position] && volume.sha256.trim().eq_ignore_ascii_case(digest.1.as_str())
            })
            .map(|(position, _)| position);
        match (candidates.next(), candidates.next()) {
            (Some(position), None) => {
                let expected = &manifest.volumes[position];
                if digest.0 != expected.size_bytes {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("rustup 仓库多卷大小与清单不一致: {name}"),
                    ));
                }
                occupied[position] = true;
                slots[position] = Some(upload_index);
                matched[upload_index] = true;
            }
            (Some(_), Some(_)) => {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 仓库多卷内容摘要命中多个候选分卷: {name}"),
                ));
            }
            (None, _) => {
                if manifest
                    .volumes
                    .iter()
                    .enumerate()
                    .any(|(position, volume)| {
                        occupied[position]
                            && volume.sha256.trim().eq_ignore_ascii_case(digest.1.as_str())
                    })
                {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("rustup 仓库多卷重复上传分卷内容: {name}"),
                    ));
                }
            }
        }
        digests[upload_index] = Some(digest);
    }
    // 3. 上传顺序兜底：按 volumeIndex 升序配对剩余分卷，并做严格校验避免误匹配。
    let mut remaining_volumes: Vec<usize> =
        (0..total).filter(|position| !occupied[*position]).collect();
    remaining_volumes.sort_by_key(|position| manifest.volumes[*position].volume_index);
    let remaining_uploads: Vec<usize> = (0..volume_paths.len())
        .filter(|upload_index| !matched[*upload_index])
        .collect();
    if remaining_uploads.len() != remaining_volumes.len() {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    for (upload_index, position) in remaining_uploads.into_iter().zip(remaining_volumes) {
        if occupied[position] {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "rustup 仓库多卷重复占用分卷",
            ));
        }
        let name = volume_paths[upload_index].0.trim();
        let digest = match digests[upload_index].take() {
            Some(value) => value,
            None => file_digest(&volume_paths[upload_index].1)?,
        };
        let expected = &manifest.volumes[position];
        if digest.0 != expected.size_bytes || !digest.1.eq_ignore_ascii_case(expected.sha256.trim())
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("rustup 仓库多卷内容与清单不匹配: {name}"),
            ));
        }
        occupied[position] = true;
        slots[position] = Some(upload_index);
        digests[upload_index] = Some(digest);
    }
    let mut ordered = Vec::with_capacity(total);
    let mut missing = Vec::new();
    for (position, volume) in manifest.volumes.iter().enumerate() {
        let Some(upload_index) = slots[position] else {
            missing.push(volume.file_name.trim().to_owned());
            continue;
        };
        let (raw_name, path) = &volume_paths[upload_index];
        if verify_volumes {
            let digest = match digests[upload_index].take() {
                Some(value) => value,
                None => file_digest(path)?,
            };
            if digest.0 != volume.size_bytes || !digest.1.eq_ignore_ascii_case(volume.sha256.trim())
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!(
                        "rustup 仓库多卷大小或 SHA-256 校验失败: {}",
                        raw_name.trim()
                    ),
                ));
            }
        }
        ordered.push(path.to_path_buf());
    }
    if !missing.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            format!("rustup 仓库多卷缺少清单声明的分卷: {}", missing.join(", ")),
        ));
    }
    Ok(ordered)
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
    let manifest: RustupRepositoryV2MultiVolumeManifest = serde_json::from_slice(&bytes)
        .map_err(|error| AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error))?;
    validate_multi_volume_manifest(&manifest)?;
    let expected_total = usize::try_from(manifest.total_volumes).ok();
    if expected_total != Some(volume_paths.len()) {
        if expected_total.is_some_and(|total| volume_paths.len() < total) {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                format!(
                    "rustup 仓库多卷缺少清单声明的分卷: 期望 {} 卷，实际 {} 卷",
                    manifest.total_volumes,
                    volume_paths.len()
                ),
            ));
        }
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!(
                "rustup 仓库多卷数量超出清单声明: 期望 {} 卷，实际 {} 卷",
                manifest.total_volumes,
                volume_paths.len()
            ),
        ));
    }
    for (name, path) in volume_paths {
        if !path.is_file() {
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "rustup 仓库多卷文件名不合法",
            ));
        }
    }
    let ordered = resolve_multi_volume_paths(&manifest, volume_paths, verify_volumes)?;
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
