//! Cargo 仓库包打包的任务化编排。
//!
//! 同步 `/bundles/pack` 端点把「上传 .crate」与「打包成 zip」压在同一个 HTTP 请求里，
//! 上千个 crate 时容易被 `[chunk_upload].request_timeout_ms` 截断。这里改成两步：
//! 请求只把文件暂存到 `imports/` 并创建任务，打包与摘要计算交给任务队列，
//! 完成后由 `/pack-tasks/{job_id}/download` 流式下载产物。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::job::{self, Entity as JobEntity};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobTask, JobType, JobView};

use crate::bundle::{CargoRepositoryExportService, PackedBundle};
use crate::export_task::ExportFile;
use crate::registry::normalize_registry_code;

/// 暂存文件描述：上传时的原始文件名 + 存储根下的相对路径。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StagedPackFile {
    /// 上传时的原始文件名。
    name: String,
    /// 相对存储根的暂存路径。
    path: String,
}

/// 任务请求体，写入 `job.request_json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundlePackTaskRequest {
    /// 目标仓库 code。
    registry_code: String,
    /// 已暂存的散装 crate 文件。
    files: Vec<StagedPackFile>,
}

impl BundlePackTaskRequest {
    /// 暂存文件的相对路径列表，用于失败后清理。
    fn staged_paths(&self) -> Vec<String> {
        self.files.iter().map(|file| file.path.clone()).collect()
    }
}

/// 任务结果体，写入 `job.result_json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CargoBundlePackTaskResult {
    /// 产物相对存储根的路径。
    pub relative_path: String,
    /// 产物文件名，下载时作为 `Content-Disposition` 的文件名。
    pub file_name: String,
    /// 产物字节数。
    pub size_bytes: i64,
    /// 已打包的 crate 数量。
    pub crate_count: i32,
    /// 被跳过的文件数量。
    pub skipped_count: i32,
    /// 被跳过文件的说明，每项形如「文件名: 原因」。
    pub skipped_files: Vec<String>,
}

impl CargoBundlePackTaskResult {
    /// 从打包结果构造任务结果。
    fn from_packed(bundle: PackedBundle) -> Self {
        Self {
            relative_path: bundle.relative_path,
            file_name: bundle.file_name,
            size_bytes: bundle.size_bytes,
            crate_count: bundle.crate_count,
            skipped_count: bundle.skipped_count,
            skipped_files: bundle.skipped_files,
        }
    }
}

/// Cargo 仓库包打包任务服务。
#[derive(Debug, Clone)]
pub struct CargoBundlePackTaskService {
    db: DatabaseConnection,
    storage: LocalStorage,
    export: CargoRepositoryExportService,
    queue: Option<Arc<JobQueue>>,
}

impl CargoBundlePackTaskService {
    /// 创建打包任务服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        capacity: Arc<rsp_infra::ExportCapacityGuard>,
    ) -> Self {
        Self {
            export: CargoRepositoryExportService::new(db.clone(), storage.clone(), capacity),
            db,
            storage,
            queue: None,
        }
    }

    /// 绑定任务队列；未绑定时退化为进程内 `tokio::spawn`。
    pub fn with_queue(mut self, queue: Option<Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 创建打包任务并提交后台执行。
    ///
    /// `files` 每项是（原始文件名，已暂存到存储根下的相对路径）。
    pub async fn create_task(
        &self,
        registry_code: &str,
        files: Vec<(String, String)>,
    ) -> Result<JobView, AppError> {
        let registry_code = normalize_registry_code(registry_code)?;
        if files.is_empty() {
            return Err(AppError::new(ErrorCode::CargoRepositoryPackEmpty));
        }
        let request = BundlePackTaskRequest {
            registry_code: registry_code.clone(),
            files: files
                .into_iter()
                .map(|(name, path)| StagedPackFile { name, path })
                .collect(),
        };
        let request_json = serde_json::to_string(&request).map_err(|error| json_error(&error))?;
        let title = format!("Cargo 仓库包打包 {registry_code}");
        let job = self
            .lifecycle()
            .create(JobType::CargoBundlePack, &title, Some(&request_json))
            .await?;
        self.enqueue(job.id).await;
        Ok(JobView::from_model(&job))
    }

    /// 查询打包任务，任务不存在或类型不符时报错。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_job(job_id).await?;
        Ok(JobView::from_model(&job))
    }

    /// 下载已完成任务的产物。
    pub async fn download_task(&self, job_id: i64) -> Result<ExportFile, AppError> {
        let job = self.require_job(job_id).await?;
        ensure_success(&job)?;
        let result = read_result(&job)?;
        let path = self.resolve(&result.relative_path)?;
        let file_name = if result.file_name.trim().is_empty() {
            path.file_name()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
                .ok_or_else(|| {
                    AppError::with_message(
                        ErrorCode::CargoBundlePackTaskNotReady,
                        "Cargo 仓库包打包任务产物文件名缺失",
                    )
                })?
        } else {
            result.file_name
        };
        Ok(ExportFile {
            path,
            file_name,
            etag: None,
        })
    }

    /// 执行一次打包任务：任务不是待执行状态时直接返回。
    pub async fn run_task(&self, job_id: i64) {
        let job = match self.require_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 仓库包打包任务无法启动");
                return;
            }
        };
        match self.lifecycle().mark_running(job_id, 5).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 仓库包打包任务状态更新失败");
                return;
            }
        }
        match self.pack_all(&job).await {
            Ok(result) => {
                let result_json = match serde_json::to_string(&result) {
                    Ok(value) => value,
                    Err(error) => {
                        self.fail(
                            job_id,
                            &job,
                            AppError::with_message(
                                ErrorCode::InternalError,
                                format!("Cargo 仓库包打包结果无法序列化：{error}"),
                            ),
                        )
                        .await;
                        return;
                    }
                };
                if let Err(error) = self
                    .lifecycle()
                    .mark_success(job_id, Some(&result_json))
                    .await
                {
                    tracing::warn!(job_id, error = %error, "Cargo 仓库包打包任务结果写入失败");
                }
                tracing::info!(
                    job_id,
                    crates = result.crate_count,
                    skipped = result.skipped_count,
                    "Cargo 仓库包打包任务完成"
                );
            }
            Err(error) => self.fail(job_id, &job, error).await,
        }
    }

    /// 读取请求、还原暂存路径并执行打包。
    async fn pack_all(&self, job: &job::Model) -> Result<CargoBundlePackTaskResult, AppError> {
        let request = read_request(job)?;
        let files = self.resolve_files(&request)?;
        let outcome = self.export.pack(Some(&request.registry_code), files).await;
        self.remove_staged(&request.staged_paths()).await;
        outcome.map(CargoBundlePackTaskResult::from_packed)
    }

    /// 把暂存相对路径还原为绝对路径。
    fn resolve_files(
        &self,
        request: &BundlePackTaskRequest,
    ) -> Result<Vec<(String, PathBuf)>, AppError> {
        request
            .files
            .iter()
            .map(|file| {
                let path = self.storage.resolve(Path::new(&file.path))?;
                Ok((file.name.clone(), path))
            })
            .collect()
    }

    /// 解析产物路径，文件不存在时报「任务尚未完成」。
    fn resolve(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        let path = self
            .storage
            .resolve(Path::new(relative_path))
            .map_err(|_| AppError::new(ErrorCode::CargoBundlePackTaskNotReady))?;
        if !path.is_file() {
            return Err(AppError::new(ErrorCode::CargoBundlePackTaskNotReady));
        }
        Ok(path)
    }

    /// 标记任务失败，并清理尚未消费的暂存文件。
    async fn fail(&self, job_id: i64, job: &job::Model, error: AppError) {
        if let Ok(request) = read_request(job) {
            self.remove_staged(&request.staged_paths()).await;
        }
        let message = safe_message(&error);
        if let Err(failure) = self.lifecycle().mark_failed(job_id, &message, None).await {
            tracing::warn!(job_id, error = %failure, "Cargo 仓库包打包任务失败状态写入失败");
        }
        tracing::warn!(job_id, error = %message, "Cargo 仓库包打包任务失败");
    }

    /// 删除暂存文件；失败只记日志。
    async fn remove_staged(&self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let storage = self.storage.clone();
        let paths = paths.to_vec();
        let _ = tokio::task::spawn_blocking(move || {
            for path in paths {
                if let Err(error) = storage.remove(Path::new(&path)) {
                    tracing::warn!(path, error = %error, "清理打包暂存文件失败");
                }
            }
        })
        .await;
    }

    /// 读取任务并校验类型。
    async fn require_job(&self, job_id: i64) -> Result<job::Model, AppError> {
        let job = JobEntity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::CargoBundlePackTaskNotFound))?;
        if job.job_type != JobType::CargoBundlePack.code() {
            return Err(AppError::new(ErrorCode::CargoBundlePackTaskTypeInvalid));
        }
        Ok(job)
    }

    /// 提交到任务队列；队列不可用时退化为进程内后台任务。
    async fn enqueue(&self, job_id: i64) {
        if let Some(queue) = self.queue.as_ref()
            && queue
                .submit(JobTask::new(job_id, JobType::CargoBundlePack))
                .is_ok()
        {
            return;
        }
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move { service.run_task(job_id).await });
            }
            Err(error) => {
                tracing::error!(%error, job_id, "提交 Cargo 仓库包打包后台任务失败");
                let message = "提交 Cargo 仓库包打包后台任务失败，请重试";
                if let Err(failure) = self.lifecycle().mark_pending_failed(job_id, message).await {
                    tracing::warn!(job_id, error = %failure, "Cargo 仓库包打包任务失败状态写入失败");
                }
            }
        }
    }

    /// 任务生命周期操作入口。
    fn lifecycle(&self) -> JobLifecycle {
        JobLifecycle::new(self.db.clone())
    }
}

/// 解析任务请求体。
fn read_request(job: &job::Model) -> Result<BundlePackTaskRequest, AppError> {
    let raw = job.request_json.as_deref().ok_or_else(|| {
        AppError::with_message(ErrorCode::InternalError, "Cargo 仓库包打包任务缺少请求参数")
    })?;
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("Cargo 仓库包打包任务请求无法解析：{error}"),
        )
    })
}

/// 解析任务结果体。
fn read_result(job: &job::Model) -> Result<CargoBundlePackTaskResult, AppError> {
    let raw = job.result_json.as_deref().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoBundlePackTaskNotReady,
            "Cargo 仓库包打包任务结果缺失",
        )
    })?;
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("Cargo 仓库包打包任务结果无法解析：{error}"),
        )
    })
}

/// 任务必须处于成功状态才允许下载产物。
fn ensure_success(job: &job::Model) -> Result<(), AppError> {
    if job.status != rsp_platform::job::JobStatus::Success.code() {
        return Err(AppError::new(ErrorCode::CargoBundlePackTaskNotReady));
    }
    Ok(())
}

/// 失败原因兜底：错误消息为空时生成可追溯的错误 ID。
fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        format!("Cargo 仓库包打包任务失败，错误 ID {}", Uuid::new_v4())
    } else {
        message.to_owned()
    }
}

fn json_error(error: &serde_json::Error) -> AppError {
    AppError::with_message(
        ErrorCode::InternalError,
        format!("Cargo 仓库包打包任务请求无法序列化：{error}"),
    )
}

fn map_db_error(error: DbErr) -> AppError {
    AppError::with_message(ErrorCode::InternalError, format!("数据库操作失败：{error}"))
        .with_source(error)
}
