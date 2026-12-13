//! runner 子模块。

use super::*;

impl LocalScanService {
    /// 后台执行扫描任务。
    pub async fn run_task(&self, job_id: i64) {
        let lifecycle = JobLifecycle::new(self.db.clone());
        let Ok(job) = lifecycle.require_job(job_id).await else {
            return;
        };
        if job.status != JobStatus::Pending.code() || require_local_scan_job(&job).is_err() {
            return;
        }
        if !matches!(lifecycle.mark_running(job_id, 1).await, Ok(true)) {
            return;
        }
        let request = match read_task_request(&job) {
            Ok(value) => value,
            Err(error) => {
                let _ = lifecycle.mark_failed(job_id, error.message(), None).await;
                return;
            }
        };
        let scan_type = match request
            .scan_type
            .ok_or_else(|| AppError::new(ErrorCode::LocalScanTypeRequired))
            .and_then(LocalScanType::from_code)
        {
            Ok(value) => value,
            Err(error) => {
                let _ = lifecycle.mark_failed(job_id, error.message(), None).await;
                return;
            }
        };
        let scan_request = LocalScanRequest {
            root_path: request.root_path.clone(),
            dry_run: Some(request.dry_run()),
        };
        match self.execute(scan_type, &scan_request).await {
            Ok(response) => {
                let payload = serde_json::to_string(&response).ok();
                if response.failed > 0 {
                    let _ = lifecycle
                        .mark_failed(
                            job_id,
                            "存在失败条目，请查看任务结果明细",
                            payload.as_deref(),
                        )
                        .await;
                } else {
                    let _ = lifecycle.mark_success(job_id, payload.as_deref()).await;
                }
            }
            Err(error) => {
                let _ = lifecycle
                    .mark_failed(job_id, &safe_message(&error, "本地扫描失败"), None)
                    .await;
            }
        }
    }

    /// 定时扫描入口：enabled 为 false 时直接返回 None。
    pub async fn scheduled_scan(&self) -> Result<Option<LocalScanResponse>, AppError> {
        if !self.config.local_scan.enabled {
            return Ok(None);
        }
        let request = LocalScanRequest {
            root_path: None,
            dry_run: Some(false),
        };
        self.scan_import_inbox(&request).await.map(Some)
    }

    /// 提交后台任务：优先投递到任务队列，队列不可用时回退直接 spawn。
    pub(super) async fn enqueue(&self, job_id: i64, job_type: JobType) {
        if let Some(queue) = self.queue.as_ref()
            && queue.submit(JobTask::new(job_id, job_type)).is_ok()
        {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                let service = self.clone();
                handle.spawn(async move { service.run_task(job_id).await });
            }
            Err(error) => {
                tracing::error!(error = %error, job_id, "提交本地扫描后台任务失败");
                let _ = JobLifecycle::new(self.db.clone())
                    .mark_pending_failed(job_id, "提交本地扫描后台任务失败，请重试")
                    .await;
            }
        }
    }

    /// 获取扫描租约。
    pub(super) async fn acquire_lease(&self) -> Result<String, AppError> {
        let token = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let expires_at = now + self.config.local_scan.lease_ttl_ms as i64;
        let updated = LeaseEntity::update_many()
            .col_expr(LeaseColumn::OwnerToken, Expr::value(Some(token.clone())))
            .col_expr(LeaseColumn::ExpiresAt, Expr::value(expires_at))
            .col_expr(
                LeaseColumn::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .filter(
                Condition::any()
                    .add(LeaseColumn::OwnerToken.is_null())
                    .add(LeaseColumn::ExpiresAt.lte(now)),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if updated.rows_affected > 0 {
            return Ok(token);
        }
        let existing = LeaseEntity::find()
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if existing.is_none() {
            let now_at = Utc::now().fixed_offset();
            let active = local_scan_lease::ActiveModel {
                lock_name: Set(LEASE_LOCK_NAME.to_owned()),
                owner_token: Set(Some(token.clone())),
                expires_at: Set(expires_at),
                created_at: Set(now_at),
                updated_at: Set(now_at),
                ..Default::default()
            };
            if active.insert(&self.db).await.is_ok() {
                return Ok(token);
            }
        }
        Err(AppError::new(ErrorCode::LocalScanAlreadyRunning))
    }

    /// 释放扫描租约。
    pub(super) async fn release_lease(&self, token: &str) {
        let result = LeaseEntity::update_many()
            .col_expr(LeaseColumn::OwnerToken, Expr::value(Some(String::new())))
            .col_expr(LeaseColumn::ExpiresAt, Expr::value(0_i64))
            .col_expr(
                LeaseColumn::UpdatedAt,
                Expr::value(Utc::now().fixed_offset()),
            )
            .filter(LeaseColumn::LockName.eq(LEASE_LOCK_NAME))
            .filter(LeaseColumn::OwnerToken.eq(token))
            .exec(&self.db)
            .await;
        if let Err(error) = result {
            tracing::warn!(error = %error, "释放本地扫描租约失败");
        }
    }

    /// 导入收件箱扫描主流程。
    pub(super) async fn scan_import_inbox_inner(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let storage_root = storage_root_path(&self.storage)?;
        let default_root = self
            .config
            .local_scan
            .effective_import_inbox_root(&storage_root);
        let inbox_root = resolve_scan_root(request, &default_root)?;
        let dry_run = request.dry_run();
        if !dry_run {
            create_inbox_directories(&inbox_root)?;
        }
        let mut accumulator = LocalScanAccumulator::new(
            LocalScanType::ImportInbox,
            to_slash_path(&inbox_root),
            dry_run,
        );
        let mut remaining = normalize_max_files(self.config.local_scan.max_files_per_run);
        let mut touched: Vec<String> = Vec::new();
        for (child, file_type) in [
            (CARGO_CRATES_DIR, LocalScanFileType::CargoCrate),
            (CARGO_BUNDLES_DIR, LocalScanFileType::CargoRepositoryBundle),
            (RUSTUP_FILES_DIR, LocalScanFileType::RustupFile),
            (
                RUSTUP_SNAPSHOTS_DIR,
                LocalScanFileType::RustupRepositoryBundle,
            ),
        ] {
            remaining = self
                .scan_inbox_directory(
                    &inbox_root,
                    child,
                    file_type,
                    remaining,
                    &mut accumulator,
                    &mut touched,
                )
                .await?;
        }
        let response = accumulator.finish();
        if !dry_run {
            self.refresh_indexes(&touched).await;
        }
        Ok(response)
    }

    /// 扫描单个收件箱子目录，返回剩余可处理文件数。
    pub(super) async fn scan_inbox_directory(
        &self,
        inbox_root: &Path,
        child: &str,
        file_type: LocalScanFileType,
        remaining: i64,
        accumulator: &mut LocalScanAccumulator,
        touched: &mut Vec<String>,
    ) -> Result<i64, AppError> {
        if remaining == 0 {
            return Ok(remaining);
        }
        let directory = inbox_root.join(child);
        ensure_under_root(inbox_root, &directory)?;
        if !directory.is_dir() {
            return Ok(remaining);
        }
        let processed_root = inbox_root.join(PROCESSED_DIR);
        let failed_root = inbox_root.join(FAILED_DIR);
        let mut files = Vec::new();
        collect_files(&directory, &mut files);
        files.retain(|path| !path.starts_with(&processed_root) && !path.starts_with(&failed_root));
        files.sort();
        // 多卷离线包必须整组处理，按「扫描单元」分组后再截断，
        // 否则分卷会被拆到下一轮扫描而永远等不到清单。
        let mut units = group_inbox_files(files, file_type);
        if remaining >= 0 {
            units.truncate(remaining as usize);
        }
        let total = units.len() as i64;
        if !accumulator.dry_run {
            let batch: Vec<PathBuf> = units.iter().flatten().cloned().collect();
            self.wait_for_quiet_period(&batch).await;
        }
        for unit in units {
            self.process_inbox_unit(inbox_root, &unit, file_type, accumulator, touched)
                .await;
        }
        if remaining < 0 {
            Ok(-1)
        } else {
            Ok(remaining - total)
        }
    }

    /// 等待本批文件进入稳定静默期。
    ///
    /// 空批次不等待：收件箱的四个子目录每次扫描都会被遍历，空目录不该各自空等一个
    /// 静默期（默认 3 秒 × 4 个目录 = 12 秒纯空转）。
    pub(super) async fn wait_for_quiet_period(&self, files: &[PathBuf]) {
        let quiet = self.config.local_scan.stable_quiet_period_ms as i64;
        if quiet <= 0 || files.is_empty() {
            return;
        }
        let now = Utc::now().timestamp_millis();
        let latest = files
            .iter()
            .filter_map(|path| modified_millis(path))
            .max()
            .unwrap_or(now);
        let ready_at = latest + quiet;
        if ready_at > now {
            let wait = (ready_at - now).max(0) as u64;
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        }
    }

    /// 处理一个收件箱扫描单元。
    ///
    /// 单元通常只含一个文件；多卷 rustup 离线包的清单与全部分卷会落在同一单元里，
    /// 由清单触发一次整组导入，成功后整组归档，失败则整组进 failed 目录。
    pub(super) async fn process_inbox_unit(
        &self,
        inbox_root: &Path,
        unit: &[PathBuf],
        file_type: LocalScanFileType,
        accumulator: &mut LocalScanAccumulator,
        touched: &mut Vec<String>,
    ) {
        let Some(entry) = unit.first() else {
            return;
        };
        accumulator.increment_scanned();
        let relative = relative_text(inbox_root, entry);
        for file in unit {
            if let Err(error) = ensure_under_root(inbox_root, file) {
                let failed = relative_text(inbox_root, file);
                accumulator.record_failed(failed, file_type, error.message());
                return;
            }
        }
        if !is_expected_inbox_file(file_type, entry) {
            accumulator.record_skipped(relative, file_type, 1, "文件后缀不匹配，已跳过");
            return;
        }
        // 分卷不能单独导入：同目录缺少清单时整组跳过，等待清单到位后一起处理。
        if matches!(file_type, LocalScanFileType::RustupRepositoryBundle)
            && is_multivolume_volume(entry)
            && !has_multivolume_manifest(unit)
        {
            accumulator.record_skipped(relative, file_type, 1, "多卷离线包缺少清单，等待同批清单");
            return;
        }
        if accumulator.dry_run {
            accumulator.record_skipped(relative, file_type, 1, "预检模式未执行导入");
            return;
        }
        let quiet = self.config.local_scan.stable_quiet_period_ms as i64;
        let latest = unit.iter().filter_map(|path| modified_millis(path)).max();
        if let Some(modified) = latest
            && Utc::now().timestamp_millis() - modified < quiet
        {
            accumulator.record_skipped(relative, file_type, 1, "文件仍在变化，等待下次扫描");
            return;
        }
        match self.import_file(entry, file_type).await {
            Ok(outcome) => {
                if outcome.imported > 0 {
                    accumulator.record_imported(
                        relative.clone(),
                        file_type,
                        outcome.imported,
                        outcome.message.clone(),
                    );
                }
                if outcome.skipped > 0 {
                    accumulator.record_skipped(
                        relative.clone(),
                        file_type,
                        outcome.skipped,
                        outcome.message,
                    );
                }
                if let Some(code) = outcome.registry_code {
                    touched.push(code);
                }
                for file in unit_archive_targets(unit, &outcome.consumed) {
                    match archive_inbox_file(inbox_root, &file, PROCESSED_DIR) {
                        Ok(ArchiveOutcome::Moved) => accumulator.record_moved(1),
                        Ok(ArchiveOutcome::Copied) => accumulator.record_copied(1),
                        Err(error) => accumulator.record_failed(
                            relative_text(inbox_root, &file),
                            file_type,
                            error.message(),
                        ),
                    }
                }
            }
            Err(error) => {
                accumulator.record_failed(relative, file_type, error.message());
                for file in unit_archive_targets(unit, &[]) {
                    if let Err(archive_error) = archive_inbox_file(inbox_root, &file, FAILED_DIR) {
                        tracing::warn!(
                            error = %archive_error.message(),
                            "本地扫描失败文件归档失败"
                        );
                    }
                }
            }
        }
    }

    /// 导入单个收件箱文件。
    pub(super) async fn import_file(
        &self,
        file: &Path,
        file_type: LocalScanFileType,
    ) -> Result<ImportOutcome, AppError> {
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        match file_type {
            LocalScanFileType::CargoCrate => {
                // 本地扫描读的是本机落盘文件，不经过任何网络传输，因此不受
                // `deployment.direct_upload_enabled`（HTTP 直传能力）约束：内网离线部署下
                // 这正是唯一的制品入库途径。见 docs/operations/deployment.md「内网离线导入」。
                let registry = self.import_crate_file(file, &file_name).await?;
                Ok(ImportOutcome::new(
                    1,
                    0,
                    format!("crate 已导入: {file_name}"),
                    Some(registry),
                ))
            }
            LocalScanFileType::CargoRepositoryBundle => {
                let service = CargoRepositoryImportService::new(
                    self.db.clone(),
                    self.storage.clone(),
                    self.config.cargo.import.clone(),
                )
                .with_capacity(Some(self.config.import_capacity.clone()));
                let response = service
                    .import_bundle_from_path(file.to_path_buf(), "")
                    .await?;
                Ok(ImportOutcome::new(
                    response.imported,
                    response.skipped,
                    "Cargo v2 仓库包已导入".to_owned(),
                    Some(response.completeness.registry_code),
                ))
            }
            LocalScanFileType::RustupFile | LocalScanFileType::RustupRepositoryBundle => {
                let scan_file_type = if matches!(file_type, LocalScanFileType::RustupFile) {
                    RustupScanFileType::RustupFile
                } else {
                    RustupScanFileType::RustupRepositoryBundle
                };
                let Some(delegate) = self.rustup.as_ref() else {
                    return Ok(ImportOutcome::new(
                        0,
                        1,
                        "未注入 rustup 扫描委托，本次跳过".to_owned(),
                        None,
                    ));
                };
                let outcome = delegate.import_inbox_file(file, scan_file_type).await?;
                let mut imported =
                    ImportOutcome::new(outcome.imported, outcome.skipped, outcome.message, None);
                imported.consumed = outcome.consumed;
                Ok(imported)
            }
            LocalScanFileType::MetadataRecord => Ok(ImportOutcome::new(
                0,
                1,
                "元数据记录不能作为导入文件处理".to_owned(),
                None,
            )),
        }
    }

    /// 导入单个 crate 文件并返回 registry 编码。
    pub(super) async fn import_crate_file(
        &self,
        file: &Path,
        file_name: &str,
    ) -> Result<String, AppError> {
        if !file_name.ends_with(".crate") {
            return Err(AppError::new(ErrorCode::CrateFileSuffixInvalid));
        }
        let metadata = manifest::read_metadata(file)?;
        let crate_name = CargoIndexPath::parse_crate_name(&metadata.name)?;
        let semver_key = uniqueness_key(&metadata.version)?;
        let display_name = CargoIndexPath::normalize_crate_display_name(&metadata.name)?;
        let relative = format!(
            "cargo/hosted/uploads/{}-{}",
            uuid::Uuid::new_v4(),
            file_name
        );
        let storage = self.storage.clone();
        let source = file.to_path_buf();
        let relative_for_save = relative.clone();
        let stored = tokio::task::spawn_blocking(move || {
            storage.save_file(Path::new(&relative_for_save), &source)
        })
        .await
        .map_err(join_error)??;
        let size_bytes = stored.size as i64;
        let sha256 = stored.sha256.clone();
        let now = Utc::now().fixed_offset();
        let db = self.db.clone();
        let crate_name_owned = crate_name.clone();
        let version = metadata.version.clone();
        let file_name_owned = file_name.to_owned();
        let relative_owned = relative.clone();
        let result = db
            .transaction::<_, (), AppError>(move |txn| {
                Box::pin(async move {
                    let existing = ArtifactEntity::find()
                        .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
                        .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
                        .one(txn)
                        .await
                        .map_err(map_db_error)?;
                    if existing.is_none() {
                        artifact::ActiveModel {
                            kind: Set(ARTIFACT_KIND_CARGO_CRATE),
                            source: Set(ARTIFACT_SOURCE_CLI_UPLOAD),
                            package_name: Set(Some(crate_name_owned.clone())),
                            package_version: Set(Some(version.clone())),
                            file_name: Set(file_name_owned.clone()),
                            storage_path: Set(relative_owned.clone()),
                            size_bytes: Set(size_bytes),
                            sha256: Set(sha256.clone()),
                            content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
                            created_at: Set(now),
                            updated_at: Set(now),
                            ..Default::default()
                        }
                        .insert(txn)
                        .await
                        .map_err(map_db_error)?;
                    }
                    let found = VersionEntity::find()
                        .filter(VersionColumn::RegistryCode.eq(DEFAULT_REGISTRY))
                        .filter(VersionColumn::CrateName.eq(crate_name_owned.as_str()))
                        .filter(VersionColumn::SemverKey.eq(semver_key.as_str()))
                        .one(txn)
                        .await
                        .map_err(map_db_error)?;
                    if found.is_none() {
                        crate_version::ActiveModel {
                            registry_code: Set(DEFAULT_REGISTRY.to_owned()),
                            crate_name: Set(crate_name_owned),
                            crate_display_name: Set(Some(display_name)),
                            crate_version: Set(version),
                            semver_key: Set(Some(semver_key)),
                            dependencies_json: Set(default_text(&metadata.dependencies_json, "[]")),
                            features_json: Set(default_text(&metadata.features_json, "{}")),
                            features2_json: Set(metadata.features2_json.clone()),
                            links: Set(metadata.links.clone()),
                            rust_version: Set(metadata.rust_version.clone()),
                            description: Set(normalize_optional(metadata.description.as_deref())),
                            license: Set(normalize_optional(metadata.license.as_deref())),
                            license_file: Set(normalize_optional(metadata.license_file.as_deref())),
                            readme: Set(normalize_optional(metadata.readme.as_deref())),
                            documentation: Set(normalize_optional(
                                metadata.documentation.as_deref(),
                            )),
                            homepage: Set(normalize_optional(metadata.homepage.as_deref())),
                            repository: Set(normalize_optional(metadata.repository.as_deref())),
                            keywords_json: Set(metadata.keywords_json.clone()),
                            categories_json: Set(metadata.categories_json.clone()),
                            publisher: Set(None),
                            downloads: Set(0),
                            last_downloaded_at: Set(None),
                            yanked: Set(false),
                            size_bytes: Set(size_bytes),
                            sha256: Set(sha256),
                            file_name: Set(file_name_owned),
                            storage_path: Set(relative_owned),
                            source: Set(CRATE_VERSION_SOURCE_CLI_UPLOAD),
                            created_at: Set(now),
                            updated_at: Set(now),
                            ..Default::default()
                        }
                        .insert(txn)
                        .await
                        .map_err(map_db_error)?;
                    }
                    Ok(())
                })
            })
            .await;
        if let Err(error) = result {
            let storage = self.storage.clone();
            let cleanup = relative.clone();
            let _ = tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup))).await;
            return Err(map_txn_error(error));
        }
        Ok(DEFAULT_REGISTRY.to_owned())
    }

    /// 刷新受影响的 Cargo 索引。
    pub(super) async fn refresh_indexes(&self, registries: &[String]) {
        let mut unique: Vec<String> = Vec::new();
        for code in registries {
            let trimmed = code.trim();
            if trimmed.is_empty() || unique.iter().any(|item| item == trimmed) {
                continue;
            }
            unique.push(trimmed.to_owned());
        }
        for registry in unique {
            let service = crate::rebuild::CargoIndexRebuildService::new(
                self.db.clone(),
                self.storage.clone(),
            );
            if let Err(error) = service.rebuild(&registry).await {
                tracing::warn!(error = %error.message(), registry, "本地扫描后刷新索引失败");
            }
        }
    }
}
