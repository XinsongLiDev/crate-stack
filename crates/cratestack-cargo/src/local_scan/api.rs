//! api 子模块。

use super::*;

/// 扫描租约守卫：正常结束时显式释放，请求被超时层取消（future 被丢弃）时
/// 以独立任务释放租约，避免同步扫描超时后租约残留到 lease_ttl_ms 过期。
struct ScanLeaseGuard {
    db: DatabaseConnection,
    token: String,
    clock: Clock,
}

impl ScanLeaseGuard {
    fn new(db: DatabaseConnection, token: String, clock: Clock) -> Self {
        Self { db, token, clock }
    }

    async fn release(mut self) {
        let token = std::mem::take(&mut self.token);
        release_lease_for(&self.db, &token, &self.clock).await;
    }
}

impl Drop for ScanLeaseGuard {
    fn drop(&mut self) {
        let token = std::mem::take(&mut self.token);
        if token.is_empty() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let db = self.db.clone();
        let clock = self.clock.clone();
        handle.spawn(async move {
            release_lease_for(&db, &token, &clock).await;
        });
    }
}

impl LocalScanService {
    /// 扫描配置响应。
    pub async fn config_view(&self) -> Result<LocalScanConfigResponse, AppError> {
        let storage = self.storage.clone();
        let config = self.config.clone();
        tokio::task::spawn_blocking(move || {
            let storage_root = storage_root_path(&storage)?;
            let inbox = config.local_scan.effective_import_inbox_root(&storage_root);
            // 存储根可用性随配置一起下发：页面据此在点按钮前提示，而不是让用户先撞一次 409。
            let storage_root_exists = storage_root.is_dir();
            let has_cargo_dir = storage_root.join("cargo").is_dir();
            let has_rustup_dir = storage_root.join("rustup").is_dir();
            Ok(LocalScanConfigResponse {
                enabled: config.local_scan.enabled,
                import_inbox_root: to_slash_path(&inbox),
                storage_root: to_slash_path(&storage_root),
                storage_root_exists,
                has_cargo_dir,
                has_rustup_dir,
                fixed_delay: iso_duration(config.local_scan.fixed_delay_ms),
                stable_quiet_period_millis: i64::try_from(config.local_scan.stable_quiet_period_ms)
                    .unwrap_or(i64::MAX),
                max_files_per_run: normalize_max_files(config.local_scan.max_files_per_run),
            })
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?
    }

    /// 执行导入收件箱扫描。
    pub async fn scan_import_inbox(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let token = self.acquire_lease().await?;
        let lease = ScanLeaseGuard::new(self.db.clone(), token, self.clock.clone());
        let result = self.scan_import_inbox_inner(request).await;
        lease.release().await;
        result
    }

    /// 执行元数据重建。
    pub async fn rebuild_metadata(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let token = self.acquire_lease().await?;
        let lease = ScanLeaseGuard::new(self.db.clone(), token, self.clock.clone());
        let result = self.rebuild_metadata_inner(request).await;
        lease.release().await;
        result
    }

    /// 执行正式存储对账。
    pub async fn reconcile_storage(
        &self,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        let token = self.acquire_lease().await?;
        let lease = ScanLeaseGuard::new(self.db.clone(), token, self.clock.clone());
        let result = self.reconcile_storage_inner(request).await;
        lease.release().await;
        result
    }

    /// 按类型分派扫描。
    pub async fn execute(
        &self,
        scan_type: LocalScanType,
        request: &LocalScanRequest,
    ) -> Result<LocalScanResponse, AppError> {
        match scan_type {
            LocalScanType::ImportInbox => self.scan_import_inbox(request).await,
            LocalScanType::RebuildMetadata => self.rebuild_metadata(request).await,
            LocalScanType::StorageReconcile => self.reconcile_storage(request).await,
        }
    }

    /// 创建本地扫描后台任务。
    pub async fn create_task(
        &self,
        request: Option<CreateLocalScanTaskRequest>,
    ) -> Result<JobView, AppError> {
        let request = normalize_task_request(request)?;
        let scan_type = LocalScanType::from_code(
            request
                .scan_type
                .ok_or_else(|| AppError::new(ErrorCode::CargoExportRegistryLimitExceeded))?,
        )?;
        let title = build_task_title(scan_type, request.dry_run());
        let request_json = serde_json::to_string(&request).map_err(json_error)?;
        let job = JobLifecycle::new(self.db.clone())
            .create(scan_type.job_type(), &title, Some(&request_json))
            .await?;
        let job_id = job.id;
        self.enqueue(job_id, scan_type.job_type()).await?;
        self.get_task(job_id).await
    }

    /// 查询本地扫描任务。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_scan_job(job_id).await?;
        Ok(JobView::from_model(&job))
    }

    /// 读取扫描任务；不存在时按本地扫描语义返回专用错误码。
    pub(super) async fn require_scan_job(
        &self,
        job_id: i64,
    ) -> Result<cratestack_infra::entity::job::Model, AppError> {
        JobLifecycle::new(self.db.clone())
            .require_job(job_id)
            .await
            .map_err(|error| {
                if error.code() == ErrorCode::ArtifactFileNotFound {
                    AppError::new(ErrorCode::ArtifactFileNotFound)
                } else {
                    error
                }
            })
    }

    /// 取消本地扫描任务。
    pub async fn cancel_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_scan_job(job_id).await?;
        require_local_scan_job(&job)?;
        if JobLifecycle::is_terminal(job.status) {
            return Ok(JobView::from_model(&job));
        }
        JobLifecycle::new(self.db.clone())
            .mark_canceled(job_id)
            .await?;
        self.get_task(job_id).await
    }
}
