//! Cargo 散装 crate 批量导入的任务化编排。
//!
//! 网页端一次选中上千个 `.crate` 时，同步导入会被 HTTP 请求超时打断
//! （`[chunk_upload].request_timeout_ms` 到期后 tower-http 直接丢弃 handler future）。
//! 这里把「接收文件」与「解析入库」拆成两步：请求只把文件搬到 `imports/` 暂存
//! 并创建任务，真正的元数据解析、去重与入库交给任务队列，前端按任务 ID 轮询进度。
//!
//! 暂存位置必须是 `imports/` 的**直接子文件**：`cleanup_import_staging` 只清理
//! `imports/`、`rustup/imports/staging` 与 `cargo/{registry}/imports/staging` 的
//! 直接子文件，子目录不会被回收。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rsp_common::{AppError, ErrorCode};
use rsp_config::{CargoImportConfig, ImportCapacityConfig};
use rsp_infra::entity::job::{self, Entity as JobEntity};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobTask, JobType, JobView};

use crate::chunk_upload::import_progress_reporter;
use crate::import::{ArtifactImportResponse, CargoRepositoryImportService};
use crate::registry::normalize_registry_code;

/// 暂存文件描述：上传时的原始文件名 + 存储根下的相对路径。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StagedCrateFile {
    /// 上传时的原始文件名，用于校验 `{name}-{version}.crate`。
    name: String,
    /// 相对存储根的暂存路径。
    path: String,
}

/// 任务请求体，写入 `job.request_json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CrateImportTaskRequest {
    /// 目标仓库 code。
    registry_code: String,
    /// 已暂存的散装 crate 文件。
    files: Vec<StagedCrateFile>,
}

impl CrateImportTaskRequest {
    /// 暂存文件的相对路径列表，用于失败后清理。
    fn staged_paths(&self) -> Vec<String> {
        self.files.iter().map(|file| file.path.clone()).collect()
    }
}

/// Cargo 散装 crate 批量导入任务服务。
#[derive(Debug, Clone)]
pub struct CargoCrateImportTaskService {
    db: DatabaseConnection,
    storage: LocalStorage,
    import: CargoImportConfig,
    capacity: Option<ImportCapacityConfig>,
    queue: Option<Arc<JobQueue>>,
}

impl CargoCrateImportTaskService {
    /// 创建任务服务；`capacity` 为 `None` 时跳过磁盘余量检查。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        import: CargoImportConfig,
        capacity: Option<ImportCapacityConfig>,
    ) -> Self {
        Self {
            db,
            storage,
            import,
            capacity,
            queue: None,
        }
    }

    /// 绑定任务队列；未绑定时退化为进程内 `tokio::spawn`。
    pub fn with_queue(mut self, queue: Option<Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 创建导入任务并提交后台执行。
    ///
    /// `files` 每项是（原始文件名，已暂存到存储根下的相对路径），
    /// 调用方负责把 multipart 上传落到 `imports/` 下。
    pub async fn create_task(
        &self,
        registry_code: &str,
        files: Vec<(String, String)>,
    ) -> Result<JobView, AppError> {
        let registry_code = normalize_registry_code(registry_code)?;
        if files.is_empty() {
            return Err(AppError::new(ErrorCode::UploadFileEmpty));
        }
        let request = CrateImportTaskRequest {
            registry_code: registry_code.clone(),
            files: files
                .into_iter()
                .map(|(name, path)| StagedCrateFile { name, path })
                .collect(),
        };
        let request_json = serde_json::to_string(&request).map_err(|error| json_error(&error))?;
        let title = format!("Cargo 散装 crate 导入 {registry_code}");
        let job = self
            .lifecycle()
            .create(JobType::CargoCrateImport, &title, Some(&request_json))
            .await?;
        self.enqueue(job.id).await;
        Ok(JobView::from_model(&job))
    }

    /// 查询导入任务，任务不存在或类型不符时报错。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_job(job_id).await?;
        Ok(JobView::from_model(&job))
    }

    /// 执行一次导入任务：任务不是待执行状态时直接返回。
    pub async fn run_task(&self, job_id: i64) {
        let job = match self.require_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 散装 crate 导入任务无法启动");
                return;
            }
        };
        match self.lifecycle().mark_running(job_id, 5).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 散装 crate 导入任务状态更新失败");
                return;
            }
        }
        match self.import_all(&job, job_id).await {
            Ok(response) => {
                let result_json = match serde_json::to_string(&response) {
                    Ok(value) => value,
                    Err(error) => {
                        self.fail(
                            job_id,
                            &job,
                            AppError::with_message(
                                ErrorCode::InternalError,
                                format!("Cargo 散装 crate 导入结果无法序列化：{error}"),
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
                    tracing::warn!(job_id, error = %error, "Cargo 散装 crate 导入任务结果写入失败");
                }
                tracing::info!(
                    job_id,
                    imported = response.imported,
                    skipped = response.skipped,
                    conflicts = response.conflicts,
                    "Cargo 散装 crate 导入任务完成"
                );
            }
            Err(error) => self.fail(job_id, &job, error).await,
        }
    }

    /// 读取请求、解析暂存路径并调用导入服务。
    async fn import_all(
        &self,
        job: &job::Model,
        job_id: i64,
    ) -> Result<ArtifactImportResponse, AppError> {
        let request = read_request(job)?;
        let files = self.resolve_files(&request)?;
        let service = CargoRepositoryImportService::new(
            self.db.clone(),
            self.storage.clone(),
            self.import.clone(),
        )
        .with_capacity(self.capacity.clone())
        .with_progress(Some(import_progress_reporter(self.db.clone(), job_id)));
        service
            .import_crates_from_paths(&request.registry_code, files)
            .await
    }

    /// 把暂存相对路径还原为绝对路径。
    fn resolve_files(
        &self,
        request: &CrateImportTaskRequest,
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

    /// 标记任务失败，并尽力清理尚未消费的暂存文件。
    async fn fail(&self, job_id: i64, job: &job::Model, error: AppError) {
        if let Ok(request) = read_request(job) {
            self.remove_staged(&request.staged_paths()).await;
        }
        let message = safe_message(&error);
        if let Err(failure) = self.lifecycle().mark_failed(job_id, &message, None).await {
            tracing::warn!(job_id, error = %failure, "Cargo 散装 crate 导入任务失败状态写入失败");
        }
        tracing::warn!(job_id, error = %message, "Cargo 散装 crate 导入任务失败");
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
                    tracing::warn!(path, error = %error, "清理散装导入暂存文件失败");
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
            .ok_or_else(|| AppError::new(ErrorCode::CargoCrateImportTaskNotFound))?;
        if job.job_type != JobType::CargoCrateImport.code() {
            return Err(AppError::new(ErrorCode::CargoCrateImportTaskTypeInvalid));
        }
        Ok(job)
    }

    /// 提交到任务队列；队列不可用时退化为进程内后台任务。
    async fn enqueue(&self, job_id: i64) {
        if let Some(queue) = self.queue.as_ref()
            && queue
                .submit(JobTask::new(job_id, JobType::CargoCrateImport))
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
                tracing::error!(%error, job_id, "提交 Cargo 散装 crate 导入后台任务失败");
                let message = "提交 Cargo 散装 crate 导入后台任务失败，请重试";
                if let Err(failure) = self.lifecycle().mark_pending_failed(job_id, message).await {
                    tracing::warn!(job_id, error = %failure, "Cargo 散装 crate 导入任务失败状态写入失败");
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
fn read_request(job: &job::Model) -> Result<CrateImportTaskRequest, AppError> {
    let raw = job.request_json.as_deref().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::InternalError,
            "Cargo 散装 crate 导入任务缺少请求参数",
        )
    })?;
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::InternalError,
            format!("Cargo 散装 crate 导入任务请求无法解析：{error}"),
        )
    })
}

/// 失败原因兜底：错误消息为空时生成可追溯的错误 ID。
fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        format!("Cargo 散装 crate 导入任务失败，错误 ID {}", Uuid::new_v4())
    } else {
        message.to_owned()
    }
}

fn json_error(error: &serde_json::Error) -> AppError {
    AppError::with_message(
        ErrorCode::InternalError,
        format!("Cargo 散装 crate 导入任务请求无法序列化：{error}"),
    )
}

fn map_db_error(error: DbErr) -> AppError {
    AppError::with_message(ErrorCode::InternalError, format!("数据库操作失败：{error}"))
        .with_source(error)
}
