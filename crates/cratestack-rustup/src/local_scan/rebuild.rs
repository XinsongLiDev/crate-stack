//! rustup 本地扫描：元数据重建。
//!
//! 从本地 manifest 与包文件重建快照、target matrix 与 package_file 元数据。

use super::reconcile::*;
use super::*;

impl RustupLocalScanService {
    /// 从本地 manifest 重建快照、包文件与工具链矩阵。
    pub(super) async fn rebuild_snapshots_from_local_manifests(
        &self,
        storage_root: &Path,
        dry_run: bool,
        index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let dist_root = storage_root.join(DIST_CACHE_ROOT);
        let scanned = tokio::task::spawn_blocking(move || {
            if !dist_root.is_dir() {
                return (Vec::new(), Vec::new());
            }
            // 放错层级的 manifest 建不出可读取的快照，先显式报告再处理规范布局。
            let mut misplaced = Vec::new();
            collect_misplaced_manifest_files(&dist_root, MANIFEST_SCAN_DEPTH, &mut misplaced);
            misplaced.sort();
            let mut files = Vec::new();
            collect_manifest_files(&dist_root, MANIFEST_SCAN_DEPTH, &mut files);
            files.sort();
            (misplaced, files)
        })
        .await
        .map_err(join_error)?;
        let (misplaced, files) = scanned;
        for file in misplaced {
            let relative = storage_relative_path(&file, storage_root)
                .unwrap_or_else(|| invalid_storage_path_label(&file));
            sink.record_failed(
                &relative,
                RustupScanFileType::MetadataRecord,
                &format!(
                    "manifest 必须位于 {DIST_CACHE_ROOT}/{DIST_DIRECTORY}/ 下（例如 \
                     {DIST_CACHE_ROOT}/{DIST_DIRECTORY}/2024-06-13/channel-rust-stable.toml），\
                     当前位置不会被 rustup 代理读取"
                ),
            );
        }
        for file in files {
            let Some(relative) = storage_relative_path(&file, storage_root) else {
                sink.record_failed(
                    &invalid_storage_path_label(&file),
                    RustupScanFileType::MetadataRecord,
                    "文件路径不在存储根目录内或包含不合法路径段，已跳过",
                );
                continue;
            };
            if let Err(error) = self
                .scan_manifest_file(storage_root, &file, &relative, dry_run, index, sink)
                .await
            {
                sink.record_failed(
                    &relative,
                    RustupScanFileType::MetadataRecord,
                    &format!(
                        "处理 manifest 失败：{}",
                        task::safe_message(&error, "处理 manifest 失败")
                    ),
                );
            }
        }
        Ok(())
    }

    /// 处理单个本地 manifest 文件。
    async fn scan_manifest_file(
        &self,
        storage_root: &Path,
        file: &Path,
        relative: &str,
        dry_run: bool,
        index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let file_version = file_name
            .trim_start_matches("channel-rust-")
            .trim_end_matches(".toml")
            .to_owned();
        let identity = identity_from_path(relative)
            .unwrap_or_else(|| ManifestIdentity::Version(normalize_identity(&file_version)));
        let requested = normalize_identity(&identity.to_string());
        let channel = match &identity {
            ManifestIdentity::Channel(channel) => channel.clone(),
            ManifestIdentity::Dated { channel, .. } => channel.clone(),
            ManifestIdentity::Version(version) => version.clone(),
        };
        sink.increment_scanned();
        let text = read_text_file(file).await?;
        let manifest = parse_manifest(&text, Some(file_version.as_str()))?;
        let actual_version = manifest.version.clone();
        let version_key = snapshot_identity(Some(requested.as_str()), actual_version.as_str());
        let existing = self.find_snapshot_by_version_key(&version_key).await?;
        let Some(snapshot) = existing else {
            if dry_run {
                sink.record_imported(
                    relative,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!("预检: 将创建快照 {actual_version}"),
                );
                return Ok(());
            }
            let now = cratestack_common::time::now().fixed_offset();
            let inserted = rustup_snapshot::ActiveModel {
                requested_version: Set(Some(requested.clone())),
                version: Set(actual_version.clone()),
                version_key: Set(Some(version_key.clone())),
                channel: Set(channel),
                release_date: Set(manifest.release_date.clone()),
                sync_mode: Set(SNAPSHOT_MODE_METADATA),
                status: Set(SNAPSHOT_STATUS_SUCCESS),
                manifest_path: Set(Some(relative.to_owned())),
                total_files: Set(0),
                downloaded_files: Set(0),
                failed_files: Set(0),
                total_bytes: Set(0),
                downloaded_bytes: Set(0),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            }
            .insert(&self.db)
            .await
            .map_err(map_db_error)?;
            let file_count = self
                .create_package_files(inserted.id, &manifest.files, storage_root, index, dry_run)
                .await?;
            self.create_target_matrix(inserted.id, &manifest.matrix_entries, dry_run)
                .await?;
            sink.record_imported(
                relative,
                RustupScanFileType::MetadataRecord,
                1,
                &format!("已创建快照 {actual_version}，关联 {file_count} 个文件"),
            );
            return Ok(());
        };
        let file_count = self
            .create_package_files(snapshot.id, &manifest.files, storage_root, index, dry_run)
            .await?;
        let matrix_count = self
            .create_target_matrix(snapshot.id, &manifest.matrix_entries, dry_run)
            .await?;
        let added = file_count + matrix_count;
        if added > 0 {
            let prefix = if dry_run {
                "预检: 将补齐 "
            } else {
                "已补齐 "
            };
            sink.record_imported(
                relative,
                RustupScanFileType::MetadataRecord,
                added,
                &format!(
                    "{prefix}{file_count} 个包文件、{matrix_count} 条工具链矩阵: {actual_version}"
                ),
            );
        } else {
            sink.record_skipped(
                relative,
                RustupScanFileType::MetadataRecord,
                1,
                &format!("快照已存在，包文件和工具链矩阵已一致: {actual_version}"),
            );
        }
        Ok(())
    }

    /// 按 manifest 补齐快照包文件，返回新增条数。
    async fn create_package_files(
        &self,
        snapshot_id: i64,
        files: &[crate::manifest::RustupManifestFile],
        storage_root: &Path,
        index: &StorageIndex,
        dry_run: bool,
    ) -> Result<i64, AppError> {
        let existing = FileEntity::find()
            .filter(FileColumn::SnapshotId.eq(snapshot_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        // `rustup_package_file` 的唯一键是 (snapshot_id, upstream_url)，不是文件名；
        // 不同 target 可能共用同一 URL，也可能出现同名但不同 URL 的文件，按 URL 匹配
        // 才能既符合表约束，又不会丢掉同一文件名下另一个目标的条目。
        let mut existing_by_url: std::collections::HashMap<String, rustup_package_file::Model> =
            existing
                .into_iter()
                .map(|row| (row.upstream_url.clone(), row))
                .collect();
        let mut seen_urls: HashSet<String> = HashSet::new();
        let now = cratestack_common::time::now().fixed_offset();
        let mut rows: Vec<rustup_package_file::ActiveModel> = Vec::new();
        let mut updates: Vec<rustup_package_file::ActiveModel> = Vec::new();
        for file in files {
            if !seen_urls.insert(file.upstream_url.clone()) {
                continue;
            }
            let host_triple = normalize_optional(file.host_triple.as_str());
            let target_triple = normalize_optional(file.target_triple.as_str());
            if let Some(row) = existing_by_url.remove(file.upstream_url.as_str()) {
                // 旧版本按文件名去重时可能把同 URL 的条目归属到错误 target；这里同步
                // manifest 中的包/组件/平台/可用性元数据，保留本地缓存状态与摘要。
                let metadata_changed = row.package_name != file.package_name
                    || row.component_kind != file.component_kind
                    || row.host_triple != host_triple
                    || row.target_triple != target_triple
                    || row.file_name != file.file_name
                    || row.available != file.available;
                if metadata_changed {
                    updates.push(rustup_package_file::ActiveModel {
                        id: Set(row.id),
                        package_name: Set(file.package_name.clone()),
                        component_kind: Set(file.component_kind.clone()),
                        host_triple: Set(host_triple),
                        target_triple: Set(target_triple),
                        file_name: Set(file.file_name.clone()),
                        available: Set(file.available),
                        updated_at: Set(now),
                        ..Default::default()
                    });
                }
                continue;
            }
            let local = index.find_by_sha256(file.sha256.as_deref());
            let storage_path = local.and_then(|path| storage_relative_path(path, storage_root));
            let status = if storage_path.is_some() {
                PACKAGE_FILE_STATUS_DOWNLOADED
            } else {
                PACKAGE_FILE_STATUS_PENDING
            };
            rows.push(rustup_package_file::ActiveModel {
                snapshot_id: Set(snapshot_id),
                package_name: Set(file.package_name.clone()),
                component_kind: Set(file.component_kind.clone()),
                host_triple: Set(host_triple),
                target_triple: Set(target_triple),
                file_name: Set(file.file_name.clone()),
                upstream_url: Set(file.upstream_url.clone()),
                storage_path: Set(storage_path),
                sha256: Set(normalize_sha256(file.sha256.as_deref())),
                size_bytes: Set(file.size_bytes),
                available: Set(file.available),
                status: Set(status),
                retry_count: Set(0),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        let count =
            i64::try_from(rows.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        if dry_run {
            return Ok(count);
        }
        if count > 0 {
            FileEntity::insert_many(rows)
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
        }
        for update in updates {
            update.update(&self.db).await.map_err(map_db_error)?;
        }
        Ok(count)
    }

    /// 按 manifest 补齐工具链矩阵，返回新增条数。
    async fn create_target_matrix(
        &self,
        snapshot_id: i64,
        entries: &[crate::manifest::RustupManifestMatrixEntry],
        dry_run: bool,
    ) -> Result<i64, AppError> {
        let existing = MatrixEntity::find()
            .filter(MatrixColumn::SnapshotId.eq(snapshot_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut seen: HashSet<(String, String, String)> = existing
            .into_iter()
            .map(|row| (row.host_triple, row.target_triple, row.component_name))
            .collect();
        let now = cratestack_common::time::now().fixed_offset();
        let mut rows: Vec<rustup_target_matrix::ActiveModel> = Vec::new();
        for entry in entries {
            let key = (
                entry.host_triple.clone(),
                entry.target_triple.clone(),
                entry.component_name.clone(),
            );
            if !seen.insert(key) {
                continue;
            }
            rows.push(rustup_target_matrix::ActiveModel {
                snapshot_id: Set(snapshot_id),
                host_triple: Set(entry.host_triple.clone()),
                target_triple: Set(entry.target_triple.clone()),
                component_name: Set(entry.component_name.clone()),
                component_kind: Set(entry.component_kind.clone()),
                available: Set(entry.available),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        let count =
            i64::try_from(rows.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        if count == 0 || dry_run {
            return Ok(count);
        }
        MatrixEntity::insert_many(rows)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(count)
    }

    /// 按 version_key 查快照。
    async fn find_snapshot_by_version_key(
        &self,
        version_key: &str,
    ) -> Result<Option<rustup_snapshot::Model>, AppError> {
        SnapshotEntity::find()
            .filter(SnapshotColumn::VersionKey.eq(version_key))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }
}

impl RustupLocalScanService {
    /// 按批修复 rustup 包文件的本地存储元数据。
    pub(super) async fn rebuild_rustup_package_metadata(
        &self,
        storage_root: &Path,
        dry_run: bool,
        index: Option<&StorageIndex>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let empty = StorageIndex::default();
        let index = index.unwrap_or(&empty);
        let batch = self.config.local_scan.effective_batch_update_size();
        let mut last_id = 0_i64;
        loop {
            let rows = FileEntity::find()
                .filter(FileColumn::Id.gt(last_id))
                .order_by_asc(FileColumn::Id)
                .limit(batch)
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            if rows.is_empty() {
                break;
            }
            last_id = rows.last().map(|row| row.id).unwrap_or(last_id);
            for row in rows {
                let id = row.id;
                let path = row.storage_path.clone().unwrap_or_default();
                if let Err(error) = self
                    .rebuild_single_rustup_package_file(storage_root, row, index, dry_run, sink)
                    .await
                {
                    let item_path = metadata_path("rustup_package_file", id, &path);
                    sink.record_failed(
                        &item_path,
                        RustupScanFileType::MetadataRecord,
                        &format!(
                            "处理 rustup 包文件元数据失败：{}",
                            task::safe_message(&error, "处理 rustup 包文件元数据失败")
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    /// 修复单个包文件的存储路径与摘要状态。
    pub(super) async fn rebuild_single_rustup_package_file(
        &self,
        storage_root: &Path,
        row: rustup_package_file::Model,
        index: &StorageIndex,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let mut storage_path = row
            .storage_path
            .clone()
            .filter(|value| !value.trim().is_empty())
            .and_then(|value| normalize_relative_slash_path(&value).ok());
        let resolved = match storage_path.as_deref() {
            Some(relative) => {
                let path = storage_root.join(relative);
                match tokio::fs::metadata(&path).await {
                    Ok(metadata) if metadata.is_file() => Some(path),
                    _ => None,
                }
            }
            None => None,
        };
        let mut updated_storage_path = false;
        let resolved = match resolved {
            Some(path) => Some(path),
            None => {
                let found = index
                    .find_by_sha256(row.sha256.as_deref())
                    .or_else(|| index.find_unique_by_file_name(&row.file_name, storage_root))
                    .cloned();
                if found.is_none() {
                    self.mark_missing_package_file(&row, dry_run, sink).await?;
                    return Ok(());
                }
                if let Some(path) = found.as_deref() {
                    storage_path = storage_relative_path(path, storage_root);
                    updated_storage_path = storage_path.is_some();
                }
                found
            }
        };
        sink.increment_scanned();
        let Some(path) = resolved else {
            return Ok(());
        };
        let write_cache = !dry_run;
        let actual = match index.find_sha256_by_path(&path) {
            Some(value) => value.to_owned(),
            None => self.sha256.sha256(&path, write_cache).await?,
        };
        let size = file_size(&path).await?;
        let Some(relative) = storage_relative_path(&path, storage_root) else {
            sink.record_failed(
                &invalid_storage_path_label(&path),
                RustupScanFileType::MetadataRecord,
                "文件路径不在存储根目录内或包含不合法路径段，已跳过",
            );
            return Ok(());
        };
        let expected = normalize_sha256(row.sha256.as_deref());
        let mut model = rustup_package_file::ActiveModel {
            id: Set(row.id),
            ..Default::default()
        };
        let matched = match expected.as_deref() {
            Some(expected_value) => expected_value.eq_ignore_ascii_case(actual.as_str()),
            None => true,
        };
        if !matched {
            let needs_update = row.status != PACKAGE_FILE_STATUS_FAILED
                || row.size_bytes != size
                || row.error_message.as_deref() != Some(SHA_MISMATCH_MESSAGE);
            if needs_update && !dry_run {
                model.size_bytes = Set(size);
                model.status = Set(PACKAGE_FILE_STATUS_FAILED);
                model.error_message = Set(Some(SHA_MISMATCH_MESSAGE.to_owned()));
                model.updated_at = Set(cratestack_common::time::now().fixed_offset());
                if let Some(value) = storage_path.clone() {
                    model.storage_path = Set(Some(value));
                }
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            sink.record_failed(
                &relative,
                RustupScanFileType::MetadataRecord,
                &format!(
                    "rustup 文件 SHA-256 与期望值不一致，期望 {}，实际 {actual}",
                    expected.as_deref().unwrap_or_default()
                ),
            );
            return Ok(());
        }
        let needs_update = expected.is_none()
            || row.size_bytes != size
            || row.status != PACKAGE_FILE_STATUS_DOWNLOADED
            || row.error_message.is_some()
            || updated_storage_path;
        if !needs_update {
            sink.record_skipped(
                &relative,
                RustupScanFileType::MetadataRecord,
                1,
                "rustup 包文件元数据已一致",
            );
            return Ok(());
        }
        if !dry_run {
            if expected.is_none() {
                model.sha256 = Set(Some(actual.clone()));
            }
            model.size_bytes = Set(size);
            model.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
            model.error_message = Set(None);
            model.updated_at = Set(cratestack_common::time::now().fixed_offset());
            if let Some(value) = storage_path.clone() {
                model.storage_path = Set(Some(value));
            }
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        let prefix = if dry_run {
            "预检: 将刷新 "
        } else {
            "已刷新 "
        };
        sink.record_imported(
            &relative,
            RustupScanFileType::MetadataRecord,
            1,
            &format!("{prefix}rustup 包文件状态"),
        );
        Ok(())
    }

    /// 本地缺失的包文件回到待下载状态。
    pub(super) async fn mark_missing_package_file(
        &self,
        row: &rustup_package_file::Model,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let item_path = metadata_path(
            "rustup_package_file",
            row.id,
            row.storage_path.as_deref().unwrap_or_default(),
        );
        let selected = row.selected;
        let desired_error = selected.then(|| MISSING_FILE_MESSAGE.to_owned());
        let changed =
            row.status != PACKAGE_FILE_STATUS_PENDING || row.error_message != desired_error;
        if !changed {
            let skipped = if selected {
                "rustup 包文件本地缺失，已处于待下载状态"
            } else {
                "rustup 包文件本地缺失且未在选中范围，保持待下载状态"
            };
            sink.record_skipped(&item_path, RustupScanFileType::MetadataRecord, 1, skipped);
            return Ok(());
        }
        if !dry_run {
            let model = rustup_package_file::ActiveModel {
                id: Set(row.id),
                status: Set(PACKAGE_FILE_STATUS_PENDING),
                error_message: Set(desired_error),
                updated_at: Set(cratestack_common::time::now().fixed_offset()),
                ..Default::default()
            };
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        let message = match (dry_run, selected) {
            (true, true) => "预检: 本地文件不存在，将重置为待下载",
            (false, true) => "本地文件不存在，已重置为待下载",
            (true, false) => "预检: 本地文件不存在且未在选中范围，将保持待下载",
            (false, false) => "本地文件不存在且未在选中范围，保持待下载",
        };
        sink.record_imported(&item_path, RustupScanFileType::MetadataRecord, 1, message);
        Ok(())
    }
}
