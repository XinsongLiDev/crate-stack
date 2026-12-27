//! Cargo 仓库包打包的任务化编排。
//!
//! 同步 `/bundles/pack` 端点把「上传 .crate」与「打包成 zip」压在同一个 HTTP 请求里，
//! 上千个 crate 时容易被 `[chunk_upload].request_timeout_ms` 截断。这里改成两步：
//! 请求只把文件暂存到 `imports/` 并创建任务，打包与摘要计算交给任务队列，
//! 完成后由 `/pack-tasks/{job_id}/download` 流式下载产物。
//!
//! 状态迁移、队列投递与失败清理由 [`cratestack_platform::job::task`] 的通用骨架完成，
//! 本模块只描述任务身份与打包业务体。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::job;
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::job::task::{self, JobTaskHandler, TaskFuture};
use cratestack_platform::job::{JobQueue, JobType, JobView};

use crate::bundle::{CargoRepositoryExportService, PackedBundle};
use crate::export_task::ExportFile;
use crate::registry::normalize_registry_code;

/// 日志与提示语里的任务名称。
const TASK_LABEL: &str = "Cargo 仓库包打包";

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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
        capacity: Arc<cratestack_infra::ExportCapacityGuard>,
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
            return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let request = BundlePackTaskRequest {
            registry_code: registry_code.clone(),
            files: files
                .into_iter()
                .map(|(name, path)| StagedPackFile { name, path })
                .collect(),
        };
        let request_json = task::serialize_request(&request, TASK_LABEL)?;
        let title = format!("{TASK_LABEL} {registry_code}");
        task::create_task(self, &title, &request_json).await
    }

    /// 查询打包任务，任务不存在或类型不符时报错。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        task::task_view(self, job_id).await
    }

    /// 下载已完成任务的产物。
    pub async fn download_task(&self, job_id: i64) -> Result<ExportFile, AppError> {
        let job = task::require_job(self, job_id).await?;
        task::ensure_success(&job, ErrorCode::ArtifactDuplicate)?;
        let result = read_result(&job)?;
        let path = self.resolve(&result.relative_path).await?;
        let file_name = if result.file_name.trim().is_empty() {
            path.file_name()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
                .ok_or_else(|| {
                    AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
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
    pub async fn run_task(&self, job_id: i64) -> Result<(), AppError> {
        task::run_task(self, job_id).await
    }

    /// 读取请求、还原暂存路径并执行打包。
    async fn pack_all(&self, job: &job::Model) -> Result<CargoBundlePackTaskResult, AppError> {
        let request: BundlePackTaskRequest = task::parse_request(job, TASK_LABEL)?;
        let files = self.resolve_files(&request).await?;
        let outcome = self.export.pack(Some(&request.registry_code), files).await;
        remove_staged(&self.storage, &request.staged_paths()).await;
        outcome.map(CargoBundlePackTaskResult::from_packed)
    }

    /// 把暂存相对路径还原为绝对路径。
    async fn resolve_files(
        &self,
        request: &BundlePackTaskRequest,
    ) -> Result<Vec<(String, PathBuf)>, AppError> {
        let storage = self.storage.clone();
        let files = request
            .files
            .iter()
            .map(|file| (file.name.clone(), file.path.clone()))
            .collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || {
            files
                .into_iter()
                .map(|(name, raw)| {
                    let normalized = cratestack_common::normalize_relative_slash_path(&raw)
                        .map_err(|_| AppError::new(ErrorCode::CargoExportFileNameInvalid))?;
                    let path = storage.resolve(Path::new(&normalized))?;
                    Ok((name, path))
                })
                .collect()
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?
    }

    /// 解析产物路径，文件不存在时报「任务尚未完成」。
    async fn resolve(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let relative_path = relative_path.to_owned();
        tokio::task::spawn_blocking(move || {
            let normalized = cratestack_common::normalize_relative_slash_path(&relative_path)
                .map_err(|_| AppError::new(ErrorCode::ArtifactDuplicate))?;
            let path = storage
                .resolve(Path::new(&normalized))
                .map_err(|_| AppError::new(ErrorCode::ArtifactDuplicate))?;
            if !path.is_file() {
                return Err(AppError::new(ErrorCode::ArtifactDuplicate));
            }
            Ok(path)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?
    }
}

impl JobTaskHandler for CargoBundlePackTaskService {
    fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    fn queue(&self) -> Option<&Arc<JobQueue>> {
        self.queue.as_ref()
    }

    fn job_type(&self) -> JobType {
        JobType::CargoBundlePack
    }

    fn task_label(&self) -> &'static str {
        TASK_LABEL
    }

    fn fallback_message(&self) -> &'static str {
        "Cargo 仓库包打包任务失败"
    }

    fn not_found_error(&self) -> ErrorCode {
        ErrorCode::ArtifactFileNotFound
    }

    fn type_invalid_error(&self) -> ErrorCode {
        ErrorCode::CargoExportFileNameInvalid
    }

    fn staged_paths(&self, job: &job::Model) -> Vec<String> {
        task::parse_request::<BundlePackTaskRequest>(job, TASK_LABEL)
            .map(|request| request.staged_paths())
            .unwrap_or_default()
    }

    fn execute<'a>(&'a self, job: &'a job::Model) -> TaskFuture<'a> {
        Box::pin(async move {
            let result = self.pack_all(job).await?;
            tracing::info!(
                job_id = job.id,
                crates = result.crate_count,
                skipped = result.skipped_count,
                "Cargo 仓库包打包任务完成"
            );
            task::serialize_result(&result, TASK_LABEL)
        })
    }
}

/// 解析任务结果体。
fn read_result(job: &job::Model) -> Result<CargoBundlePackTaskResult, AppError> {
    let raw = job.result_json.as_deref().ok_or_else(|| {
        AppError::with_message(ErrorCode::ArtifactDuplicate, "Cargo 仓库包打包任务结果缺失")
    })?;
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(ErrorCode::InternalError, "Cargo 仓库包打包任务结果无法解析")
            .with_source(error)
    })
}

/// 删除暂存文件；失败只记日志。
async fn remove_staged(storage: &LocalStorage, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let storage = storage.clone();
    let paths = paths.to_vec();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        for path in paths {
            if let Err(error) = storage.remove(Path::new(&path)) {
                tracing::warn!(path, error = %error, "清理打包暂存文件失败");
            }
        }
    })
    .await
    {
        tracing::warn!(%error, "清理打包暂存文件任务失败");
    }
}
