//! rustup 本地扫描：快照统计与存储对账。
//!
//! 刷新快照统计、恢复 rolling channel 指针，并对账正式存储中的制品文件。

use super::*;
use sea_orm::sea_query::Expr;

use crate::channel_scope::CHANNEL_SCOPE_SELECTED;

/// 本地扫描元数据快照：计算需要同步的 `selected` 标记差异。
fn metadata_selection_diff(rows: &[&rustup_package_file::Model]) -> (Vec<i64>, Vec<i64>) {
    let mut select = Vec::new();
    let mut unselect = Vec::new();
    for row in rows {
        let desired = row.status == PACKAGE_FILE_STATUS_DOWNLOADED;
        if desired && !row.selected {
            select.push(row.id);
        } else if !desired && row.selected {
            unselect.push(row.id);
        }
    }
    (select, unselect)
}

/// 分块批量写入包文件的 `selected` 标记。
async fn set_snapshot_selected(
    db: &DatabaseConnection,
    ids: &[i64],
    selected: bool,
) -> Result<(), AppError> {
    for chunk in ids.chunks(200) {
        let mut update = FileEntity::update_many()
            .col_expr(FileColumn::Selected, Expr::value(selected))
            .filter(FileColumn::Id.is_in(chunk.to_vec()));
        // 退出选中范围的文件不再属于本地可恢复范围，不能残留「本地文件缺失」提示。
        if !selected {
            update = update.col_expr(
                FileColumn::ErrorMessage,
                Expr::value(Option::<String>::None),
            );
        }
        update.exec(db).await.map_err(map_db_error)?;
    }
    Ok(())
}

/// 快照仅部分可用文件被选中时，提升必须使用选中范围（生成派生 manifest）。
async fn snapshot_scope_requires_selected(
    db: &DatabaseConnection,
    snapshot_id: i64,
) -> Result<bool, AppError> {
    let rows = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot_id))
        .filter(FileColumn::Available.eq(true))
        .all(db)
        .await
        .map_err(map_db_error)?;
    let selected = rows.iter().filter(|row| row.selected).count();
    Ok(selected > 0 && selected < rows.len())
}

impl RustupLocalScanService {
    /// 刷新全部快照的统计与状态，仅统计可用文件。
    ///
    /// 本地扫描恢复的元数据快照按已发现的本地文件同步 `selected` 标记，
    /// 再把选中范围作为有效同步范围参与统计，使部分缓存也能得到 SUCCESS 状态。
    pub(super) async fn refresh_rustup_snapshot_counters(
        &self,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let snapshots = SnapshotEntity::find()
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if snapshots.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = snapshots.iter().map(|row| row.id).collect();
        let files = FileEntity::find()
            .filter(FileColumn::Available.eq(true))
            .filter(FileColumn::SnapshotId.is_in(ids))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut grouped: HashMap<i64, Vec<&rustup_package_file::Model>> = HashMap::new();
        for file in &files {
            grouped.entry(file.snapshot_id).or_default().push(file);
        }
        for snapshot in snapshots {
            sink.increment_scanned();
            let item_path = format!("rustup_snapshot/{}", snapshot.id);
            if snapshot.status == SNAPSHOT_STATUS_RUNNING {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    "快照正在同步，跳过统计刷新以保留同步状态",
                );
                continue;
            }
            let rows = grouped.get(&snapshot.id).cloned().unwrap_or_default();
            let mut selection_changed = false;
            let metadata_scope = snapshot.sync_mode == SNAPSHOT_MODE_METADATA;
            if metadata_scope {
                let (select_ids, unselect_ids) = metadata_selection_diff(&rows);
                if !select_ids.is_empty() || !unselect_ids.is_empty() {
                    selection_changed = true;
                    if !dry_run {
                        set_snapshot_selected(&self.db, &select_ids, true).await?;
                        set_snapshot_selected(&self.db, &unselect_ids, false).await?;
                    }
                }
            }
            let active_rows: Vec<&rustup_package_file::Model> = if metadata_scope {
                let discovered: Vec<&rustup_package_file::Model> = rows
                    .iter()
                    .copied()
                    .filter(|row| row.status == PACKAGE_FILE_STATUS_DOWNLOADED)
                    .collect();
                if discovered.is_empty() {
                    rows.clone()
                } else {
                    discovered
                }
            } else if rows.iter().any(|row| row.selected) {
                rows.iter().copied().filter(|row| row.selected).collect()
            } else {
                rows.clone()
            };
            let total_files = i64::try_from(active_rows.len())
                .map_err(|_| AppError::new(ErrorCode::InternalError))?;
            let downloaded_count = active_rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_DOWNLOADED)
                .count();
            let downloaded_files = i64::try_from(downloaded_count)
                .map_err(|_| AppError::new(ErrorCode::InternalError))?;
            let failed_count = active_rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_FAILED)
                .count();
            let failed_files =
                i64::try_from(failed_count).map_err(|_| AppError::new(ErrorCode::InternalError))?;
            let total_bytes: i64 = active_rows.iter().map(|row| row.size_bytes).sum();
            let downloaded_bytes: i64 = active_rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_DOWNLOADED)
                .map(|row| row.size_bytes)
                .sum();
            let status = resolve_snapshot_status(total_files, downloaded_files, failed_files);
            let changed = snapshot.total_files != total_files
                || snapshot.downloaded_files != downloaded_files
                || snapshot.failed_files != failed_files
                || snapshot.downloaded_bytes != downloaded_bytes
                || snapshot.total_bytes != total_bytes
                || snapshot.status != status
                || selection_changed;
            if !changed {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    "rustup 快照统计已一致",
                );
                continue;
            }
            if !dry_run {
                let model = rustup_snapshot::ActiveModel {
                    id: Set(snapshot.id),
                    total_files: Set(total_files),
                    downloaded_files: Set(downloaded_files),
                    failed_files: Set(failed_files),
                    downloaded_bytes: Set(downloaded_bytes),
                    total_bytes: Set(total_bytes),
                    status: Set(status),
                    updated_at: Set(cratestack_common::time::now().fixed_offset()),
                    ..Default::default()
                };
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            let message = if dry_run && selection_changed {
                "预检: 将按本地已发现文件同步快照选中范围并刷新统计和状态"
            } else if dry_run {
                "预检: 将刷新 rustup 快照统计和状态"
            } else if selection_changed {
                "已按本地已发现文件同步快照选中范围并刷新统计和状态"
            } else {
                "已刷新 rustup 快照统计和状态"
            };
            sink.record_imported(&item_path, RustupScanFileType::MetadataRecord, 1, message);
        }
        Ok(())
    }

    /// 按本地 manifest 恢复 stable/beta/nightly 的 channel 指针。
    pub(super) async fn promote_rolling_channel_snapshots(
        &self,
        storage_root: &Path,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let mut handled: HashSet<String> = HashSet::new();
        for (channel, version) in resolve_rolling_channel_versions(storage_root).await? {
            handled.insert(channel.clone());
            if self.find_promoted_pointer(&channel).await?.is_some() {
                continue;
            }
            let snapshot = SnapshotEntity::find()
                .filter(SnapshotColumn::Version.eq(version.as_str()))
                .order_by_asc(SnapshotColumn::Id)
                .one(&self.db)
                .await
                .map_err(map_db_error)?;
            if let Some(snapshot) = snapshot {
                self.promote_rolling_channel_snapshot(&channel, &snapshot, dry_run, sink)
                    .await?;
            }
        }
        let mut candidates = SnapshotEntity::find()
            .filter(SnapshotColumn::Channel.is_in(ROLLING_CHANNELS))
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let requested = SnapshotEntity::find()
            .filter(SnapshotColumn::RequestedVersion.is_in(ROLLING_CHANNELS))
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for row in requested {
            if !candidates.iter().any(|item| item.id == row.id) {
                candidates.push(row);
            }
        }
        candidates.sort_by_key(|row| row.id);
        for snapshot in candidates {
            let Some(channel) = rolling_channel_of(&snapshot) else {
                continue;
            };
            if !handled.insert(channel.clone()) {
                continue;
            }
            if self.find_promoted_pointer(&channel).await?.is_some() {
                continue;
            }
            self.promote_rolling_channel_snapshot(&channel, &snapshot, dry_run, sink)
                .await?;
        }
        Ok(())
    }

    /// 查找指定 channel 已提升的指针。
    pub(super) async fn find_promoted_pointer(
        &self,
        channel: &str,
    ) -> Result<Option<cratestack_infra::entity::rustup_channel_pointer::Model>, AppError> {
        PointerEntity::find()
            .filter(PointerColumn::Channel.eq(channel))
            .filter(PointerColumn::Status.eq(POINTER_STATUS_PROMOTED))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }

    /// 提升单个快照到指定 channel。
    pub(super) async fn promote_rolling_channel_snapshot(
        &self,
        channel: &str,
        snapshot: &rustup_snapshot::Model,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let item_path = format!("rustup_channel/{channel}");
        sink.increment_scanned();
        if dry_run {
            sink.record_imported(
                &item_path,
                RustupScanFileType::MetadataRecord,
                1,
                &format!(
                    "预检: 将按 manifest 自动提升 {channel} -> {}",
                    snapshot.version
                ),
            );
            return Ok(());
        }
        let scope_kind = if snapshot_scope_requires_selected(&self.db, snapshot.id).await? {
            Some(CHANNEL_SCOPE_SELECTED)
        } else {
            None
        };
        let service =
            RustupChannelService::new(self.db.clone(), self.storage.clone(), self.config.clone());
        let request = PromoteRustupChannelRequest {
            channel: channel.to_owned(),
            description: Some(PROMOTE_DESCRIPTION.to_owned()),
            scope_kind,
        };
        match service.promote(snapshot.id, request).await {
            Ok(_) => {
                sink.record_imported(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!("已按 manifest 自动提升 {channel} -> {}", snapshot.version),
                );
                Ok(())
            }
            Err(error) => {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!(
                        "快照不满足提升条件，保留未提升: {}",
                        task::safe_message(&error, "快照提升失败")
                    ),
                );
                Ok(())
            }
        }
    }
}

impl RustupLocalScanService {
    /// 对账 rustup 正式存储中的制品文件。
    pub(super) async fn reconcile_rustup_storage(
        &self,
        storage_root: &Path,
        dry_run: bool,
        index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let package_index = load_package_file_index(&self.db).await?;
        let root = storage_root.to_path_buf();
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            for rustup_root in RUSTUP_STORAGE_ROOTS {
                let directory = root.join(rustup_root);
                if directory.is_dir() {
                    collect_files(&directory, &mut files);
                }
            }
            files.sort();
            files
        })
        .await
        .map_err(join_error)?;
        for file in files {
            let Some(relative) = storage_relative_path(&file, storage_root) else {
                sink.record_failed(
                    &invalid_storage_path_label(&file),
                    RustupScanFileType::RustupFile,
                    "文件路径不在存储根目录内或包含不合法路径段，已跳过",
                );
                continue;
            };
            if let Err(error) = self
                .reconcile_rustup_file(&file, &relative, dry_run, index, &package_index, sink)
                .await
            {
                sink.record_failed(
                    &relative,
                    RustupScanFileType::RustupFile,
                    &format!(
                        "处理 rustup 文件失败：{}",
                        task::safe_message(&error, "处理 rustup 文件失败")
                    ),
                );
            }
        }
        Ok(())
    }

    /// 对账单个 rustup 存储文件。
    pub(super) async fn reconcile_rustup_file(
        &self,
        file: &Path,
        relative: &str,
        dry_run: bool,
        index: &StorageIndex,
        package_index: &HashMap<String, Vec<rustup_package_file::Model>>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        sink.increment_scanned();
        if is_manifest_file(file) {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "manifest 文件不登记为普通制品",
            );
            return Ok(());
        }
        if is_sidecar_file(file) {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "sha256 侧车文件不登记为普通 rustup 制品",
            );
            return Ok(());
        }
        let sha256 = match index.find_sha256_by_path(file) {
            Some(value) => value.to_owned(),
            None => self.sha256.sha256(file, !dry_run).await?,
        };
        let size = file_size(file).await?;
        let existing = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
            .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        match existing {
            Some(artifact) => {
                self.refresh_existing_artifact(
                    &artifact, relative, size, &sha256, None, None, dry_run, sink,
                )
                .await?;
            }
            None => {
                if dry_run {
                    sink.record_imported(
                        relative,
                        RustupScanFileType::RustupFile,
                        1,
                        "预检: 将补登记直接拷贝的 rustup 文件",
                    );
                } else {
                    let file_name = file
                        .file_name()
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let now = cratestack_common::time::now().fixed_offset();
                    artifact::ActiveModel {
                        kind: Set(ARTIFACT_KIND_RUSTUP_FILE),
                        source: Set(infer_artifact_source(relative)),
                        package_name: Set(None),
                        package_version: Set(None),
                        file_name: Set(file_name),
                        storage_path: Set(relative.to_owned()),
                        size_bytes: Set(size),
                        sha256: Set(sha256.clone()),
                        content_type: Set(Some(RUSTUP_CONTENT_TYPE.to_owned())),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&self.db)
                    .await
                    .map_err(map_db_error)?;
                    sink.record_imported(
                        relative,
                        RustupScanFileType::RustupFile,
                        1,
                        "已补登记直接拷贝的 rustup 文件",
                    );
                }
            }
        }
        self.link_rustup_package_file(relative, &sha256, size, dry_run, package_index, sink)
            .await?;
        Ok(())
    }

    /// 按本地磁盘刷新已存在的 rustup 制品记录。
    // 参数与制品表字段、复用摘要集合和事务上下文一一对应，拆结构体反而遮挡事务边界。
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn refresh_existing_artifact(
        &self,
        artifact: &artifact::Model,
        relative: &str,
        size: i64,
        sha256: &str,
        package_name: Option<&str>,
        package_version: Option<&str>,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let file_name = relative.rsplit('/').next().unwrap_or(relative).to_owned();
        let mut changed = artifact.storage_path != relative
            || artifact.file_name != file_name
            || artifact.size_bytes != size
            || !artifact.sha256.eq_ignore_ascii_case(sha256);
        if let Some(value) = package_name {
            changed = changed || artifact.package_name.as_deref() != Some(value);
        }
        if let Some(value) = package_version {
            changed = changed || artifact.package_version.as_deref() != Some(value);
        }
        if !changed {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "制品已按本地磁盘登记",
            );
            return Ok(());
        }
        if !dry_run {
            let mut model = artifact::ActiveModel {
                id: Set(artifact.id),
                storage_path: Set(relative.to_owned()),
                file_name: Set(file_name),
                size_bytes: Set(size),
                sha256: Set(sha256.to_owned()),
                updated_at: Set(cratestack_common::time::now().fixed_offset()),
                ..Default::default()
            };
            if let Some(value) = package_name {
                model.package_name = Set(Some(value.to_owned()));
            }
            if let Some(value) = package_version {
                model.package_version = Set(Some(value.to_owned()));
            }
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        sink.record_imported(
            relative,
            RustupScanFileType::RustupFile,
            1,
            "已按本地磁盘刷新制品记录",
        );
        Ok(())
    }

    /// 把本地文件关联到匹配的 rustup 快照包文件。
    pub(super) async fn link_rustup_package_file(
        &self,
        storage_path: &str,
        sha256: &str,
        size: i64,
        dry_run: bool,
        package_index: &HashMap<String, Vec<rustup_package_file::Model>>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let request_path = storage_path
            .strip_prefix(DIST_CACHE_ROOT)
            .map(|value| value.trim_start_matches('/'))
            .unwrap_or(storage_path);
        let cache_path = dist_cache_path(request_path);
        let file_name = storage_path.rsplit('/').next().unwrap_or(storage_path);
        let Some(candidates) = package_index.get(file_name) else {
            return Ok(());
        };
        for candidate in candidates {
            let upstream_matched = candidate.upstream_url.ends_with(&format!("/{cache_path}"))
                && storage_path.ends_with(candidate.file_name.as_str());
            if !upstream_matched {
                continue;
            }
            let expected = normalize_sha256(candidate.sha256.as_deref());
            let matched = match expected.as_deref() {
                Some(value) => value.eq_ignore_ascii_case(sha256),
                None => true,
            };
            if !matched {
                let changed = candidate.status != PACKAGE_FILE_STATUS_FAILED
                    || candidate.error_message.as_deref() != Some(SHA_MISMATCH_MESSAGE);
                if changed && !dry_run {
                    let model = rustup_package_file::ActiveModel {
                        id: Set(candidate.id),
                        status: Set(PACKAGE_FILE_STATUS_FAILED),
                        error_message: Set(Some(SHA_MISMATCH_MESSAGE.to_owned())),
                        updated_at: Set(cratestack_common::time::now().fixed_offset()),
                        ..Default::default()
                    };
                    model.update(&self.db).await.map_err(map_db_error)?;
                }
                sink.record_failed(
                    storage_path,
                    RustupScanFileType::RustupFile,
                    &format!(
                        "rustup 文件 SHA-256 与期望值不一致，期望 {}，实际 {sha256}",
                        expected.as_deref().unwrap_or_default()
                    ),
                );
                continue;
            }
            let changed = candidate.storage_path.as_deref() != Some(storage_path)
                || candidate.status != PACKAGE_FILE_STATUS_DOWNLOADED
                || candidate.size_bytes != size
                || candidate.error_message.is_some();
            if changed && !dry_run {
                let mut model = rustup_package_file::ActiveModel {
                    id: Set(candidate.id),
                    storage_path: Set(Some(storage_path.to_owned())),
                    size_bytes: Set(size),
                    status: Set(PACKAGE_FILE_STATUS_DOWNLOADED),
                    error_message: Set(None),
                    updated_at: Set(cratestack_common::time::now().fixed_offset()),
                    ..Default::default()
                };
                if expected.is_none() {
                    model.sha256 = Set(Some(sha256.to_owned()));
                }
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            if changed {
                sink.record_imported(
                    storage_path,
                    RustupScanFileType::RustupFile,
                    1,
                    "已关联 rustup 快照包文件",
                );
            }
        }
        Ok(())
    }
}

/// 汇总全部 rustup 包文件，按文件名分组。
async fn load_package_file_index(
    db: &DatabaseConnection,
) -> Result<HashMap<String, Vec<rustup_package_file::Model>>, AppError> {
    let rows = FileEntity::find().all(db).await.map_err(map_db_error)?;
    let mut grouped: HashMap<String, Vec<rustup_package_file::Model>> = HashMap::new();
    for row in rows {
        if row.file_name.trim().is_empty() {
            continue;
        }
        grouped.entry(row.file_name.clone()).or_default().push(row);
    }
    Ok(grouped)
}

/// manifest 扫描深度：`dist/channel-rust-{channel}.toml` 为 1 层，
/// `dist/{yyyy-mm-dd}/channel-rust-{channel}.toml` 为 2 层，留 1 层余量。
pub(super) const MANIFEST_SCAN_DEPTH: usize = 3;

/// 判断是否为 channel manifest 文件（`channel-rust-*.toml`）。
///
/// `client-manifests/` 下是代理重写后的派生副本，不参与元数据重建。
pub(super) fn is_channel_manifest_file(path: &Path) -> bool {
    if path
        .components()
        .any(|component| component.as_os_str() == CLIENT_MANIFEST_DIRECTORY)
    {
        return false;
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    name.starts_with("channel-rust-") && name.ends_with(".toml")
}

/// 收集规范布局（`rustup/dist-cache/dist/`）下的 manifest 文件。
///
/// 代理的缓存键恒为 `dist/{rel}`，因此只有位于 `dist/` 下的 manifest 才能被读取；
/// 其他层级的 manifest 交由 [`collect_misplaced_manifest_files`] 单独报告。
pub(super) fn collect_manifest_files(directory: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let dist_directory = directory.join(DIST_DIRECTORY);
    if !dist_directory.is_dir() {
        return;
    }
    let mut candidates = Vec::new();
    collect_files_with_depth(&dist_directory, depth, &mut candidates);
    files.extend(
        candidates
            .into_iter()
            .filter(|path| is_channel_manifest_file(path)),
    );
}

/// 收集放错层级的 manifest 文件（不在 `dist/` 子目录下）。
///
/// 这类文件即使能建出快照，代理也读不到，必须显式报告而不是静默忽略。
pub(super) fn collect_misplaced_manifest_files(
    dist_root: &Path,
    depth: usize,
    files: &mut Vec<PathBuf>,
) {
    if depth == 0 {
        return;
    }
    let mut candidates = Vec::new();
    collect_files_with_depth(dist_root, depth, &mut candidates);
    files.extend(candidates.into_iter().filter(|path| {
        if !is_channel_manifest_file(path) {
            return false;
        }
        match storage_relative_path(path, dist_root) {
            Some(relative) => !relative
                .split('/')
                .next()
                .is_some_and(|first| first.eq_ignore_ascii_case(DIST_DIRECTORY)),
            None => true,
        }
    }));
}

/// 判断是否为 rustup 正式存储中应登记为制品的文件。
pub(super) fn is_payload_file(path: &Path) -> bool {
    !is_manifest_file(path) && !is_sidecar_file(path)
}

/// 判断是否为 manifest 文件。
pub(super) fn is_manifest_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("toml"))
}

/// 判断是否为 sha256 侧车文件。
pub(super) fn is_sidecar_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("sha256"))
}

/// 由文件大小与下载/失败计数推导快照状态。
pub(super) fn resolve_snapshot_status(total: i64, downloaded: i64, failed: i64) -> i32 {
    if failed > 0 {
        SNAPSHOT_STATUS_FAILED
    } else if downloaded < total {
        SNAPSHOT_STATUS_PENDING
    } else {
        SNAPSHOT_STATUS_SUCCESS
    }
}

/// 归一化滚动 channel 名称。
pub(super) fn normalize_rolling_channel(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    if ROLLING_CHANNELS.contains(&normalized.as_str()) {
        Some(normalized)
    } else {
        None
    }
}

/// 取快照对应的滚动 channel：先看 channel，再看 requested_version。
pub(super) fn rolling_channel_of(snapshot: &rustup_snapshot::Model) -> Option<String> {
    normalize_rolling_channel(snapshot.channel.as_str()).or_else(|| {
        snapshot
            .requested_version
            .as_deref()
            .and_then(normalize_rolling_channel)
    })
}

/// 读取 dist-cache 下滚动 manifest 指向的版本，每个 channel 只取首个。
pub(super) async fn resolve_rolling_channel_versions(
    storage_root: &Path,
) -> Result<Vec<(String, String)>, AppError> {
    let dist_root = storage_root.join(DIST_CACHE_ROOT);
    let files = tokio::task::spawn_blocking(move || {
        if !dist_root.is_dir() {
            return Vec::new();
        }
        let mut files = Vec::new();
        collect_manifest_files(&dist_root, MANIFEST_SCAN_DEPTH, &mut files);
        files.sort();
        files
    })
    .await
    .map_err(join_error)?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let mut resolved: Vec<(String, String)> = Vec::new();
    for file in files {
        let Some(channel) = file
            .file_name()
            .and_then(|value| value.to_str())
            .and_then(rolling_manifest_channel)
        else {
            continue;
        };
        if resolved.iter().any(|(name, _)| name == &channel) {
            continue;
        }
        let text = match read_text_file(&file).await {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(
                    file = %file.display(),
                    error = %task::safe_message(&error, "解析 rustup 滚动 manifest 失败"),
                    "扫描解析 rustup 滚动 manifest 失败"
                );
                continue;
            }
        };
        match parse_manifest(&text, Some(channel.as_str())) {
            Ok(manifest) => resolved.push((channel, manifest.version)),
            Err(error) => tracing::warn!(
                file = %file.display(),
                error = %task::safe_message(&error, "解析 rustup 滚动 manifest 失败"),
                "扫描解析 rustup 滚动 manifest 失败"
            ),
        }
    }
    Ok(resolved)
}

/// 从文件名识别滚动 manifest 对应的 channel。
pub(super) fn rolling_manifest_channel(file_name: &str) -> Option<String> {
    for channel in ROLLING_CHANNELS {
        if file_name == format!("channel-rust-{channel}.toml") {
            return Some(channel.to_owned());
        }
    }
    None
}

/// 计算快照唯一身份：请求版本为日期版本时用请求版本，否则用解析版本。
pub(super) fn snapshot_identity(requested: Option<&str>, resolved: &str) -> String {
    let normalized = requested.map(|value| value.trim().to_ascii_lowercase());
    match normalized {
        Some(value) if is_dated_channel(&value) => value,
        _ => resolved.trim().to_ascii_lowercase(),
    }
}

/// 判断是否为带日期的 channel 版本。
pub(super) fn is_dated_channel(value: &str) -> bool {
    parse_identity(value).is_some_and(|identity| identity.is_dated())
}

/// 计算文件相对存储根的斜杠路径；越界或含 Windows 不安全段时返回 `None`。
pub(super) fn storage_relative_path(path: &Path, storage_root: &Path) -> Option<String> {
    cratestack_infra::storage_relative_slash_path(path, storage_root)
}

/// 生成非法路径的展示标签；不暴露绝对路径。
pub(super) fn invalid_storage_path_label(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .map(|value| cratestack_common::sanitize_file_name(value, "file"))
        .unwrap_or_else(|| "file".to_owned());
    format!("invalid-path/{name}")
}

/// 空白字符串归一为 None。
pub(super) fn normalize_optional(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// 元数据条目展示路径。
pub(super) fn metadata_path(kind: &str, id: i64, path: &str) -> String {
    format!("{kind}/{id}:{path}")
}

/// 由存储相对路径推断制品来源。
pub(super) fn infer_artifact_source(relative: &str) -> i32 {
    let normalized = format!("/{}", relative.trim_start_matches('/'));
    if normalized.contains("/proxy-cache/") {
        ARTIFACT_SOURCE_PROXY_CACHE
    } else {
        ARTIFACT_SOURCE_LOCAL_SCAN
    }
}

/// 读取文本文件。
pub(super) async fn read_text_file(path: &Path) -> Result<String, AppError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || std::fs::read_to_string(&path).map_err(io_error))
        .await
        .map_err(join_error)?
}

/// 文件大小。
pub(super) async fn file_size(path: &Path) -> Result<i64, AppError> {
    let metadata = tokio::fs::metadata(path).await.map_err(io_error)?;
    i64::try_from(metadata.len()).map_err(|_| AppError::new(ErrorCode::InternalError))
}

/// IO 错误统一转换为内部错误。
pub(super) fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// spawn_blocking 的 JoinError 转换。
pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 数据库错误统一转换为内部错误。
pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}
