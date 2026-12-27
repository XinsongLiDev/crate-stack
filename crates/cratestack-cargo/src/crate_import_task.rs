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
//!
//! 状态迁移、队列投递与失败清理由 [`cratestack_platform::job::task`] 的通用骨架完成，
//! 本模块只描述任务身份与导入业务体。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{CargoImportConfig, ImportCapacityConfig};
use cratestack_infra::entity::job;
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::job::task::{self, JobTaskHandler, TaskFuture};
use cratestack_platform::job::{JobQueue, JobType, JobView};

use crate::chunk_upload::import_progress_reporter;
use crate::import::{ArtifactImportResponse, CargoRepositoryImportService};
use crate::registry::normalize_registry_code;

/// 日志与提示语里的任务名称。
const TASK_LABEL: &str = "Cargo 散装 crate 导入";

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
            return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let request = CrateImportTaskRequest {
            registry_code: registry_code.clone(),
            files: files
                .into_iter()
                .map(|(name, path)| StagedCrateFile { name, path })
                .collect(),
        };
        let request_json = task::serialize_request(&request, TASK_LABEL)?;
        let title = format!("{TASK_LABEL} {registry_code}");
        task::create_task(self, &title, &request_json).await
    }

    /// 查询导入任务，任务不存在或类型不符时报错。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        task::task_view(self, job_id).await
    }

    /// 执行一次导入任务：任务不是待执行状态时直接返回。
    pub async fn run_task(&self, job_id: i64) -> Result<(), AppError> {
        task::run_task(self, job_id).await
    }

    /// 读取请求、解析暂存路径并调用导入服务。
    async fn import_all(
        &self,
        job: &job::Model,
        job_id: i64,
    ) -> Result<ArtifactImportResponse, AppError> {
        let request: CrateImportTaskRequest = task::parse_request(job, TASK_LABEL)?;
        let files = self.resolve_files(&request).await?;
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
    async fn resolve_files(
        &self,
        request: &CrateImportTaskRequest,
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
}

impl JobTaskHandler for CargoCrateImportTaskService {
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
        JobType::CargoCrateImport
    }

    fn task_label(&self) -> &'static str {
        TASK_LABEL
    }

    fn fallback_message(&self) -> &'static str {
        "Cargo 散装 crate 导入任务失败"
    }

    fn not_found_error(&self) -> ErrorCode {
        ErrorCode::ArtifactFileNotFound
    }

    fn type_invalid_error(&self) -> ErrorCode {
        ErrorCode::CargoExportFileNameInvalid
    }

    fn staged_paths(&self, job: &job::Model) -> Vec<String> {
        task::parse_request::<CrateImportTaskRequest>(job, TASK_LABEL)
            .map(|request| request.staged_paths())
            .unwrap_or_default()
    }

    fn execute<'a>(&'a self, job: &'a job::Model) -> TaskFuture<'a> {
        Box::pin(async move {
            let response = self.import_all(job, job.id).await?;
            tracing::info!(
                job_id = job.id,
                imported = response.imported,
                skipped = response.skipped,
                conflicts = response.conflicts,
                "Cargo 散装 crate 导入任务完成"
            );
            task::serialize_result(&response, TASK_LABEL)
        })
    }
}
