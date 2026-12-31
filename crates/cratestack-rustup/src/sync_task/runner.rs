//! runner 子模块。

use super::*;
use crate::channel_scope::{ScopeFile, select_file_indices};
use crate::update_root::RustupUpdateRootSyncService;
use sea_orm::QuerySelect;
use std::collections::HashSet;

/// 延迟重调度/回收的最大尝试次数与退避上限，避免数据库持续故障时无限派生后台任务。
const DELAYED_RETRY_MAX_ATTEMPTS: u32 = 8;
const DELAYED_RETRY_MAX_DELAY_MS: u64 = 30_000;

fn next_delayed_retry_delay(delay: Duration) -> Duration {
    let next_ms = u64::try_from(delay.as_millis())
        .unwrap_or(DELAYED_RETRY_MAX_DELAY_MS)
        .saturating_mul(2)
        .min(DELAYED_RETRY_MAX_DELAY_MS);
    Duration::from_millis(next_ms)
}

fn parse_i64_list(raw: &str) -> Result<Vec<i64>, AppError> {
    serde_json::from_str(raw)
        .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))
}

impl RustupSyncTaskService {
    /// 队列入口：payload 携带 run_token。
    pub async fn run_queued_job(&self, task_id: i64, run_token: String) -> Result<(), AppError> {
        self.run_task(task_id, run_token).await
    }

    /// 后台执行同步任务。
    ///
    /// 同步任务以自己的 rustup_sync_task 表为准（run_token 保证幂等，job 表只是镜像），
    /// 因此这里不使用 job 表租约：失败时把同步任务写成失败终态并返回 Err，
    /// 由队列按重试预算重投；重投时 try_claim_pending_task 会挡住已进入失败态的任务。
    pub async fn run_task(&self, task_id: i64, run_token: String) -> Result<(), AppError> {
        if run_token.is_empty() {
            return Ok(());
        }
        let Some(task) = self.find_task(task_id).await else {
            return Ok(());
        };
        if !is_current_run(&task, &run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            if let Err(error) = self.mark_stopped_or_paused(&task, &run_token).await {
                tracing::warn!(task_id, %error, "更新 rustup 同步任务暂停/停止状态失败");
            }
            return Ok(());
        }
        match self.try_claim_pending_task(task_id, &run_token).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => {
                tracing::warn!(task_id, error = %error, "rustup 同步任务领取失败");
                return Err(error);
            }
        }
        match self.run_task_inner(task_id, &run_token).await {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ErrorCode::ArtifactFileNotFound => {
                tracing::info!(task_id, "rustup 同步任务在运行期间被删除，后台任务幂等退出");
                Ok(())
            }
            Err(error) => {
                let message = describe_error(&error);
                if let Err(failure) = self.fail_task(task_id, &message, &run_token).await {
                    tracing::warn!(task_id, error = %failure, "rustup 同步任务失败态写入失败");
                    return Err(failure);
                }
                Err(error)
            }
        }
    }

    pub(super) async fn run_task_inner(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let task = self.require_task(task_id).await?;
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        self.ensure_metadata(&task, run_token).await?;
        let task = self.require_task(task_id).await?;
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            self.mark_stopped_or_paused(&task, run_token).await?;
            return Ok(());
        }
        if task.sync_mode == SNAPSHOT_MODE_METADATA {
            if task.include_rustup {
                if !self
                    .mark_running_phase(task_id, TASK_PHASE_UPDATE_ROOT, run_token)
                    .await?
                {
                    return Ok(());
                }
                self.prefetch_update_root(&task).await?;
                let current = self.require_task(task_id).await?;
                if current.pause_requested || current.stop_requested {
                    self.mark_stopped_or_paused(&current, run_token).await?;
                    return Ok(());
                }
            }
            self.finish_task(task_id, run_token).await?;
            return Ok(());
        }
        if !self
            .mark_running_phase(task_id, TASK_PHASE_PLANNING, run_token)
            .await?
        {
            return Ok(());
        }
        self.plan_files(task_id, run_token).await?;
        if task.include_rustup {
            // update-root 预缓存与 dist 文件下载并发执行，任务阶段单独标记，
            // 期间即使 dist 文件全部结束也不能直接判定终态（预缓存仍可能失败）。
            if !self
                .mark_running_phase(task_id, TASK_PHASE_UPDATE_ROOT, run_token)
                .await?
            {
                return Ok(());
            }
            self.enqueue_pending_files(task_id, run_token).await?;
            let current = self.require_task(task_id).await?;
            if !is_current_run(&current, run_token) {
                return Ok(());
            }
            if current.pause_requested || current.stop_requested {
                self.mark_stopped_or_paused(&current, run_token).await?;
                return Ok(());
            }
            self.prefetch_update_root(&current).await?;
            if !self
                .mark_running_phase(task_id, TASK_PHASE_DOWNLOADING, run_token)
                .await?
            {
                return Ok(());
            }
        } else {
            if !self
                .mark_running_phase(task_id, TASK_PHASE_DOWNLOADING, run_token)
                .await?
            {
                return Ok(());
            }
            self.enqueue_pending_files(task_id, run_token).await?;
        }
        self.refresh_task_counters(task_id).await?;
        Ok(())
    }

    /// 按创建任务时的代理快照预缓存 rustup update-root 资源。
    pub(super) async fn prefetch_update_root(
        &self,
        task: &rustup_sync_task::Model,
    ) -> Result<(), AppError> {
        let proxies = self.task_proxies(task.id).await?;
        let endpoints: Vec<EffectiveProxyEndpoint> = proxies
            .iter()
            .map(ProxySnapshot::from_model)
            .map(|snapshot| snapshot.to_endpoint())
            .collect();
        let host_triples = read_string_list(task.host_triples_json.as_deref())?;
        let service = RustupUpdateRootSyncService::new(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
        )
        .with_health(Arc::clone(&self.health))
        .with_runtime(Arc::clone(&self.runtime));
        service
            .sync(&host_triples, &[], &endpoints)
            .await
            .map_err(|error| {
                let message = format!("rustup update-root 预缓存失败: {}", describe_error(&error));
                AppError::with_message(ErrorCode::CargoExportDownloadFailed, message)
                    .with_source(error)
            })?;
        Ok(())
    }

    pub(super) async fn ensure_metadata(
        &self,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        if let Some(snapshot_id) = task.snapshot_id {
            let snapshot =
                cratestack_infra::entity::rustup_snapshot::Entity::find_by_id(snapshot_id)
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)?
                    .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
            if snapshot.version.trim().is_empty() {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "快照尚未解析出版本，无法补拉",
                ));
            }
            if let Some(resolved) = task.resolved_version.as_deref()
                && !resolved.trim().is_empty()
                && resolved.trim() != snapshot.version.trim()
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "补拉必须沿用快照版本",
                ));
            }
            // 快照补拉与补齐缓存直接复用已有快照，不再访问上游元数据。
            return Ok(());
        }
        let proxies = self.task_proxies(task.id).await?;
        let endpoints: Vec<EffectiveProxyEndpoint> = proxies
            .iter()
            .map(ProxySnapshot::from_model)
            .map(|snapshot| snapshot.to_endpoint())
            .collect();
        let request = RustupSnapshotSyncRequest {
            version: task.requested_version.clone(),
            // 任务类型可能是元数据、选中范围或完整同步；新建快照必须保留任务声明的模式，
            // 否则 FULL 任务会被降级为 METADATA，后续本地扫描会误取消 selected 文件。
            mode: Some(task.sync_mode),
            // update-root 由任务编排在文件下载阶段并发预缓存，元数据阶段只拉清单。
            include_rustup: false,
            host_triples: read_string_list(task.host_triples_json.as_deref())?,
            target_triples: read_string_list(task.target_triples_json.as_deref())?,
            components: read_string_list(task.components_json.as_deref())?,
        };
        let snapshot = self
            .snapshot_sync()
            .sync_snapshot(&request, &endpoints)
            .await?;
        rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::SnapshotId,
                Expr::value(Some(snapshot.id)),
            )
            .col_expr(
                rustup_sync_task::Column::ResolvedVersion,
                Expr::value(Some(snapshot.version.clone())),
            )
            .col_expr(
                rustup_sync_task::Column::TotalFiles,
                Expr::value(snapshot.total_files),
            )
            .col_expr(
                rustup_sync_task::Column::TotalBytes,
                Expr::value(snapshot.total_bytes),
            )
            .col_expr(
                rustup_sync_task::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task::Column::Id.eq(task.id))
            .filter(rustup_sync_task::Column::JobrunrJobId.eq(run_token))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    pub(super) async fn plan_files(&self, task_id: i64, run_token: &str) -> Result<(), AppError> {
        let backend = self.db.get_database_backend();
        let run_token = run_token.to_owned();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let task = with_row_lock(rustup_sync_task::Entity::find_by_id(task_id), backend)
                    .one(txn)
                    .await
                    .map_err(map_db_error)?;
                let Some(task) = task else {
                    return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
                };
                if !is_current_run(&task, &run_token)
                    || task.status != TASK_STATUS_RUNNING
                    || task.pause_requested
                    || task.stop_requested
                {
                    return Ok(());
                }
                let Some(snapshot_id) = task.snapshot_id else {
                    return Ok(());
                };
                let hosts = read_string_list(task.host_triples_json.as_deref())?;
                let targets = read_string_list(task.target_triples_json.as_deref())?;
                let components = read_string_list(task.components_json.as_deref())?;
                if task.sync_mode != crate::snapshot_sync::SNAPSHOT_MODE_FULL
                    && hosts.is_empty()
                    && targets.is_empty()
                    && components.is_empty()
                {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "同步范围不能为空：请至少选择一个主机平台、目标平台或组件",
                    ));
                }
                let files = rustup_package_file::Entity::find()
                    .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                    .filter(rustup_package_file::Column::Available.eq(true))
                    .order_by_asc(rustup_package_file::Column::PackageName)
                    .order_by_asc(rustup_package_file::Column::FileName)
                    .all(txn)
                    .await
                    .map_err(map_db_error)?;
                let scope_files: Vec<ScopeFile<'_>> = files
                    .iter()
                    .map(|file| ScopeFile {
                        package_name: &file.package_name,
                        host_triple: file.host_triple.as_deref(),
                        target_triple: file.target_triple.as_deref(),
                    })
                    .collect();
                let indices = select_file_indices(
                    &scope_files,
                    &hosts,
                    &targets,
                    &components,
                    task.sync_mode,
                    crate::snapshot_sync::SNAPSHOT_MODE_FULL,
                );
                let scope_file_ids: Option<HashSet<i64>> = task
                    .scope_file_ids
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .map(parse_i64_list)
                    .transpose()?
                    .map(|ids| ids.into_iter().collect());
                let skip_file_ids: HashSet<i64> = task
                    .skip_file_ids
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .map(parse_i64_list)
                    .transpose()?
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                let selected: Vec<&rustup_package_file::Model> = indices
                    .iter()
                    .map(|index| &files[*index])
                    .filter(|file| {
                        scope_file_ids
                            .as_ref()
                            .is_none_or(|ids| ids.contains(&file.id))
                    })
                    .collect();
                if selected.is_empty() {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "所选范围内没有可下载的 rustup 文件，请检查版本、平台与组件",
                    ));
                }
                if task.preserve_selected {
                    // 补齐缓存不改变快照已选范围，只追加任务文件。
                } else {
                    // 同一快照可能被多次同步，先清空旧选择，范围以最近一次任务规划为准。
                    rustup_package_file::Entity::update_many()
                        .col_expr(rustup_package_file::Column::Selected, Expr::value(false))
                        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                    let selected_ids: Vec<i64> = selected.iter().map(|file| file.id).collect();
                    for chunk in selected_ids.chunks(FILE_INSERT_CHUNK) {
                        rustup_package_file::Entity::update_many()
                            .col_expr(rustup_package_file::Column::Selected, Expr::value(true))
                            .filter(rustup_package_file::Column::Id.is_in(chunk.to_vec()))
                            .exec(txn)
                            .await
                            .map_err(map_db_error)?;
                    }
                }
                let existing: HashSet<i64> = rustup_sync_task_file::Entity::find()
                    .select_only()
                    .column(rustup_sync_task_file::Column::Id)
                    .column(rustup_sync_task_file::Column::RustupPackageFileId)
                    .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
                    .into_tuple::<(i64, i64)>()
                    .all(txn)
                    .await
                    .map_err(map_db_error)?
                    .into_iter()
                    .map(|(_, rustup_package_file_id)| rustup_package_file_id)
                    .collect();
                let now = cratestack_common::time::now().fixed_offset();
                // 先收集再分块批量插入：全量同步一次可能规划上万条文件，
                // 逐条 INSERT 会让事务内产生同样数量的往返。
                let rows: Vec<rustup_sync_task_file::ActiveModel> = selected
                    .into_iter()
                    .filter(|file| !existing.contains(&file.id))
                    .map(|file| {
                        let cache_path = dist_cache_path(&dist_request_path(&file.upstream_url));
                        rustup_sync_task_file::ActiveModel {
                            task_id: Set(task_id),
                            snapshot_id: Set(snapshot_id),
                            rustup_package_file_id: Set(file.id),
                            run_token: Set(Some(run_token.to_owned())),
                            status: Set(if skip_file_ids.contains(&file.id) {
                                FILE_STATUS_SKIPPED
                            } else {
                                FILE_STATUS_PENDING
                            }),
                            upstream_url: Set(file.upstream_url.clone()),
                            cache_path: Set(cache_path),
                            expected_sha256: Set(normalize_hash(file.sha256.as_deref())),
                            expected_size_bytes: Set(file.size_bytes.max(0)),
                            downloaded_bytes: Set(0),
                            retry_count: Set(0),
                            created_at: Set(now),
                            updated_at: Set(now),
                            ..Default::default()
                        }
                    })
                    .collect();
                for chunk in rows.chunks(FILE_INSERT_CHUNK) {
                    rustup_sync_task_file::Entity::insert_many(chunk.to_vec())
                        .exec_without_returning(txn)
                        .await
                        .map_err(map_db_error)?;
                }
                Ok(())
            })
        })
        .await
        .map_err(map_txn_error)?;
        self.refresh_task_counters(task_id).await
    }

    pub(super) async fn enqueue_pending_files(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let files = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_PAUSED]),
            )
            .order_by_asc(rustup_sync_task_file::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if files.is_empty() {
            return Ok(());
        }
        let Some(task) = self.find_task(task_id).await else {
            return Ok(());
        };
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            self.mark_stopped_or_paused(&task, run_token).await?;
            return Ok(());
        }
        rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_QUEUED),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(
                rustup_sync_task_file::Column::Status
                    .is_in([FILE_STATUS_PENDING, FILE_STATUS_PAUSED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if let Err(error) = self.dispatch_queued_files(task_id, run_token).await {
            tracing::warn!(
                task_id,
                error = %error,
                "派发 rustup 队列文件失败，稍后重试"
            );
            self.schedule_dispatch_later(task_id, run_token, Duration::from_secs(2));
        }
        Ok(())
    }

    /// 投递后台同步任务。
    ///
    /// 只允许经任务队列派发：队列未启用或投递失败时把同步任务写成失败终态，
    /// 不回退 tokio::spawn，避免绕过 worker 数与并发上限。
    pub(super) fn spawn_run_task(&self, task_id: i64, run_token: String) {
        let Some(queue) = self.queue.as_ref() else {
            let service = self.clone();
            let message = "提交 rustup 同步任务失败：任务队列未启用";
            tokio::spawn(async move {
                if let Err(error) = service.fail_task(task_id, message, &run_token).await {
                    tracing::warn!(task_id, %error, "写入 rustup 同步任务失败终态失败");
                }
            });
            return;
        };
        let submitted = queue.submit(
            JobTask::new(task_id, JobType::RustupSync).with_payload(Some(run_token.clone())),
        );
        if let Err(error) = submitted {
            tracing::error!(task_id, %error, "rustup 同步任务投递失败");
            let service = self.clone();
            tokio::spawn(async move {
                if let Err(error) = service
                    .fail_task(task_id, "提交 rustup 同步任务失败，请重试", &run_token)
                    .await
                {
                    tracing::warn!(task_id, %error, "写入 rustup 同步任务失败终态失败");
                }
            });
        }
    }

    /// 派发当前任务已排队（QUEUED）的文件，受进程级并发信号量约束。
    ///
    /// 只有拿到并发许可的文件才会被领取并启动下载；不再预先为全部文件创建
    /// 等待同一信号的 FIFO 任务，避免运行中手动重试的失败文件排到整个队列末尾。
    pub(super) async fn dispatch_queued_files(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        if run_token.is_empty() {
            return Ok(());
        }
        let Some(task) = self.load_task(task_id).await? else {
            return Ok(());
        };
        if !is_current_run(&task, run_token) {
            return Ok(());
        }
        if task.pause_requested || task.stop_requested {
            self.mark_pending_files_paused(task_id, Some(run_token))
                .await?;
            return Ok(());
        }
        if is_terminal_status(task.status) {
            return Ok(());
        }
        let limit = self
            .config
            .rustup_download
            .effective_max_concurrent_downloads()
            .max(1);
        let semaphore = self.download_limiter.semaphore(limit);
        let available = semaphore.available_permits();
        if available == 0 {
            // 其他任务占满进程级并发时等待许可释放后再派发，避免固定间隔轮询。
            self.schedule_dispatch_when_permit(task_id, run_token, semaphore);
            return Ok(());
        }
        // 多取一些候选：并发派发时某些行可能已被其他调用领取，避免本轮空闲许可被浪费。
        let candidate_limit = u64::try_from(available.saturating_mul(2).max(1)).unwrap_or(u64::MAX);
        let files = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_QUEUED))
            .order_by_desc(rustup_sync_task_file::Column::UpdatedAt)
            .order_by_asc(rustup_sync_task_file::Column::Id)
            .limit(candidate_limit)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for file in files {
            let Ok(permit) = semaphore.clone().try_acquire_owned() else {
                break;
            };
            match self.try_claim_queued_file(file.id, run_token).await {
                Ok(true) => {
                    self.spawn_claimed_file_task(task_id, file.id, run_token.to_owned(), permit);
                }
                Ok(false) => drop(permit),
                Err(error) => {
                    drop(permit);
                    tracing::warn!(
                        task_id,
                        file_task_id = file.id,
                        error = %error,
                        "领取 rustup 队列文件失败，延迟后重试派发"
                    );
                    self.schedule_dispatch_later(task_id, run_token, Duration::from_secs(2));
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn schedule_dispatch_when_permit(
        &self,
        task_id: i64,
        run_token: &str,
        semaphore: std::sync::Arc<tokio::sync::Semaphore>,
    ) {
        let service = self.clone();
        let run_token = run_token.to_owned();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    let Ok(permit) = semaphore.acquire_owned().await else {
                        return;
                    };
                    drop(permit);
                    if let Err(error) = service.dispatch_queued_files(task_id, &run_token).await {
                        tracing::warn!(
                            task_id,
                            error = %error,
                            "等待并发名额后派发 rustup 队列文件失败，稍后重试"
                        );
                        service.schedule_dispatch_later(
                            task_id,
                            &run_token,
                            Duration::from_millis(500),
                        );
                    }
                });
            }
            Err(_) => {
                self.schedule_dispatch_later(task_id, &run_token, Duration::from_millis(500));
            }
        }
    }

    pub(super) fn schedule_dispatch_later(&self, task_id: i64, run_token: &str, delay: Duration) {
        self.schedule_dispatch_later_attempt(task_id, run_token, delay, 1);
    }

    fn schedule_dispatch_later_attempt(
        &self,
        task_id: i64,
        run_token: &str,
        delay: Duration,
        attempt: u32,
    ) {
        let service = self.clone();
        let run_token = run_token.to_owned();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    tokio::time::sleep(delay).await;
                    if let Err(error) = service.dispatch_queued_files(task_id, &run_token).await {
                        if attempt >= DELAYED_RETRY_MAX_ATTEMPTS {
                            tracing::error!(
                                task_id,
                                attempt,
                                error = %error,
                                "延迟派发 rustup 队列文件多次失败，放弃本次重试"
                            );
                            return;
                        }
                        tracing::warn!(
                            task_id,
                            attempt,
                            error = %error,
                            "延迟派发 rustup 队列文件失败，稍后重试"
                        );
                        let next_delay = next_delayed_retry_delay(delay);
                        service.schedule_dispatch_later_attempt(
                            task_id,
                            &run_token,
                            next_delay,
                            attempt + 1,
                        );
                    }
                });
            }
            Err(_) => {
                tracing::warn!(task_id, "缺少 tokio 运行时，无法延迟派发 rustup 队列文件");
            }
        }
    }

    fn spawn_claimed_file_task(
        &self,
        task_id: i64,
        file_task_id: i64,
        run_token: String,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    service
                        .run_claimed_file_task(task_id, file_task_id, run_token, permit)
                        .await;
                });
            }
            Err(_) => {
                tracing::warn!(
                    file_task_id,
                    "缺少 tokio 运行时，rustup 已领取文件下载未启动"
                );
            }
        }
    }

    /// 数据库错误时延迟把已领取的 RUNNING 文件退回 QUEUED 并重新派发。
    fn requeue_claimed_file_later(&self, task_id: i64, file_task_id: i64, run_token: String) {
        self.requeue_claimed_file_later_attempt(
            task_id,
            file_task_id,
            run_token,
            Duration::from_secs(2),
            1,
        );
    }

    fn requeue_claimed_file_later_attempt(
        &self,
        task_id: i64,
        file_task_id: i64,
        run_token: String,
        delay: Duration,
        attempt: u32,
    ) {
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    tokio::time::sleep(delay).await;
                    let result = rustup_sync_task_file::Entity::update_many()
                        .col_expr(
                            rustup_sync_task_file::Column::Status,
                            Expr::value(FILE_STATUS_QUEUED),
                        )
                        .col_expr(
                            rustup_sync_task_file::Column::UpdatedAt,
                            Expr::value(cratestack_common::time::now().fixed_offset()),
                        )
                        .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
                        .filter(rustup_sync_task_file::Column::RunToken.eq(run_token.as_str()))
                        .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
                        .exec(&service.db)
                        .await;
                    match result {
                        Ok(_) => {
                            if let Err(error) =
                                service.dispatch_queued_files(task_id, &run_token).await
                            {
                                tracing::warn!(
                                    task_id,
                                    error = %error,
                                    "重新派发 rustup 队列文件失败，稍后重试"
                                );
                                service.schedule_dispatch_later(
                                    task_id,
                                    &run_token,
                                    Duration::from_secs(2),
                                );
                            }
                        }
                        Err(error) => {
                            if attempt >= DELAYED_RETRY_MAX_ATTEMPTS {
                                tracing::error!(
                                    file_task_id,
                                    task_id,
                                    attempt,
                                    error = %error,
                                    "退回 rustup RUNNING 文件多次失败，放弃本次重试"
                                );
                                return;
                            }
                            tracing::warn!(
                                file_task_id,
                                task_id,
                                attempt,
                                error = %error,
                                "退回 rustup RUNNING 文件失败，稍后重试"
                            );
                            let next_delay = next_delayed_retry_delay(delay);
                            service.requeue_claimed_file_later_attempt(
                                task_id,
                                file_task_id,
                                run_token,
                                next_delay,
                                attempt + 1,
                            );
                        }
                    }
                });
            }
            Err(_) => {
                tracing::warn!(
                    file_task_id,
                    "缺少 tokio 运行时，无法退回 rustup RUNNING 文件"
                );
            }
        }
    }

    fn pause_running_file_later(&self, file_task_id: i64, run_token: String, delay: Duration) {
        self.pause_running_file_later_attempt(file_task_id, run_token, delay, 1);
    }

    fn pause_running_file_later_attempt(
        &self,
        file_task_id: i64,
        run_token: String,
        delay: Duration,
        attempt: u32,
    ) {
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    tokio::time::sleep(delay).await;
                    if let Err(error) = service.pause_running_file(file_task_id, &run_token).await {
                        if attempt >= DELAYED_RETRY_MAX_ATTEMPTS {
                            tracing::error!(
                                file_task_id,
                                attempt,
                                error = %error,
                                "暂停 rustup 运行中文件多次失败，放弃本次重试"
                            );
                            return;
                        }
                        tracing::warn!(
                            file_task_id,
                            attempt,
                            error = %error,
                            "暂停 rustup 运行中文件失败，稍后重试"
                        );
                        let next_delay = next_delayed_retry_delay(delay);
                        service.pause_running_file_later_attempt(
                            file_task_id,
                            run_token,
                            next_delay,
                            attempt + 1,
                        );
                    }
                });
            }
            Err(_) => {
                tracing::warn!(
                    file_task_id,
                    "缺少 tokio 运行时，无法暂停 rustup 运行中文件"
                );
            }
        }
    }

    /// 失败状态写库持续失败时做有界退避重试，耗尽后保留 RUNNING 交给周期回收。
    fn fail_file_later(
        &self,
        file_task_id: i64,
        proxy_repository_id: Option<i64>,
        message: String,
        run_token: String,
        delay: Duration,
        attempt: u32,
    ) {
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    tokio::time::sleep(delay).await;
                    if let Err(error) = service
                        .fail_file(file_task_id, proxy_repository_id, &message, &run_token)
                        .await
                    {
                        if attempt >= DELAYED_RETRY_MAX_ATTEMPTS {
                            tracing::error!(
                                file_task_id,
                                attempt,
                                error = %error,
                                "写入 rustup 文件失败状态多次失败，保留 RUNNING 等待回收"
                            );
                            return;
                        }
                        tracing::warn!(
                            file_task_id,
                            attempt,
                            error = %error,
                            "写入 rustup 文件失败状态失败，稍后重试"
                        );
                        let next_delay = next_delayed_retry_delay(delay);
                        service.fail_file_later(
                            file_task_id,
                            proxy_repository_id,
                            message,
                            run_token,
                            next_delay,
                            attempt + 1,
                        );
                    }
                });
            }
            Err(_) => {
                tracing::warn!(
                    file_task_id,
                    "缺少 tokio 运行时，无法重试写入 rustup 文件失败状态"
                );
            }
        }
    }

    /// 执行一个已经领取为 RUNNING 并持有并发许可的文件下载。
    pub(super) async fn run_claimed_file_task(
        &self,
        task_id: i64,
        file_task_id: i64,
        run_token: String,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        self.execute_claimed_file(task_id, file_task_id, &run_token)
            .await;
        drop(permit);
        if let Err(error) = self.dispatch_queued_files(task_id, &run_token).await {
            tracing::warn!(
                task_id,
                error = %error,
                "下载完成后派发 rustup 队列文件失败，稍后重试"
            );
            self.schedule_dispatch_later(task_id, &run_token, Duration::from_secs(2));
        }
    }

    async fn execute_claimed_file(&self, task_id: i64, file_task_id: i64, run_token: &str) {
        let file = match self.load_file_task(file_task_id).await {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    file_task_id,
                    error = %error,
                    "读取已领取的 rustup 文件任务失败，延迟后重新排队"
                );
                self.requeue_claimed_file_later(task_id, file_task_id, run_token.to_owned());
                return;
            }
        };
        if file.status != FILE_STATUS_RUNNING || !is_current_file_run(&file, run_token) {
            return;
        }
        let task = match self.load_task(task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => {
                if let Err(error) = rustup_sync_task_file::Entity::delete_many()
                    .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
                    .exec(&self.db)
                    .await
                {
                    tracing::warn!(file_task_id, error = %error, "清理孤立 rustup 文件任务失败");
                }
                return;
            }
            Err(error) => {
                tracing::warn!(
                    file_task_id,
                    task_id,
                    error = %error,
                    "读取 rustup 同步任务失败，延迟后重新排队文件任务"
                );
                self.requeue_claimed_file_later(task_id, file_task_id, run_token.to_owned());
                return;
            }
        };
        if !is_current_run(&task, run_token) {
            return;
        }
        if is_terminal_status(task.status) || task.pause_requested || task.stop_requested {
            if let Err(error) = self.pause_running_file(file_task_id, run_token).await {
                tracing::warn!(
                    file_task_id,
                    error = %error,
                    "暂停已结束或已请求暂停任务的 rustup 文件失败，延迟重试"
                );
                self.pause_running_file_later(
                    file_task_id,
                    run_token.to_owned(),
                    Duration::from_secs(2),
                );
            }
            // 取消/暂停后由计数刷新推进任务终态，必须登记脏标记。
            self.dirty.mark(task_id);
            return;
        }
        let outcome = self.execute_file_download(&file, &task, run_token).await;
        if let Err(error) = outcome {
            // 任务已被终止、暂停或换了一轮 run_token 时，进行中的下载失败
            // （典型是进度上报发现任务已非运行态返回 40901）只是取消信号，
            // 应把文件退回暂停态，不能把文件记成失败覆盖真实原因。
            let current_task = self.load_task(task_id).await.ok().flatten();
            let cancelled = match current_task.as_ref() {
                Some(current) => {
                    !is_current_run(current, run_token)
                        || is_terminal_status(current.status)
                        || current.pause_requested
                        || current.stop_requested
                }
                None => true,
            };
            if cancelled {
                if let Err(pause_error) = self.pause_running_file(file_task_id, run_token).await {
                    tracing::warn!(
                        file_task_id,
                        task_id,
                        error = %pause_error,
                        "任务已终止或暂停，退回 rustup 运行中文件失败，稍后重试"
                    );
                    self.pause_running_file_later(
                        file_task_id,
                        run_token.to_owned(),
                        Duration::from_secs(2),
                    );
                }
                self.dirty.mark(task_id);
                return;
            }
            let message = describe_error(&error);
            // 保留最后一次实际尝试的代理；fail_file 传 None 会把它清空，
            // 导致失败文件在界面上看不出最后命中的是哪个上游。
            let last_proxy = match self.load_file_task(file_task_id).await {
                Ok(Some(file)) => file.last_proxy_repository_id,
                Ok(None) => None,
                Err(load_error) => {
                    tracing::warn!(
                        file_task_id,
                        error = %load_error,
                        "读取失败文件最后代理时数据库错误"
                    );
                    None
                }
            };
            if let Err(fail_error) = self
                .fail_file(file_task_id, last_proxy, &message, run_token)
                .await
            {
                tracing::warn!(
                    file_task_id,
                    task_id,
                    error = %fail_error,
                    "写入 rustup 文件失败状态失败，稍后延迟重试"
                );
                self.fail_file_later(
                    file_task_id,
                    last_proxy,
                    message,
                    run_token.to_owned(),
                    Duration::from_secs(2),
                    1,
                );
            }
        }
        // `finally { markTaskCountersDirty(taskId); }`：只登记脏标记，
        // 统计刷新交给 `spawn_rustup_sync_counter_refresh` 周期批处理。
        self.dirty.mark(task_id);
    }

    /// 供周期任务调用的统计刷新入口。
    pub async fn flush_task_counters(&self, task_id: i64) -> Result<(), AppError> {
        self.refresh_task_counters(task_id).await
    }
}
