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
        if !dist_root.is_dir() {
            return Ok(());
        }
        // 放错层级的 manifest 建不出可读取的快照，先显式报告再处理规范布局。
        let mut misplaced = Vec::new();
        collect_misplaced_manifest_files(&dist_root, MANIFEST_SCAN_DEPTH, &mut misplaced);
        misplaced.sort();
        for file in misplaced {
            let relative = storage_relative_path(&file, storage_root);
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
        let mut files = Vec::new();
        collect_manifest_files(&dist_root, MANIFEST_SCAN_DEPTH, &mut files);
        files.sort();
        for file in files {
            let relative = storage_relative_path(&file, storage_root);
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
        let version = file_name
            .trim_start_matches("channel-rust-")
            .trim_end_matches(".toml")
            .to_owned();
        sink.increment_scanned();
        let text = read_text_file(file).await?;
        let manifest = parse_manifest(&text, Some(version.as_str()))?;
        let actual_version = manifest.version.clone();
        let version_key = snapshot_identity(Some(version.as_str()), actual_version.as_str());
        let existing = self
            .find_snapshot_by_version_key(&version_key, actual_version.as_str())
            .await?;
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
            let now = Utc::now().fixed_offset();
            let inserted = rustup_snapshot::ActiveModel {
                requested_version: Set(Some(version.clone())),
                version: Set(actual_version.clone()),
                version_key: Set(Some(version_key.clone())),
                channel: Set(version.clone()),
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
        let mut seen: HashSet<String> = existing.into_iter().map(|row| row.file_name).collect();
        let now = Utc::now().fixed_offset();
        let mut rows: Vec<rustup_package_file::ActiveModel> = Vec::new();
        for file in files {
            if !seen.insert(file.file_name.clone()) {
                continue;
            }
            let local = index.find_by_sha256(file.sha256.as_deref());
            let storage_path = local.map(|path| storage_relative_path(path, storage_root));
            let status = if local.is_some() {
                PACKAGE_FILE_STATUS_DOWNLOADED
            } else {
                PACKAGE_FILE_STATUS_PENDING
            };
            rows.push(rustup_package_file::ActiveModel {
                snapshot_id: Set(snapshot_id),
                package_name: Set(file.package_name.clone()),
                component_kind: Set(file.component_kind.clone()),
                host_triple: Set(normalize_optional(file.host_triple.as_str())),
                target_triple: Set(normalize_optional(file.target_triple.as_str())),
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
        let count = rows.len() as i64;
        if count == 0 || dry_run {
            return Ok(count);
        }
        FileEntity::insert_many(rows)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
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
        let now = Utc::now().fixed_offset();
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
        let count = rows.len() as i64;
        if count == 0 || dry_run {
            return Ok(count);
        }
        MatrixEntity::insert_many(rows)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(count)
    }

    /// 先按 version_key 查快照，未命中且非日期版本时回退按 version 查。
    async fn find_snapshot_by_version_key(
        &self,
        version_key: &str,
        version: &str,
    ) -> Result<Option<rustup_snapshot::Model>, AppError> {
        let by_key = SnapshotEntity::find()
            .filter(SnapshotColumn::VersionKey.eq(version_key))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if by_key.is_some() || is_dated_channel(version_key) {
            return Ok(by_key);
        }
        SnapshotEntity::find()
            .filter(SnapshotColumn::Version.eq(version))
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
            .filter(|value| !value.trim().is_empty());
        let absolute = storage_path
            .as_deref()
            .map(|value| storage_root.join(value.replace('\\', "/")));
        let resolved = match absolute {
            Some(path) if path.is_file() => Some(path),
            _ => None,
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
                    storage_path = Some(storage_relative_path(path, storage_root));
                    updated_storage_path = true;
                }
                found
            }
        };
        sink.increment_scanned();
        let Some(path) = resolved else {
            return Ok(());
        };
        let write_cache = !dry_run;
        let actual = self.sha256.sha256(&path, write_cache).await?;
        let size = file_size(&path)?;
        let relative = storage_relative_path(&path, storage_root);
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
                model.updated_at = Set(Utc::now().fixed_offset());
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
            model.updated_at = Set(Utc::now().fixed_offset());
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
        let changed = row.status != PACKAGE_FILE_STATUS_PENDING
            || row.error_message.as_deref() != Some(MISSING_FILE_MESSAGE);
        if !changed {
            sink.record_skipped(
                &item_path,
                RustupScanFileType::MetadataRecord,
                1,
                "rustup 包文件本地缺失，已处于待下载状态",
            );
            return Ok(());
        }
        if !dry_run {
            let model = rustup_package_file::ActiveModel {
                id: Set(row.id),
                status: Set(PACKAGE_FILE_STATUS_PENDING),
                error_message: Set(Some(MISSING_FILE_MESSAGE.to_owned())),
                updated_at: Set(Utc::now().fixed_offset()),
                ..Default::default()
            };
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        let message = if dry_run {
            "预检: 本地文件不存在，将重置为待下载"
        } else {
            "本地文件不存在，已重置为待下载"
        };
        sink.record_imported(&item_path, RustupScanFileType::MetadataRecord, 1, message);
        Ok(())
    }
}
