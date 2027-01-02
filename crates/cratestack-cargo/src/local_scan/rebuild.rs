//! rebuild 子模块。

use sea_orm::TransactionError;

use super::*;

fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(error) => map_db_error(error),
        TransactionError::Transaction(error) => error,
    }
}

impl LocalScanService {
    /// 元数据重建主流程。
    pub(super) async fn rebuild_metadata_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = self.resolve_storage_root(request).await?;
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::RebuildMetadata,
            to_slash_path(&storage_root),
            request.dry_run(),
        );
        let index = self
            .build_local_file_index(&storage_root, request.dry_run())
            .await?;
        self.rebuild_artifact_metadata(&storage_root, &mut accumulator, false, Some(&index))
            .await?;
        if let Some(delegate) = self.rustup.as_ref() {
            delegate
                .rebuild_metadata(&storage_root, request.dry_run(), &mut accumulator)
                .await?;
        }
        let response = accumulator.finish();
        if !request.dry_run() {
            let registries = self.affected_registries(&storage_root).await?;
            self.refresh_indexes(&registries, Some(&index)).await;
        }
        Ok(response)
    }

    /// 正式存储对账主流程。
    pub(super) async fn reconcile_storage_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = self.resolve_storage_root(request).await?;
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::StorageReconcile,
            to_slash_path(&storage_root),
            request.dry_run(),
        );
        let indexed_files = count_crate_files(storage_root.join("cargo")).await
            + count_rustup_payload_files(self.rustup.as_ref(), storage_root.clone()).await;
        let remove_missing_records = indexed_files > 0;
        if !remove_missing_records {
            accumulator.record_skipped(
                "storage-index",
                LocalScanFileType::MetadataRecord,
                1,
                "正式存储未发现任何可索引文件，疑似 storage.root 配置错误，本次保留缺失记录",
            );
        }
        let index = self
            .build_local_file_index(&storage_root, request.dry_run())
            .await?;
        self.rebuild_artifact_metadata(
            &storage_root,
            &mut accumulator,
            remove_missing_records,
            Some(&index),
        )
        .await?;
        self.reconcile_cargo_storage(&storage_root, &mut accumulator, Some(&index))
            .await?;
        if let Some(delegate) = self.rustup.as_ref() {
            delegate
                .reconcile_storage(&storage_root, request.dry_run(), &mut accumulator)
                .await?;
        } else {
            accumulator.record_skipped(
                "rustup",
                LocalScanFileType::MetadataRecord,
                1,
                "未注入 rustup 扫描委托，本次跳过 rustup 存储对账",
            );
        }
        let response = accumulator.finish();
        if !request.dry_run() {
            let registries = self.affected_registries(&storage_root).await?;
            self.refresh_indexes(&registries, Some(&index)).await;
        }
        Ok(response)
    }

    /// 解析并校验正式存储根目录。
    ///
    /// 失败时在错误消息里给出实际解析出的绝对路径、缺失的子目录与当前进程工作目录：
    /// `storage.root` 是相对路径时按工作目录解析，报错只给固定文案会让用户无法判断
    /// 是「路径配错」还是「目录为空」。
    pub(super) async fn resolve_storage_root(
        &self,
        request: &LocalScanRequest,
    ) -> Result<PathBuf, AppError> {
        let configured = storage_root_path(&self.storage)?;
        if let Some(requested) = request.root_path.as_deref()
            && !requested.trim().is_empty()
        {
            let requested = std::path::absolute(Path::new(requested.trim())).map_err(io_error)?;
            if !paths_equal(&requested, &configured) {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    format!(
                        "rootPath 必须与 storage.root 一致：服务端解析为 {}，请求传入 {}",
                        display_path(&configured),
                        display_path(&requested)
                    ),
                ));
            }
        }
        if !path_is_dir(&configured).await {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportFileCorrupted,
                format!(
                    "存储根目录不存在：{}（{}）",
                    display_path(&configured),
                    storage_root_hint().await
                ),
            ));
        }
        let has_cargo = path_is_dir(&configured.join("cargo")).await;
        let has_rustup = path_is_dir(&configured.join("rustup")).await;
        if !has_cargo && !has_rustup {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportFileCorrupted,
                format!(
                    "存储根目录下既没有 cargo/ 也没有 rustup/：{}（{}）",
                    display_path(&configured),
                    storage_root_hint().await
                ),
            ));
        }
        Ok(configured)
    }

    /// 重建 artifact 元数据。
    pub(super) async fn rebuild_artifact_metadata(
        &self,
        storage_root: &Path,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        let batch = self.config.local_scan.effective_batch_update_size();
        let mut last_id = 0_i64;
        loop {
            let page = ArtifactEntity::find()
                .filter(ArtifactColumn::Id.gt(last_id))
                .order_by_asc(ArtifactColumn::Id)
                .limit(batch)
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            if page.is_empty() {
                break;
            }
            last_id = page.last().map(|row| row.id).unwrap_or(last_id);
            for artifact in page {
                if let Err(error) = self
                    .rebuild_single_artifact(
                        storage_root,
                        &artifact,
                        accumulator,
                        remove_missing_records,
                        index,
                    )
                    .await
                {
                    accumulator.record_failed(
                        metadata_record_path(&artifact),
                        LocalScanFileType::MetadataRecord,
                        format!("处理制品元数据失败：{}", error.message()),
                    );
                }
            }
        }
        Ok(())
    }

    /// 重建单条 artifact 元数据。
    pub(super) async fn rebuild_single_artifact(
        &self,
        storage_root: &Path,
        artifact: &artifact::Model,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        accumulator.increment_scanned();
        let stored_relative = normalize_relative_slash_path(artifact.storage_path.trim()).ok();
        let mut relative = stored_relative
            .clone()
            .unwrap_or_else(|| invalid_storage_path_label(Path::new(&artifact.storage_path)));
        let mut path = stored_relative
            .as_ref()
            .map(|relative| storage_root.join(relative));
        let mut repaired = false;
        let mut exists = false;
        if let Some(candidate) = path.as_deref()
            && ensure_under_root(storage_root, candidate).is_ok()
            && path_is_file(candidate).await
        {
            exists = true;
        }
        if !exists {
            match find_local_artifact_file(storage_root, artifact, index).await {
                None => {
                    let scope = artifact_scope_root(storage_root, artifact.kind);
                    let conflicts = index
                        .map(|value| {
                            value
                                .find_by_file_name(&artifact.file_name)
                                .iter()
                                .filter(|path| path.starts_with(&scope))
                                .count()
                        })
                        .unwrap_or(0);
                    if conflicts > 1 {
                        accumulator.record_failed(
                            metadata_record_path(artifact),
                            LocalScanFileType::MetadataRecord,
                            "存在多个同名本地文件，无法安全匹配，已保留数据库记录",
                        );
                        return Ok(());
                    }
                    return self
                        .remove_missing_artifact(
                            storage_root,
                            artifact,
                            &relative,
                            stored_relative.as_deref(),
                            accumulator,
                            remove_missing_records,
                        )
                        .await;
                }
                Some(found) => {
                    relative = found;
                    path = Some(storage_root.join(&relative));
                    repaired = true;
                }
            }
        }
        let Some(path) = path.as_deref() else {
            accumulator.record_failed(
                relative,
                LocalScanFileType::MetadataRecord,
                "制品存储路径不合法且无法在本地存储中定位",
            );
            return Ok(());
        };
        let write_cache = !accumulator.dry_run;
        let (sha256, size_bytes) = match index.and_then(|value| value.find_digest_by_path(path)) {
            Some((sha256, size_bytes)) => (sha256.to_owned(), size_bytes),
            None => (
                self.sha256.sha256(path, write_cache).await?,
                file_size(path).await,
            ),
        };
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut updated = artifact.clone();
        let mut active = artifact::ActiveModel {
            id: sea_orm::ActiveValue::Unchanged(artifact.id),
            ..Default::default()
        };
        let mut changed = false;
        if repaired {
            active.storage_path = Set(relative.clone());
            updated.storage_path = relative.clone();
            changed = true;
        }
        if !file_name.is_empty() && file_name != artifact.file_name {
            active.file_name = Set(file_name.clone());
            updated.file_name = file_name;
            changed = true;
        }
        if size_bytes != artifact.size_bytes {
            active.size_bytes = Set(size_bytes);
            updated.size_bytes = size_bytes;
            changed = true;
        }
        if !sha256.eq_ignore_ascii_case(&artifact.sha256) {
            active.sha256 = Set(sha256.clone());
            updated.sha256 = sha256.clone();
            changed = true;
        }
        if changed && !accumulator.dry_run {
            active.updated_at = Set(cratestack_common::time::now().fixed_offset());
            active.update(&self.db).await.map_err(map_db_error)?;
        }
        if repaired {
            let message = if accumulator.dry_run {
                "预检: 将按本地文件修复制品存储路径"
            } else {
                "已按本地文件修复制品存储路径"
            };
            accumulator.record_imported(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                message,
            );
        }
        if changed {
            let message = if accumulator.dry_run {
                "预检: 将刷新制品 size/sha256"
            } else {
                "已刷新制品 size/sha256"
            };
            accumulator.record_imported(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                message,
            );
        } else {
            accumulator.record_skipped(
                relative.clone(),
                LocalScanFileType::MetadataRecord,
                1,
                "制品元数据已一致",
            );
        }
        if artifact.kind == ARTIFACT_KIND_CARGO_CRATE {
            self.ensure_crate_version_for_path(&updated, path, &relative, &sha256, accumulator)
                .await?;
            self.sync_crate_version_storage_path(&updated, path, &relative, accumulator)
                .await?;
        }
        Ok(())
    }

    /// 处理本地文件缺失的 artifact 记录。
    pub(super) async fn remove_missing_artifact(
        &self,
        storage_root: &Path,
        artifact: &artifact::Model,
        relative: &str,
        stored_relative: Option<&str>,
        accumulator: &mut LocalScanAccumulator,
        remove_missing_records: bool,
    ) -> Result<(), AppError> {
        let has_kind_files = match artifact.kind {
            ARTIFACT_KIND_CARGO_CRATE => count_crate_files(storage_root.join("cargo")).await > 0,
            2 => {
                count_rustup_payload_files(self.rustup.as_ref(), storage_root.to_path_buf()).await
                    > 0
            }
            _ => false,
        };
        if !remove_missing_records || !has_kind_files {
            accumulator.record_failed(
                relative.to_owned(),
                LocalScanFileType::MetadataRecord,
                "数据库记录对应文件不存在，且本地存储未找到可对齐文件",
            );
            return Ok(());
        }
        if accumulator.dry_run {
            accumulator.record_deleted(
                relative.to_owned(),
                LocalScanFileType::MetadataRecord,
                "预检: 本地文件不存在，将删除数据库制品记录",
            );
            return Ok(());
        }
        let artifact_id = artifact.id;
        let version_scope = (artifact.kind == ARTIFACT_KIND_CARGO_CRATE)
            .then(|| {
                stored_relative.map(|normalized| {
                    let normalized = normalized.to_owned();
                    let registry = infer_registry_code(&normalized, DEFAULT_REGISTRY);
                    (normalized, registry)
                })
            })
            .flatten();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                if let Some((normalized, registry)) = version_scope {
                    VersionEntity::delete_many()
                        .filter(VersionColumn::StoragePath.eq(normalized))
                        .filter(VersionColumn::RegistryCode.eq(registry))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                }
                ArtifactEntity::delete_by_id(artifact_id)
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)?;
        accumulator.record_deleted(
            relative.to_owned(),
            LocalScanFileType::MetadataRecord,
            "本地文件不存在，已删除数据库制品记录",
        );
        Ok(())
    }

    /// 按本地磁盘同步 crate_version 的存储信息。
    pub(super) async fn sync_crate_version_storage_path(
        &self,
        artifact: &artifact::Model,
        path: &Path,
        relative: &str,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        if artifact.kind != ARTIFACT_KIND_CARGO_CRATE {
            return Ok(());
        }
        let (Some(package_name), Some(package_version)) = (
            artifact.package_name.as_deref(),
            artifact.package_version.as_deref(),
        ) else {
            return Ok(());
        };
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let Some(version) =
            find_crate_version(&self.db, &registry, package_name, package_version).await?
        else {
            return Ok(());
        };
        let size_bytes = file_size(path).await;
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let changed = version.storage_path != relative
            || version.file_name != file_name
            || version.size_bytes != size_bytes
            || !version.sha256.eq_ignore_ascii_case(&artifact.sha256);
        if !changed {
            return Ok(());
        }
        if !accumulator.dry_run {
            crate_version::ActiveModel {
                id: sea_orm::ActiveValue::Unchanged(version.id),
                storage_path: Set(relative.to_owned()),
                file_name: Set(file_name),
                size_bytes: Set(size_bytes),
                sha256: Set(artifact.sha256.clone()),
                updated_at: Set(cratestack_common::time::now().fixed_offset()),
                ..Default::default()
            }
            .update(&self.db)
            .await
            .map_err(map_db_error)?;
        }
        let message = if accumulator.dry_run {
            "预检: 将按本地磁盘刷新 Cargo registry 版本记录"
        } else {
            "已按本地磁盘刷新 Cargo registry 版本记录"
        };
        accumulator.record_imported(
            relative.to_owned(),
            LocalScanFileType::MetadataRecord,
            1,
            message,
        );
        Ok(())
    }

    /// 构建正式存储的本地文件索引。
    pub(super) async fn build_local_file_index(
        &self,
        storage_root: &Path,
        dry_run: bool,
    ) -> Result<LocalFileIndex, AppError> {
        let roots = vec![
            storage_root.join("cargo"),
            storage_root.join("rustup").join("dist-cache"),
            storage_root.join("rustup").join("uploads"),
        ];
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            for root in roots {
                if root.is_dir() {
                    collect_files(&root, &mut files);
                }
            }
            files.retain(|path| is_indexable_file(path));
            files.sort();
            files
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let digests = self.sha256.index_file_digests(&files, !dry_run).await?;
        Ok(LocalFileIndex::from_digests(digests))
    }

    /// 对账 Cargo 正式存储。
    pub(super) async fn reconcile_cargo_storage(
        &self,
        storage_root: &Path,
        accumulator: &mut LocalScanAccumulator,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        let cargo_root = storage_root.join("cargo");
        if !path_is_dir(&cargo_root).await {
            return Ok(());
        }
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            collect_crate_files(&cargo_root, &mut files);
            files.sort();
            files
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        for file in files {
            accumulator.increment_scanned();
            let relative = match storage_relative_slash_path(&file, storage_root) {
                Some(value) => value,
                None => {
                    accumulator.record_failed(
                        invalid_storage_path_label(&file),
                        LocalScanFileType::CargoCrate,
                        "文件不在存储根目录内或包含不合法路径段",
                    );
                    continue;
                }
            };
            if let Err(error) = self
                .reconcile_cargo_crate(&file, &relative, accumulator, index)
                .await
            {
                accumulator.record_failed(relative, LocalScanFileType::CargoCrate, error.message());
            }
        }
        Ok(())
    }

    /// 对账单条 Cargo crate 文件。
    pub(super) async fn reconcile_cargo_crate(
        &self,
        file: &Path,
        relative: &str,
        accumulator: &mut LocalScanAccumulator,
        index: Option<&LocalFileIndex>,
    ) -> Result<(), AppError> {
        let write_cache = !accumulator.dry_run;
        let (sha256, size_bytes) = match index.and_then(|value| value.find_digest_by_path(file)) {
            Some((sha256, size_bytes)) => (sha256.to_owned(), size_bytes),
            None => (
                self.sha256.sha256(file, write_cache).await?,
                file_size(file).await,
            ),
        };
        let existing = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
            .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if let Some(artifact) = existing {
            let file_name = file
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_owned();
            let differs = artifact.size_bytes != size_bytes
                || artifact.storage_path != relative
                || artifact.file_name != file_name
                || !artifact.sha256.eq_ignore_ascii_case(&sha256);
            let mut updated = artifact.clone();
            if differs && !accumulator.dry_run {
                artifact::ActiveModel {
                    id: sea_orm::ActiveValue::Unchanged(artifact.id),
                    storage_path: Set(relative.to_owned()),
                    file_name: Set(file_name.clone()),
                    size_bytes: Set(size_bytes),
                    sha256: Set(sha256.clone()),
                    updated_at: Set(cratestack_common::time::now().fixed_offset()),
                    ..Default::default()
                }
                .update(&self.db)
                .await
                .map_err(map_db_error)?;
                updated.storage_path = relative.to_owned();
                updated.file_name = file_name.clone();
                updated.size_bytes = size_bytes;
                updated.sha256 = sha256.clone();
                accumulator.record_imported(
                    relative,
                    LocalScanFileType::CargoCrate,
                    1,
                    "已按本地磁盘刷新制品记录",
                );
            } else if differs && accumulator.dry_run {
                updated.storage_path = relative.to_owned();
                updated.file_name = file_name.clone();
                updated.size_bytes = size_bytes;
                updated.sha256 = sha256.clone();
                accumulator.record_imported(
                    relative,
                    LocalScanFileType::CargoCrate,
                    1,
                    "预检: 将刷新制品记录",
                );
            } else {
                accumulator.record_skipped(
                    relative,
                    LocalScanFileType::CargoCrate,
                    1,
                    "制品已按本地磁盘登记",
                );
            }
            self.ensure_crate_version_for_path(&updated, file, relative, &sha256, accumulator)
                .await?;
            self.sync_crate_version_storage_path(&updated, file, relative, accumulator)
                .await?;
            return Ok(());
        }
        let metadata = LocalScanService::read_crate_metadata(file).await?;
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let source = crate::rebuild::infer_artifact_source(relative);
        let crate_name = CargoIndexPath::normalize_crate_name(&metadata.name);
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        if accumulator.dry_run {
            accumulator.record_imported(
                relative,
                LocalScanFileType::CargoCrate,
                1,
                "预检: 将补登记直接拷贝的 crate 文件",
            );
            return Ok(());
        }
        let now = cratestack_common::time::now().fixed_offset();
        let inserted = artifact::ActiveModel {
            kind: Set(ARTIFACT_KIND_CARGO_CRATE),
            source: Set(source),
            package_name: Set(Some(crate_name.clone())),
            package_version: Set(Some(metadata.version.clone())),
            file_name: Set(file_name),
            storage_path: Set(relative.to_owned()),
            size_bytes: Set(size_bytes),
            sha256: Set(sha256.clone()),
            content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&self.db)
        .await
        .map_err(map_db_error)?;
        let existing =
            find_crate_version(&self.db, &registry, &crate_name, &metadata.version).await?;
        if existing.is_none() {
            version_active_model(
                &registry,
                &crate_name,
                &metadata,
                &inserted,
                &sha256,
                CRATE_VERSION_SOURCE_LOCAL_SCAN,
                now,
            )?
            .insert(&self.db)
            .await
            .map_err(map_db_error)?;
        }
        accumulator.record_imported(
            relative,
            LocalScanFileType::CargoCrate,
            1,
            "已补登记直接拷贝的 crate 文件",
        );
        Ok(())
    }

    /// 按已存在 artifact 补齐版本元数据。
    pub(super) async fn ensure_crate_version_for_path(
        &self,
        artifact: &artifact::Model,
        file: &Path,
        relative: &str,
        sha256: &str,
        accumulator: &mut LocalScanAccumulator,
    ) -> Result<(), AppError> {
        let metadata = match LocalScanService::read_crate_metadata(file).await {
            Ok(value) => value,
            Err(error) => {
                accumulator.record_failed(
                    relative.to_owned(),
                    LocalScanFileType::CargoCrate,
                    error.message(),
                );
                return Ok(());
            }
        };
        let registry = infer_registry_code(relative, DEFAULT_REGISTRY);
        let crate_name = CargoIndexPath::normalize_crate_name(&metadata.name);
        let existing =
            find_crate_version(&self.db, &registry, &crate_name, &metadata.version).await?;
        if existing.is_none() {
            if !accumulator.dry_run {
                version_active_model(
                    &registry,
                    &crate_name,
                    &metadata,
                    artifact,
                    sha256,
                    CRATE_VERSION_SOURCE_LOCAL_SCAN,
                    cratestack_common::time::now().fixed_offset(),
                )?
                .insert(&self.db)
                .await
                .map_err(map_db_error)?;
            }
            let message = if accumulator.dry_run {
                "预检: 将补齐 Cargo registry 版本元数据"
            } else {
                "已补齐 Cargo registry 版本元数据"
            };
            accumulator.record_imported(
                relative.to_owned(),
                LocalScanFileType::CargoCrate,
                1,
                message,
            );
        }
        Ok(())
    }
}

impl LocalScanService {
    /// 收集受影响 registry：磁盘 Cargo 文件推断出的编码与数据库已有版本编码的并集。
    pub(super) async fn affected_registries(
        &self,
        storage_root: &Path,
    ) -> Result<Vec<String>, AppError> {
        let mut registries = vec![DEFAULT_REGISTRY.to_owned()];
        let cargo_root = storage_root.join("cargo");
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            if cargo_root.is_dir() {
                collect_crate_files(&cargo_root, &mut files);
            }
            files
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        for file in files {
            if let Some(relative) = storage_relative_slash_path(&file, storage_root) {
                registries.push(infer_registry_code(&relative, DEFAULT_REGISTRY));
            }
        }
        let existing = VersionEntity::find()
            .select_only()
            .column(VersionColumn::RegistryCode)
            .distinct()
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for code in existing {
            let trimmed = code.trim();
            if !trimmed.is_empty() {
                registries.push(trimmed.to_owned());
            }
        }
        registries.sort();
        registries.dedup();
        Ok(registries)
    }
}

/// 错误消息里展示的绝对路径，统一使用正斜杠。
fn display_path(path: &Path) -> String {
    to_slash_path(path)
}

/// 存储根配置提示：说明相对路径的解析基准与覆盖方式。
async fn storage_root_hint() -> String {
    let cwd = tokio::task::spawn_blocking(|| std::env::current_dir().ok())
        .await
        .ok()
        .flatten();
    let cwd = cwd
        .map(|dir| to_slash_path(&dir))
        .unwrap_or_else(|| "未知".to_owned());
    format!(
        "storage.root 为相对路径时按进程工作目录解析，当前工作目录为 {cwd}，可用环境变量 CRATESTACK_STORAGE__ROOT 指定绝对路径"
    )
}
