//! download 子模块。

use super::*;

use cratestack_platform::proxy::health_key;

/// 下载暂存文件：`absolute` 用于文件 IO，`relative` 用于落库。
///
/// 两者必须指向同一文件，分开携带是为了让入库路径始终是存储根下的相对路径。
pub(super) struct TempDownload {
    pub absolute: PathBuf,
    pub relative: PathBuf,
}

/// 把运行令牌规范成安全的单级目录名，只保留 ASCII 字母数字、`-` 与 `_`。
/// 不允许 `.`，避免 `..` 之类的令牌形成路径穿越。
fn temp_run_token(run_token: &str) -> String {
    let token: String = run_token
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if token.is_empty() {
        "run".to_owned()
    } else {
        token
    }
}

/// 任务不存在、运行令牌变化或任务已暂停/终止时，下载失败不应算作上游故障。
fn is_task_interruption(error: &AppError) -> bool {
    matches!(
        error.code(),
        ErrorCode::ArtifactFileNotFound
            | ErrorCode::CargoRepositoryExportFileCorrupted
            | ErrorCode::ArtifactDuplicate
    )
}

impl RustupSyncTaskService {
    pub(super) async fn execute_file_download(
        &self,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        run_token: &str,
    ) -> Result<(), AppError> {
        let cache_raw = format!("{DIST_CACHE_ROOT}/{}", file.cache_path);
        let cache_normalized = cratestack_common::normalize_relative_slash_path(&cache_raw)
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 同步缓存路径不合法: {error}"),
                )
                .with_source(error)
            })?;
        let cache_relative = PathBuf::from(&cache_normalized);
        let target = self.storage.resolve(&cache_relative)?;
        if let Some(stored) = local_cached_object(
            &target,
            &cache_relative,
            file.expected_size_bytes,
            file.expected_sha256.as_deref(),
        )
        .await?
        {
            return self
                .mark_file_success(file, task, stored, true, None, run_token)
                .await;
        }
        EnvironmentService::with_database(self.config.clone(), self.db.clone())
            .with_probe_cache(self.runtime.probe_cache())
            .require_online_rustup_allowed()
            .await?;
        // 暂存路径必须包含运行令牌：暂停后恢复会产生新的 run_token，旧 worker
        // 仍可能在写旧文件；按令牌隔离目录可避免旧 worker 覆盖新 run 的 .part。
        let temp_relative = PathBuf::from(DOWNLOAD_TMP_ROOT)
            .join(task.id.to_string())
            .join(temp_run_token(run_token))
            .join(format!("{}.part", file.id));
        let temp_path = self.storage.resolve(&temp_relative)?;
        if let Some(parent) = temp_path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        let temp = TempDownload {
            absolute: temp_path,
            relative: temp_relative.clone(),
        };
        self.persist_running_file(file.id, &temp_relative, None, None, 0, run_token)
            .await?;
        let proxies = self.task_proxies(task.id).await?;
        if proxies.is_empty() {
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        // 任务里的代理快照保持创建时顺序用于追溯，本轮下载按运行时健康状态重排。
        let mut endpoints = proxies
            .iter()
            .map(|proxy| ProxySnapshot::from_model(proxy).to_endpoint())
            .collect::<Vec<_>>();
        self.health.sort_endpoints(&mut endpoints);
        let request_path = dist_request_path(&file.upstream_url);
        let mut last_error: Option<AppError> = None;
        let mut retry_count = 0;
        let mut attempted = false;
        let mut skipped_not_found = false;
        let mut skipped_by_health = false;
        // 同一端点最多尝试 retry_attempts() 次，但轮次之间必须先遍历完其它端点：
        // 一次上游失败立即换源，而不是在坏源上连续等待两次，失败后再换下一个。
        let max_rounds = endpoints
            .iter()
            .map(|endpoint| endpoint.retry_attempts())
            .max()
            .unwrap_or(1)
            .max(1);
        let mut not_found_keys: Vec<String> = Vec::new();
        for round in 1..=max_rounds {
            let mut round_attempted = false;
            for endpoint in &endpoints {
                if round > endpoint.retry_attempts() {
                    continue;
                }
                let key = health_key(endpoint);
                if not_found_keys.iter().any(|item| item == &key) {
                    continue;
                }
                let endpoint_path = endpoint
                    .root()
                    .map(|root| crate::path::dist_upstream_path(root, &request_path));
                if let Some(path) = endpoint_path.as_deref()
                    && self.health.is_not_found(&key, path)
                {
                    skipped_not_found = true;
                    continue;
                }
                let Some(_admission) = self.health.admit(&key) else {
                    skipped_by_health = true;
                    continue;
                };
                attempted = true;
                round_attempted = true;
                // 每轮都重新读取文件行：上一轮写入的 accept_ranges / etag / last_modified
                // 是断点续传的前提，沿用内存里的旧快照会让重试永远从头下载。
                let Some(current) = self.load_file_task(file.id).await? else {
                    return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
                };
                let started = std::time::Instant::now();
                match self
                    .download_via_proxy(endpoint, &request_path, &current, task, &temp, run_token)
                    .await
                {
                    Ok(stored) => {
                        let elapsed = started.elapsed();
                        self.health
                            .record_success_metrics(&key, elapsed, stored.size);
                        tracing::debug!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                            bytes = stored.size,
                            "rustup 同步文件下载成功"
                        );
                        if let Some(path) = endpoint_path.as_deref() {
                            self.health.clear_not_found(&key, path);
                        }
                        let sha = stored.sha256.clone();
                        let stored = self
                            .promote_temp_file(&temp, &target, &cache_relative, stored)
                            .await?;
                        return self
                            .mark_file_success(
                                &current,
                                task,
                                stored,
                                false,
                                Some((endpoint.proxy_repository_id, sha)),
                                run_token,
                            )
                            .await;
                    }
                    Err(error) => {
                        // 暂停、取消或 run_token 变化时，download_via_proxy 会把该错误
                        // 原样冒泡；先确认任务是否仍在本次运行，避免把它记成上游失败、
                        // 增加 retry_count 并继续换端点重试，甚至触发代理熔断。
                        if let Err(interruption) =
                            self.ensure_task_still_running(task.id, run_token).await
                            && is_task_interruption(&interruption)
                        {
                            tracing::debug!(
                                task_id = task.id,
                                file_task_id = file.id,
                                code = interruption.code().as_code(),
                                "rustup 同步任务已暂停、取消或运行令牌变化，停止当前文件下载"
                            );
                            return Err(interruption);
                        }
                        let slow_source = cratestack_platform::proxy::is_slow_source_error(&error);
                        self.health.record_failure_with_slow_source(
                            &key,
                            error.code(),
                            slow_source,
                        );
                        let not_found = error.code() == ErrorCode::ArtifactFileNotFound;
                        tracing::warn!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                            code = error.code().as_code(),
                            slow_source,
                            "rustup 同步文件下载失败，切换下一个端点"
                        );
                        let last_proxy_id = endpoint.proxy_repository_id;
                        let message = describe_error(&error);
                        retry_count += 1;
                        self.persist_running_file(
                            file.id,
                            &temp_relative,
                            last_proxy_id,
                            Some(&message),
                            retry_count,
                            run_token,
                        )
                        .await?;
                        last_error = Some(error);
                        if not_found {
                            // 该端点已确认缺失此文件：写入短时负缓存，后续轮次与后续任务
                            // 在 TTL 内都不再重复请求它。
                            if let Some(path) = endpoint_path.as_deref() {
                                self.health.record_not_found(&key, path);
                            }
                            not_found_keys.push(key);
                        }
                    }
                }
            }
            if !round_attempted {
                break;
            }
            if round < max_rounds {
                let backoff = endpoints
                    .iter()
                    .filter(|endpoint| endpoint.retry_attempts() > round)
                    .map(|endpoint| endpoint.retry_backoff().max(0))
                    .min()
                    .unwrap_or(0);
                if backoff > 0 {
                    let backoff_ms = u64::try_from(backoff).unwrap_or(0);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
        if !attempted && last_error.is_none() {
            if skipped_not_found && !skipped_by_health {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "所有代理端点均缓存该文件不存在",
                ));
            }
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamError,
                "所有代理端点均处于熔断状态",
            ));
        }
        Err(last_error.unwrap_or_else(|| AppError::new(ErrorCode::ProxyUpstreamError)))
    }

    pub(super) async fn download_via_proxy(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        request_path: &str,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        temp: &TempDownload,
        run_token: &str,
    ) -> Result<StoredObject, AppError> {
        let temp_path = temp.absolute.as_path();
        let root = endpoint
            .root()
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?;
        let upstream_path = crate::path::dist_upstream_path(root, request_path);
        let url = build_upstream_uri(root, &upstream_path)?;
        let client = self.runtime.client(endpoint)?;
        let existing = tokio::fs::metadata(temp_path)
            .await
            .map(|meta| meta.len())
            .unwrap_or(0);
        // 已有字节达到或超过期望长度时不能再发 Range：要么文件已完整（只需重新校验），
        // 要么上一轮写坏了，上游会回 416 让这个文件永久卡住。这两种情况都从头重下。
        let expected = u64::try_from(file.expected_size_bytes.max(0)).unwrap_or(u64::MAX);
        // 期望长度未知（manifest 未给出 size）时无法判断已有临时文件是残缺、
        // 完整还是损坏；此时续传会带着完整文件发 Range 触发上游 416，
        // 因此只在期望长度明确且尚未达到时才续传，其余情况整份重下覆盖。
        let resumable = existing > 0 && expected > 0 && existing < expected;
        let resume = resumable && file.accept_ranges.unwrap_or(false);
        let mut request = client.get(&url);
        if resume {
            let range = Range::bytes(existing..).map_err(|_| {
                AppError::with_message(ErrorCode::ProxyUpstreamInvalid, "rustup 续传 Range 无效")
            })?;
            let mut range_headers = reqwest::header::HeaderMap::new();
            range_headers.typed_insert(range);
            request = request.headers(range_headers);
            // 本组校验器只对产生它的同一代理有效：各镜像 ETag/Last-Modified 不同，
            // 跨镜像携带 If-Range 会收到 200 全文并截断已有 .part，大文件因此反复从头下载。
            let same_source = file.last_proxy_repository_id == endpoint.proxy_repository_id;
            if same_source
                && let Some(validator) = file.etag.as_deref().or(file.last_modified.as_deref())
            {
                request = request.header("If-Range", validator);
            }
        }
        let response = request.send().await.map_err(|error| {
            AppError::with_message(ErrorCode::ProxyUpstreamError, "rustup 上游请求失败")
                .with_source(error)
        })?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            // 把实际探测的上游 URL 带进文件任务错误，避免界面只看到“制品文件不存在”
            // 却无法判断究竟是哪个代理缺少文件。
            return Err(AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
                format!("上游文件不存在: {url}"),
            ));
        }
        if !status.is_success() {
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamError,
                format!("rustup 上游返回状态码 {status}"),
            ));
        }
        let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        if partial && !resume {
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamInvalid,
                "rustup 续传响应 Content-Range 无效",
            ));
        }
        // 只有上游确实从本地已有长度处继续时才能追加写，否则必须整份重下。
        let append = if partial && resume {
            if content_range_start(&response)? != existing {
                return Err(AppError::with_message(
                    ErrorCode::ProxyUpstreamInvalid,
                    "rustup 续传响应 Content-Range 无效",
                ));
            }
            true
        } else {
            false
        };
        self.update_range_metadata(file.id, &response, run_token)
            .await?;
        // 续传时前缀字节不在本次响应里，必须重新读一遍临时文件才能算出整体摘要，
        // 否则校验必然失败并把已经下载好的部分删掉，大文件会永远重来。
        let (mut hasher, prefix_len) = if append {
            let prefix_path = temp_path.to_path_buf();
            tokio::task::spawn_blocking(move || prefix_hasher(&prefix_path))
                .await
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??
        } else {
            (Sha256::new(), 0)
        };
        if prefix_len != if append { existing } else { 0 } {
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamInvalid,
                "rustup 续传响应 Content-Range 无效",
            ));
        }
        let mut written = prefix_len;
        if !append {
            tokio::fs::File::create(temp_path).await.map_err(io_error)?;
        }
        let mut handle = tokio::fs::OpenOptions::new()
            .append(append)
            .write(true)
            .open(temp_path)
            .await
            .map_err(io_error)?;
        let mut stream = response.bytes_stream();
        let mut slow_source = self
            .health
            .slow_source_policy()
            .map(|policy| policy.guard());
        let mut last_progress_bytes = written;
        let mut last_progress_at = std::time::Instant::now();
        let started = std::time::Instant::now();
        let total_timeout = endpoint
            .download_total_timeout()
            .and_then(|millis| u64::try_from(millis).ok())
            .map(Duration::from_millis);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| {
                AppError::with_message(ErrorCode::ProxyUpstreamError, "rustup 上游响应读取失败")
                    .with_source(error)
            })?;
            if let Some(limit) = total_timeout
                && started.elapsed() >= limit
            {
                return Err(AppError::with_message(
                    ErrorCode::ProxyUpstreamError,
                    format!("下载超过总时长上限: {} 毫秒", limit.as_millis()),
                ));
            }
            if !chunk.is_empty() {
                hasher.update(&chunk);
                handle.write_all(&chunk).await.map_err(io_error)?;
                written = written.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                if let Some(guard) = slow_source.as_mut()
                    && let Err(message) = guard.observe(chunk.len())
                {
                    return Err(AppError::with_message(
                        ErrorCode::ProxyUpstreamError,
                        message,
                    ));
                }
            }
            if written - last_progress_bytes >= PROGRESS_UPDATE_BYTES
                || last_progress_at.elapsed() >= PROGRESS_UPDATE_INTERVAL
            {
                self.report_download_progress(task.id, file.id, written, run_token)
                    .await?;
                last_progress_bytes = written;
                last_progress_at = std::time::Instant::now();
            }
        }
        handle.flush().await.map_err(io_error)?;
        drop(handle);
        if written != last_progress_bytes {
            self.report_download_progress(task.id, file.id, written, run_token)
                .await?;
        }
        let sha256 = hex::encode(hasher.finalize());
        verify_temp_file(temp_path, file, written, &sha256).await?;
        StoredObject::new(&temp.relative, written, sha256)
    }

    pub(super) async fn promote_temp_file(
        &self,
        temp: &TempDownload,
        target: &Path,
        target_relative: &Path,
        stored: StoredObject,
    ) -> Result<StoredObject, AppError> {
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
        }
        tokio::fs::rename(&temp.absolute, target)
            .await
            .map_err(io_error)?;
        // 运行令牌目录可能仍包含同批次其它 .part；目录为空时顺手清理，
        // 非空时 remove_dir 失败不影响已经成功的缓存落盘。
        if let Some(parent) = temp.absolute.parent() {
            let _ = tokio::fs::remove_dir(parent).await;
        }
        StoredObject::new(target_relative, stored.size, stored.sha256)
    }

    pub(super) async fn mark_file_success(
        &self,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        stored: StoredObject,
        skipped: bool,
        proxy: Option<(Option<i64>, String)>,
        run_token: &str,
    ) -> Result<(), AppError> {
        retry_database_busy(|| async {
            self.mark_file_success_once(
                file,
                task,
                stored.clone(),
                skipped,
                proxy.clone(),
                run_token,
            )
            .await
        })
        .await
    }

    async fn mark_file_success_once(
        &self,
        file: &rustup_sync_task_file::Model,
        task: &rustup_sync_task::Model,
        stored: StoredObject,
        skipped: bool,
        proxy: Option<(Option<i64>, String)>,
        run_token: &str,
    ) -> Result<(), AppError> {
        let status = if skipped {
            FILE_STATUS_SKIPPED
        } else {
            FILE_STATUS_DOWNLOADED
        };
        let proxy_id = proxy.as_ref().and_then(|(id, _)| *id);
        let db = self.db.clone();
        let registry = self.registry();
        let file_id = file.id;
        let package_file_id = file.rustup_package_file_id;
        let run_token = run_token.to_owned();
        let resolved_version = task.resolved_version.clone();
        let storage_path = slash_path(&stored.relative_path);
        let size_bytes =
            i64::try_from(stored.size).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let sha256 = stored.sha256.clone();
        let now = cratestack_common::time::now().fixed_offset();
        transaction_write(&db, move |txn| {
            Box::pin(async move {
                let result = rustup_sync_task_file::Entity::update_many()
                    .col_expr(rustup_sync_task_file::Column::Status, Expr::value(status))
                    .col_expr(
                        rustup_sync_task_file::Column::DownloadedBytes,
                        Expr::value(size_bytes),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::LastProxyRepositoryId,
                        Expr::value(proxy_id),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::LastError,
                        Expr::value(None::<String>),
                    )
                    .col_expr(rustup_sync_task_file::Column::UpdatedAt, Expr::value(now))
                    .filter(rustup_sync_task_file::Column::Id.eq(file_id))
                    .filter(rustup_sync_task_file::Column::RunToken.eq(run_token.as_str()))
                    .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                if result.rows_affected == 0 {
                    return Ok(());
                }
                rustup_package_file::Entity::update_many()
                    .col_expr(
                        rustup_package_file::Column::StoragePath,
                        Expr::value(Some(storage_path.clone())),
                    )
                    .col_expr(
                        rustup_package_file::Column::SizeBytes,
                        Expr::value(size_bytes),
                    )
                    .col_expr(
                        rustup_package_file::Column::Status,
                        Expr::value(PACKAGE_FILE_STATUS_DOWNLOADED),
                    )
                    .col_expr(
                        rustup_package_file::Column::Sha256,
                        Expr::value(Some(sha256.clone())),
                    )
                    .col_expr(
                        rustup_package_file::Column::ErrorMessage,
                        Expr::value(None::<String>),
                    )
                    .col_expr(rustup_package_file::Column::UpdatedAt, Expr::value(now))
                    .filter(rustup_package_file::Column::Id.eq(package_file_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                let package_file = rustup_package_file::Entity::find_by_id(package_file_id)
                    .one(txn)
                    .await
                    .map_err(map_db_error)?;
                if let (Some(package_file), Some(version)) =
                    (package_file, resolved_version.as_deref())
                {
                    registry
                        .register_artifact_on(
                            txn,
                            ARTIFACT_SOURCE_SYNC,
                            Some(package_file.package_name.as_str()),
                            Some(version),
                            package_file.file_name.as_str(),
                            &stored,
                        )
                        .await?;
                }
                Ok(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    pub(super) async fn fail_file(
        &self,
        file_task_id: i64,
        proxy_repository_id: Option<i64>,
        message: &str,
        run_token: &str,
    ) -> Result<(), AppError> {
        let message = truncate(message, ERROR_MESSAGE_MAX_LEN);
        retry_database_busy(|| async {
            self.fail_file_once(file_task_id, proxy_repository_id, &message, run_token)
                .await
        })
        .await
    }

    /// 原子写入文件失败态与包文件失败态，避免只更新一半后无法再次修复。
    async fn fail_file_once(
        &self,
        file_task_id: i64,
        proxy_repository_id: Option<i64>,
        message: &str,
        run_token: &str,
    ) -> Result<(), AppError> {
        let db = self.db.clone();
        let message = message.to_owned();
        let run_token = run_token.to_owned();
        transaction_write(&db, move |txn| {
            Box::pin(async move {
                let now = cratestack_common::time::now().fixed_offset();
                let result = rustup_sync_task_file::Entity::update_many()
                    .col_expr(
                        rustup_sync_task_file::Column::Status,
                        Expr::value(FILE_STATUS_FAILED),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::RetryCount,
                        Expr::expr(sea_orm::sea_query::ExprTrait::add(
                            Expr::col(rustup_sync_task_file::Column::RetryCount),
                            1,
                        )),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::LastProxyRepositoryId,
                        Expr::value(proxy_repository_id),
                    )
                    .col_expr(
                        rustup_sync_task_file::Column::LastError,
                        Expr::value(Some(message.clone())),
                    )
                    .col_expr(rustup_sync_task_file::Column::UpdatedAt, Expr::value(now))
                    .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
                    .filter(rustup_sync_task_file::Column::RunToken.eq(run_token.as_str()))
                    .filter(rustup_sync_task_file::Column::Status.is_in([
                        FILE_STATUS_PENDING,
                        FILE_STATUS_QUEUED,
                        FILE_STATUS_RUNNING,
                    ]))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                if result.rows_affected == 0 {
                    return Ok(());
                }
                let file = rustup_sync_task_file::Entity::find_by_id(file_task_id)
                    .one(txn)
                    .await
                    .map_err(map_db_error)?;
                let Some(file) = file else {
                    return Ok(());
                };
                rustup_package_file::Entity::update_many()
                    .col_expr(
                        rustup_package_file::Column::Status,
                        Expr::value(PACKAGE_FILE_STATUS_FAILED),
                    )
                    .col_expr(
                        rustup_package_file::Column::RetryCount,
                        Expr::expr(sea_orm::sea_query::ExprTrait::add(
                            Expr::col(rustup_package_file::Column::RetryCount),
                            1,
                        )),
                    )
                    .col_expr(
                        rustup_package_file::Column::ErrorMessage,
                        Expr::value(Some(message.clone())),
                    )
                    .col_expr(rustup_package_file::Column::UpdatedAt, Expr::value(now))
                    .filter(rustup_package_file::Column::Id.eq(file.rustup_package_file_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    pub(super) async fn try_claim_queued_file(
        &self,
        file_task_id: i64,
        run_token: &str,
    ) -> Result<bool, AppError> {
        retry_database_busy(|| async {
            self.try_claim_queued_file_once(file_task_id, run_token)
                .await
        })
        .await
    }

    async fn try_claim_queued_file_once(
        &self,
        file_task_id: i64,
        run_token: &str,
    ) -> Result<bool, AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::Status,
                Expr::value(FILE_STATUS_RUNNING),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_QUEUED))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(result.rows_affected == 1)
    }

    pub(super) async fn persist_running_file(
        &self,
        file_task_id: i64,
        temp_relative: &Path,
        proxy_repository_id: Option<i64>,
        last_error: Option<&str>,
        retry_count: i32,
        run_token: &str,
    ) -> Result<(), AppError> {
        retry_database_busy(|| async {
            self.persist_running_file_once(
                file_task_id,
                temp_relative,
                proxy_repository_id,
                last_error,
                retry_count,
                run_token,
            )
            .await
        })
        .await
    }

    async fn persist_running_file_once(
        &self,
        file_task_id: i64,
        temp_relative: &Path,
        proxy_repository_id: Option<i64>,
        last_error: Option<&str>,
        retry_count: i32,
        run_token: &str,
    ) -> Result<(), AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::TempPath,
                Expr::value(Some(slash_path(temp_relative))),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastProxyRepositoryId,
                Expr::value(proxy_repository_id),
            )
            .col_expr(
                rustup_sync_task_file::Column::LastError,
                Expr::value(last_error.map(str::to_owned)),
            )
            .col_expr(
                rustup_sync_task_file::Column::RetryCount,
                Expr::value(retry_count),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
        }
        Ok(())
    }

    pub(super) async fn update_range_metadata(
        &self,
        file_task_id: i64,
        response: &reqwest::Response,
        run_token: &str,
    ) -> Result<(), AppError> {
        retry_database_busy_limited(
            || async {
                self.update_range_metadata_once(file_task_id, response, run_token)
                    .await
            },
            10,
        )
        .await
    }

    async fn update_range_metadata_once(
        &self,
        file_task_id: i64,
        response: &reqwest::Response,
        run_token: &str,
    ) -> Result<(), AppError> {
        let headers = response.headers();
        let accept_ranges = headers
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("bytes"));
        let etag = header_text(headers, reqwest::header::ETAG);
        let last_modified = header_text(headers, reqwest::header::LAST_MODIFIED);
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::AcceptRanges,
                Expr::value(Some(accept_ranges)),
            )
            .col_expr(rustup_sync_task_file::Column::Etag, Expr::value(etag))
            .col_expr(
                rustup_sync_task_file::Column::LastModified,
                Expr::value(last_modified),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
        }
        Ok(())
    }

    async fn update_file_downloaded_bytes_once(
        &self,
        file_task_id: i64,
        downloaded: u64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let result = rustup_sync_task_file::Entity::update_many()
            .col_expr(
                rustup_sync_task_file::Column::DownloadedBytes,
                Expr::value(
                    i64::try_from(downloaded)
                        .map_err(|_| AppError::new(ErrorCode::InternalError))?,
                ),
            )
            .col_expr(
                rustup_sync_task_file::Column::UpdatedAt,
                Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(rustup_sync_task_file::Column::Id.eq(file_task_id))
            .filter(rustup_sync_task_file::Column::RunToken.eq(run_token))
            .filter(rustup_sync_task_file::Column::Status.eq(FILE_STATUS_RUNNING))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        if result.rows_affected == 0 {
            return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
        }
        Ok(())
    }

    /// 上报下载进度：数据库繁忙时进度写失败不应中断正在进行的 HTTP 流。
    async fn report_download_progress(
        &self,
        task_id: i64,
        file_task_id: i64,
        downloaded: u64,
        run_token: &str,
    ) -> Result<(), AppError> {
        if let Err(error) = self.ensure_task_still_running(task_id, run_token).await {
            if is_database_busy_error(&error) {
                tracing::warn!(
                    task_id,
                    file_task_id,
                    error = %error,
                    "检查 rustup 同步任务状态时数据库繁忙，继续当前下载"
                );
            } else {
                return Err(error);
            }
        }
        if let Err(error) = self
            .update_file_downloaded_bytes_once(file_task_id, downloaded, run_token)
            .await
        {
            if is_database_busy_error(&error) {
                tracing::warn!(
                    task_id,
                    file_task_id,
                    error = %error,
                    "更新 rustup 下载进度时数据库繁忙，跳过本次进度写入"
                );
            } else {
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) async fn ensure_task_still_running(
        &self,
        task_id: i64,
        run_token: &str,
    ) -> Result<(), AppError> {
        let Some(task) = self.load_task_limited(task_id, 2).await? else {
            return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
        };
        if !is_current_run(&task, run_token) {
            return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
        }
        if task.pause_requested || task.stop_requested {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        if is_terminal_status(task.status) {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_run_token_sanitizes_path_and_limits_length() {
        assert_eq!(temp_run_token("abc-123_x"), "abc-123_x");
        assert_eq!(temp_run_token("../../run token"), "______run_token");
        assert_eq!(temp_run_token(""), "run");
        assert_eq!(temp_run_token(&"a".repeat(100)).len(), 64);
    }

    #[test]
    fn task_interruptions_are_not_upstream_failures() {
        for code in [
            ErrorCode::ArtifactFileNotFound,
            ErrorCode::CargoRepositoryExportFileCorrupted,
            ErrorCode::ArtifactDuplicate,
        ] {
            assert!(is_task_interruption(&AppError::new(code)));
        }
        assert!(!is_task_interruption(&AppError::new(
            ErrorCode::ProxyUpstreamError
        )));
    }
}
