//! query 子模块。

use rsp_platform::proxy::{ProxyProtocolSet, ProxyProtocolType};

use super::*;

/// 创建同步或补拉任务时已解析并规范化后的参数。
struct PreparedSyncTask {
    title: String,
    request_json: String,
    requested_version: String,
    sync_mode: i32,
    include_rustup: bool,
    proxy_mode: i32,
    host_triples: Vec<String>,
    target_triples: Vec<String>,
    components: Vec<String>,
    proxies: Vec<ProxySnapshot>,
}

fn merge_lists(base: &[String], extra: &[String]) -> Vec<String> {
    normalize_list(base.iter().chain(extra.iter()).map(String::as_str))
}

fn to_json_list(values: &[String]) -> Result<String, AppError> {
    serde_json::to_string(values)
        .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))
}

impl RustupSyncTaskService {
    /// 创建同步任务。
    pub async fn create_task(
        &self,
        request: Option<CreateRustupSyncTaskRequest>,
    ) -> Result<RustupSyncTaskView, AppError> {
        let request = request.unwrap_or_default();
        let sync_mode = resolve_mode(request.mode)?;
        let proxy_mode = resolve_proxy_selection_mode(request.proxy_selection_mode)?;
        let raw_version = first_present(request.version.as_deref(), request.channel.as_deref());
        let requested_version = normalize_version(raw_version.unwrap_or_default())?;
        let host_triples = normalize_list(request.host_triples.iter().map(String::as_str));
        let mut target_triples = normalize_list(request.target_triples.iter().map(String::as_str));
        if target_triples.is_empty()
            && let Some(target) = request.target.as_deref()
        {
            target_triples = normalize_list(std::iter::once(target));
        }
        let components = normalize_list(request.components.iter().map(String::as_str));
        let proxies = self
            .resolve_proxy_snapshots(proxy_mode, &request.proxy_repository_ids)
            .await?;
        let request_json = serde_json::to_string(&request)
            .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))?;
        self.insert_and_spawn_task(PreparedSyncTask {
            title: format!("rustup 同步 {requested_version}"),
            request_json,
            requested_version,
            sync_mode,
            include_rustup: request.include_rustup.unwrap_or(false),
            proxy_mode,
            host_triples,
            target_triples,
            components,
            proxies,
        })
        .await
    }

    /// 为已结束的同步任务创建补拉任务：沿用源任务解析版本并追加平台/组件范围。
    pub async fn supplement_task(
        &self,
        source_task_id: i64,
        request: Option<CreateRustupSyncTaskRequest>,
    ) -> Result<RustupSyncTaskView, AppError> {
        let source = self.require_task(source_task_id).await?;
        if !matches!(
            source.status,
            TASK_STATUS_STOPPED
                | TASK_STATUS_SUCCESS
                | TASK_STATUS_PARTIAL_FAILED
                | TASK_STATUS_FAILED
                | TASK_STATUS_CANCELED
        ) {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "只有已结束的同步任务可以补拉",
            ));
        }
        let resolved_version = source
            .resolved_version
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "源任务尚未解析出版本，无法补拉",
                )
            })?;
        let request = request.unwrap_or_default();
        if let Some(raw_version) =
            first_present(request.version.as_deref(), request.channel.as_deref())
        {
            let requested_version = normalize_version(raw_version)?;
            if requested_version != resolved_version {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "补拉必须沿用源任务解析版本",
                ));
            }
        }
        let sync_mode = if source.sync_mode == SNAPSHOT_MODE_FULL {
            SNAPSHOT_MODE_FULL
        } else {
            match request.mode {
                None | Some(SNAPSHOT_MODE_SELECTED) => SNAPSHOT_MODE_SELECTED,
                Some(SNAPSHOT_MODE_FULL) => SNAPSHOT_MODE_FULL,
                Some(SNAPSHOT_MODE_METADATA) => {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "补拉不能只同步元数据",
                    ));
                }
                Some(_) => return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
            }
        };
        let source_hosts = read_string_list(source.host_triples_json.as_deref())?;
        let source_targets = read_string_list(source.target_triples_json.as_deref())?;
        let source_components = read_string_list(source.components_json.as_deref())?;
        let host_triples = merge_lists(&source_hosts, &request.host_triples);
        let mut target_triples = merge_lists(&source_targets, &request.target_triples);
        if target_triples.is_empty()
            && let Some(target) = request.target.as_deref()
        {
            target_triples = normalize_list(std::iter::once(target));
        }
        let components = merge_lists(&source_components, &request.components);
        let include_rustup = source.include_rustup || request.include_rustup.unwrap_or(false);
        let custom_proxy =
            request.proxy_selection_mode.is_some() || !request.proxy_repository_ids.is_empty();
        let proxy_mode = if custom_proxy {
            let mode = match request.proxy_selection_mode {
                Some(mode) => mode,
                None if !request.proxy_repository_ids.is_empty() => PROXY_SELECTION_INCLUDE,
                None => source.proxy_selection_mode,
            };
            resolve_proxy_selection_mode(Some(mode))?
        } else {
            resolve_proxy_selection_mode(Some(source.proxy_selection_mode))?
        };
        let proxies = if custom_proxy {
            let ids = if request.proxy_repository_ids.is_empty() {
                self.task_proxy_ids(source_task_id).await?
            } else {
                request.proxy_repository_ids.clone()
            };
            self.resolve_proxy_snapshots(proxy_mode, &ids).await?
        } else {
            self.task_proxies(source_task_id)
                .await?
                .iter()
                .map(ProxySnapshot::from_model)
                .collect()
        };
        let mut proxy_repository_ids: Vec<i64> = Vec::new();
        for proxy in &proxies {
            if let Some(id) = proxy.proxy_repository_id
                && !proxy_repository_ids.contains(&id)
            {
                proxy_repository_ids.push(id);
            }
        }
        let normalized_request = CreateRustupSyncTaskRequest {
            channel: None,
            target: None,
            version: Some(resolved_version.clone()),
            mode: Some(sync_mode),
            include_rustup: Some(include_rustup),
            host_triples: host_triples.clone(),
            target_triples: target_triples.clone(),
            components: components.clone(),
            proxy_selection_mode: Some(proxy_mode),
            proxy_repository_ids,
        };
        let request_json = serde_json::to_string(&normalized_request)
            .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))?;
        self.insert_and_spawn_task(PreparedSyncTask {
            title: format!("rustup 补拉 {resolved_version}"),
            request_json,
            requested_version: resolved_version,
            sync_mode,
            include_rustup,
            proxy_mode,
            host_triples,
            target_triples,
            components,
            proxies,
        })
        .await
    }

    async fn insert_and_spawn_task(
        &self,
        prepared: PreparedSyncTask,
    ) -> Result<RustupSyncTaskView, AppError> {
        let job = self
            .lifecycle()
            .create(
                JobType::RustupSync,
                &prepared.title,
                Some(&prepared.request_json),
            )
            .await?;
        let run_token = Uuid::new_v4().to_string();
        let now = rsp_common::time::now().fixed_offset();
        let model = rustup_sync_task::ActiveModel {
            job_id: Set(Some(job.id)),
            jobrunr_job_id: Set(Some(run_token.clone())),
            requested_version: Set(prepared.requested_version),
            sync_mode: Set(prepared.sync_mode),
            include_rustup: Set(prepared.include_rustup),
            status: Set(TASK_STATUS_PENDING),
            phase: Set(TASK_PHASE_METADATA),
            proxy_selection_mode: Set(prepared.proxy_mode),
            host_triples_json: Set(Some(to_json_list(&prepared.host_triples)?)),
            target_triples_json: Set(Some(to_json_list(&prepared.target_triples)?)),
            components_json: Set(Some(to_json_list(&prepared.components)?)),
            total_files: Set(0),
            finished_files: Set(0),
            failed_files: Set(0),
            skipped_files: Set(0),
            total_bytes: Set(0),
            downloaded_bytes: Set(0),
            pause_requested: Set(false),
            stop_requested: Set(false),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let task_id = match self.insert_task(model, prepared.proxies).await {
            Ok(task_id) => task_id,
            Err(error) => {
                let message = describe_error(&error);
                if let Err(mark_error) =
                    self.lifecycle().mark_pending_failed(job.id, &message).await
                {
                    tracing::warn!(job_id = job.id, error = %mark_error, "写入 rustup 同步任务失败终态失败");
                }
                return Err(error);
            }
        };
        self.spawn_run_task(task_id, run_token);
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskView::from_model(&task))
    }

    /// 分页查询任务。
    pub async fn list(
        &self,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskView>, AppError> {
        let page = normalize_page(page.unwrap_or(1));
        let size = normalize_size(size.unwrap_or(TASK_DEFAULT_PAGE_SIZE));
        let mut query = rustup_sync_task::Entity::find();
        if let Some(status) = status {
            query = query.filter(rustup_sync_task::Column::Status.eq(status));
        }
        let paginator = query
            .order_by_desc(rustup_sync_task::Column::CreatedAt)
            .order_by_desc(rustup_sync_task::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items = rows.iter().map(RustupSyncTaskView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询单个任务。
    pub async fn get(&self, task_id: i64) -> Result<RustupSyncTaskView, AppError> {
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskView::from_model(&task))
    }

    /// 分页查询任务文件。
    pub async fn list_files(
        &self,
        task_id: i64,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskFileView>, AppError> {
        self.require_task(task_id).await?;
        self.file_page(task_id, page, size, status).await
    }

    /// 实时视图。
    pub async fn live(
        &self,
        task_id: i64,
        file_page: Option<u64>,
        file_size: Option<u64>,
        file_status: Option<i32>,
    ) -> Result<RustupSyncTaskLiveView, AppError> {
        let task = self.require_task(task_id).await?;
        if let Some(status) = file_status {
            validate_file_status(status)?;
        }
        let counters = self.task_file_counters(task_id).await?;
        let proxy_repository_ids = self.task_proxy_ids(task_id).await?;
        let files = self
            .file_page(task_id, file_page, file_size, file_status)
            .await?;
        let host_triples = read_string_list(task.host_triples_json.as_deref())?;
        let target_triples = read_string_list(task.target_triples_json.as_deref())?;
        let components = read_string_list(task.components_json.as_deref())?;
        Ok(RustupSyncTaskLiveView {
            available_actions: available_actions(task.status, counters.failed),
            file_counts: counters.to_view(),
            progress_percent: progress_percent(&task, &counters),
            task: RustupSyncTaskView::from_model(&task),
            host_triples,
            target_triples,
            components,
            proxy_repository_ids,
            files,
            server_time: rsp_common::time::now().fixed_offset(),
        })
    }

    /// 暂停任务。
    pub async fn pause(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = rsp_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PAUSED),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "已结束任务不能暂停",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.sync_job(task_id, Some("任务已暂停")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "任务已暂停".to_owned(),
        })
    }

    /// 继续任务。
    pub async fn resume(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        if task.status == TASK_STATUS_SUCCESS {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        if !matches!(task.status, TASK_STATUS_PAUSED | TASK_STATUS_STOPPED) {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "只有暂停或停止的任务可以继续",
            ));
        }
        let run_token = Uuid::new_v4().to_string();
        let now = rsp_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PENDING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(false))
            .col_expr(
                rustup_sync_task::Column::JobrunrJobId,
                Expr::value(Some(run_token.clone())),
            )
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(
                rustup_sync_task::Column::Status.is_in([TASK_STATUS_PAUSED, TASK_STATUS_STOPPED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "任务状态已变化，请刷新后重试",
            ));
        }
        self.reset_active_files(task_id, &run_token).await?;
        self.spawn_run_task(task_id, run_token);
        self.sync_job(task_id, Some("任务已继续")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "任务已继续".to_owned(),
        })
    }

    /// 停止任务。
    pub async fn stop(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = rsp_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_STOPPING),
            )
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "已结束任务不能停止",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.refresh_task_counters(task_id).await?;
        let task = self.require_task(task_id).await?;
        let message = if task.status == TASK_STATUS_STOPPED {
            "任务已停止"
        } else {
            "任务正在停止"
        };
        self.sync_job(task_id, Some(message)).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: message.to_owned(),
        })
    }

    /// 取消任务。
    pub async fn cancel(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        let now = rsp_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_CANCELING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(true))
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(rustup_sync_task::Column::Status.is_in([
                TASK_STATUS_PENDING,
                TASK_STATUS_RUNNING,
                TASK_STATUS_PAUSED,
                TASK_STATUS_STOPPING,
            ]))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "已结束任务不能取消",
            ));
        }
        let run_token = task.jobrunr_job_id.clone();
        self.mark_pending_files_paused(task_id, run_token.as_deref())
            .await?;
        self.refresh_task_counters(task_id).await?;
        let task = self.require_task(task_id).await?;
        let message = if task.status == TASK_STATUS_CANCELED {
            "任务已取消"
        } else {
            "任务正在取消"
        };
        self.sync_job(task_id, Some(message)).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: message.to_owned(),
        })
    }

    /// 手动重试失败文件前，清除这些文件路径在所有代理端点上的 404 负缓存。
    ///
    /// 失败文件可能因为上游短暂 404 被缓存，手动重试属于显式操作，应重新试探各端点。
    async fn clear_not_found_for_failed_files(&self, task_id: i64) -> Result<(), AppError> {
        let files = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_FAILED))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut paths = Vec::new();
        for file in files {
            let request_path = crate::path::dist_request_path(&file.upstream_url);
            let stripped = crate::path::strip_dist_prefix(&request_path);
            paths.push(request_path);
            paths.push(stripped);
        }
        paths.sort();
        paths.dedup();
        self.health.clear_not_found_for_paths(&paths);
        Ok(())
    }

    /// 重跑失败文件。
    ///
    /// 运行中任务有失败文件时立即重新排队，不必等待其余文件全部结束；
    /// 失败终态任务仍沿用换发 runToken、重新进入队列的完整重跑流程。
    pub async fn retry_failed(&self, task_id: i64) -> Result<RustupSyncTaskControlView, AppError> {
        let task = self.require_task(task_id).await?;
        if matches!(task.status, TASK_STATUS_PENDING | TASK_STATUS_RUNNING) {
            let Some(run_token) = task
                .jobrunr_job_id
                .clone()
                .filter(|token| !token.is_empty())
            else {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactDuplicate,
                    "任务缺少运行标识，请刷新后重试",
                ));
            };
            self.clear_not_found_for_failed_files(task_id).await?;
            let requeued = self
                .requeue_active_failed_files(task_id, &run_token)
                .await?;
            if requeued == 0 {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactDuplicate,
                    "当前任务没有可重试的失败文件",
                ));
            }
            self.refresh_task_counters(task_id).await?;
            self.enqueue_pending_files(task_id, &run_token).await?;
            self.sync_job(task_id, Some("失败文件已重新提交")).await?;
            let task = self.require_task(task_id).await?;
            return Ok(RustupSyncTaskControlView {
                task: RustupSyncTaskView::from_model(&task),
                message: "失败文件已重新排队".to_owned(),
            });
        }
        if !matches!(task.status, TASK_STATUS_PARTIAL_FAILED | TASK_STATUS_FAILED) {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "只有运行中存在失败文件，或失败终态任务可以重跑失败文件",
            ));
        }
        let run_token = Uuid::new_v4().to_string();
        let now = rsp_common::time::now().fixed_offset();
        let result = rustup_sync_task::Entity::update_many()
            .col_expr(
                rustup_sync_task::Column::Status,
                Expr::value(TASK_STATUS_PENDING),
            )
            .col_expr(rustup_sync_task::Column::PauseRequested, Expr::value(false))
            .col_expr(rustup_sync_task::Column::StopRequested, Expr::value(false))
            .col_expr(
                rustup_sync_task::Column::JobrunrJobId,
                Expr::value(Some(run_token.clone())),
            )
            .col_expr(
                rustup_sync_task::Column::ErrorMessage,
                Expr::value(None::<String>),
            )
            .col_expr(rustup_sync_task::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_sync_task::Column::Id.eq(task_id))
            .filter(
                rustup_sync_task::Column::Status
                    .is_in([TASK_STATUS_PARTIAL_FAILED, TASK_STATUS_FAILED]),
            )
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "任务状态已变化，请刷新后重试",
            ));
        }
        self.clear_not_found_for_failed_files(task_id).await?;
        self.reset_failed_files(task_id, &run_token).await?;
        self.spawn_run_task(task_id, run_token);
        self.sync_job(task_id, Some("失败文件已重新提交")).await?;
        let task = self.require_task(task_id).await?;
        Ok(RustupSyncTaskControlView {
            task: RustupSyncTaskView::from_model(&task),
            message: "失败文件已重新提交".to_owned(),
        })
    }

    /// 删除任务。
    pub async fn delete(&self, task_id: i64, force: bool) -> Result<(), AppError> {
        let task = self.require_task(task_id).await?;
        if !force
            && !matches!(
                task.status,
                TASK_STATUS_STOPPED
                    | TASK_STATUS_SUCCESS
                    | TASK_STATUS_PARTIAL_FAILED
                    | TASK_STATUS_FAILED
                    | TASK_STATUS_CANCELED
            )
        {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        let job_id = task.job_id;
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                rustup_sync_task_file::Entity::delete_many()
                    .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                rustup_sync_task_proxy::Entity::delete_many()
                    .filter(rustup_sync_task_proxy::Column::TaskId.eq(task_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                rustup_sync_task::Entity::delete_many()
                    .filter(rustup_sync_task::Column::Id.eq(task_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                if let Some(job_id) = job_id {
                    rsp_infra::entity::job::Entity::delete_many()
                        .filter(rsp_infra::entity::job::Column::Id.eq(job_id))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                }
                Ok(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    pub(super) async fn require_task(
        &self,
        task_id: i64,
    ) -> Result<rustup_sync_task::Model, AppError> {
        rustup_sync_task::Entity::find_by_id(task_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))
    }

    pub(super) async fn insert_task(
        &self,
        model: rustup_sync_task::ActiveModel,
        proxies: Vec<ProxySnapshot>,
    ) -> Result<i64, AppError> {
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let task = model.insert(txn).await.map_err(map_db_error)?;
                let created_at = rsp_common::time::now().fixed_offset();
                for proxy in proxies {
                    let row = rustup_sync_task_proxy::ActiveModel {
                        task_id: Set(task.id),
                        proxy_repository_id: Set(proxy.proxy_repository_id),
                        proxy_code: Set(proxy.proxy_code),
                        priority: Set(proxy.priority),
                        rustup_dist_url: Set(proxy.rustup_dist_url),
                        connect_timeout_ms: Set(proxy.connect_timeout_ms),
                        read_timeout_ms: Set(proxy.read_timeout_ms),
                        response_timeout_ms: Set(proxy.response_timeout_ms),
                        download_idle_timeout_ms: Set(proxy.download_idle_timeout_ms),
                        download_total_timeout_ms: Set(proxy.download_total_timeout_ms),
                        retry_count: Set(proxy.retry_count),
                        retry_backoff_ms: Set(proxy.retry_backoff_ms),
                        max_redirects: Set(proxy.max_redirects),
                        max_concurrent_downloads: Set(proxy.max_concurrent_downloads),
                        http_proxy_url: Set(proxy.http_proxy_url),
                        tls_verify: Set(proxy.tls_verify),
                        user_agent: Set(proxy.user_agent),
                        created_at: Set(created_at),
                        ..Default::default()
                    };
                    row.insert(txn).await.map_err(map_db_error)?;
                }
                Ok(task.id)
            })
        })
        .await
        .map_err(map_txn_error)
    }

    pub(super) async fn resolve_proxy_snapshots(
        &self,
        mode: i32,
        proxy_repository_ids: &[i64],
    ) -> Result<Vec<ProxySnapshot>, AppError> {
        if mode == PROXY_SELECTION_INCLUDE {
            let mut ids: Vec<i64> = Vec::new();
            for id in proxy_repository_ids {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            if ids.is_empty() {
                return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
            }
            // 一次取回全部被选中的代理，避免按 ID 逐个查询（N+1）。
            let repositories: HashMap<i64, rsp_infra::entity::proxy_repository::Model> =
                rsp_infra::entity::proxy_repository::Entity::find()
                    .filter(rsp_infra::entity::proxy_repository::Column::Id.is_in(ids.clone()))
                    .all(&self.db)
                    .await
                    .map_err(map_db_error)?
                    .into_iter()
                    .map(|model| (model.id, model))
                    .collect();
            let mut snapshots = Vec::new();
            let mut priority = INCLUDE_PRIORITY_START;
            for id in ids {
                let Some(repository) = repositories.get(&id) else {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "选择的 rustup 代理不存在或未启用",
                    ));
                };
                if !repository.enabled {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "选择的 rustup 代理不存在或未启用",
                    ));
                }
                if !ProxyProtocolSet::parse(&repository.protocol_types)
                    .contains(ProxyProtocolType::Rustup)
                {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "选择的代理不是可用 rustup dist 代理",
                    ));
                }
                let Some(root) = repository
                    .rustup_dist_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        "选择的代理不是可用 rustup dist 代理",
                    ));
                };
                snapshots.push(ProxySnapshot {
                    proxy_repository_id: Some(repository.id),
                    proxy_code: Some(repository.code.clone()),
                    priority,
                    rustup_dist_url: root.to_owned(),
                    connect_timeout_ms: repository.connect_timeout_ms,
                    read_timeout_ms: repository.read_timeout_ms,
                    response_timeout_ms: repository.response_timeout_ms,
                    download_idle_timeout_ms: repository.download_idle_timeout_ms,
                    download_total_timeout_ms: repository.download_total_timeout_ms,
                    retry_count: repository.retry_count,
                    retry_backoff_ms: repository.retry_backoff_ms,
                    max_redirects: repository.max_redirects,
                    max_concurrent_downloads: repository.max_concurrent_downloads,
                    http_proxy_url: repository.http_proxy_url.clone(),
                    tls_verify: repository.tls_verify,
                    user_agent: repository.user_agent.clone(),
                });
                priority += INCLUDE_PRIORITY_STEP;
            }
            return Ok(snapshots);
        }
        let service = ProxyService::new(self.db.clone(), self.config.clone())?
            .with_health(Arc::clone(&self.health));
        let endpoints = service
            .effective_endpoints(
                DEFAULT_RUSTUP_REPOSITORY_CODE,
                ProxyEndpointKind::RustupDist,
            )
            .await?;
        let snapshots: Vec<ProxySnapshot> = endpoints
            .iter()
            .filter_map(ProxySnapshot::from_endpoint)
            .collect();
        if snapshots.is_empty() {
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        Ok(snapshots)
    }

    pub(super) async fn task_proxies(
        &self,
        task_id: i64,
    ) -> Result<Vec<rustup_sync_task_proxy::Model>, AppError> {
        rustup_sync_task_proxy::Entity::find()
            .filter(rustup_sync_task_proxy::Column::TaskId.eq(task_id))
            .order_by_asc(rustup_sync_task_proxy::Column::Priority)
            .order_by_asc(rustup_sync_task_proxy::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)
    }

    pub(super) async fn task_proxy_ids(&self, task_id: i64) -> Result<Vec<i64>, AppError> {
        let rows = self.task_proxies(task_id).await?;
        let mut ids = Vec::new();
        for row in rows {
            if let Some(id) = row.proxy_repository_id
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub(super) async fn file_page(
        &self,
        task_id: i64,
        page: Option<u64>,
        size: Option<u64>,
        status: Option<i32>,
    ) -> Result<PageResult<RustupSyncTaskFileView>, AppError> {
        let page = normalize_page(page.unwrap_or(1));
        let size = normalize_size(size.unwrap_or(TASK_DEFAULT_PAGE_SIZE));
        let mut query = rustup_sync_task_file::Entity::find()
            .filter(rustup_sync_task_file::Column::TaskId.eq(task_id));
        if let Some(status) = status {
            query = query.filter(rustup_sync_task_file::Column::Status.eq(status));
        }
        let paginator = query
            .order_by_asc(rustup_sync_task_file::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items = rows
            .iter()
            .map(RustupSyncTaskFileView::from_model)
            .collect();
        Ok(PageResult::new(items, page, size, total))
    }
}
