//! rustup 仓库异步导出任务：任务创建、后台导出与产物下载。
//!
//! 任务请求写入 `job.request_json`，
//! 后台执行导出并把产物清单写入 `job.result_json`；支持单卷 tar 与多卷 tar + manifest。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::job::{self, Entity as JobEntity};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

use crate::bundle::exporter::RustupRepositoryExportService;
use crate::bundle::planner::RustupRepositoryExportPlanner;
use crate::bundle::{
    EXPORT_ARTIFACT_ARCHIVE, EXPORT_ARTIFACT_MANIFEST, EXPORT_ARTIFACT_VOLUME, EXPORT_MODE_ALL,
    EXPORT_MODE_VERSIONS, MIN_VOLUME_SIZE_BYTES, RustupRepositoryExportResult,
    RustupRepositoryExportSelection, RustupRepositoryMultiVolumeExportResponse,
    RustupVersionChainSelection, RustupVersionChainSelector, normalize_archive_formats,
    resolve_export_mode,
};

/// 导出任务产物下载文件名最大长度。
const MAX_FILE_NAME_LENGTH: usize = 255;

/// 创建 rustup 导出任务的请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CreateRustupExportTaskRequest {
    /// 选择模式 code，缺省为全部。
    pub mode: Option<i32>,
    /// 精确版本列表。
    pub versions: Vec<String>,
    /// 版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
    /// 是否仅导出已下载文件，缺省为 true。
    pub downloaded_only: Option<bool>,
    /// 是否包含发布目录，缺省为 true。
    pub include_release_catalog: Option<bool>,
    /// 是否包含 channel 指针，缺省为 true。
    pub include_channel_pointers: Option<bool>,
    /// 多卷单卷字节上限，缺省表示导出单卷。
    pub max_volume_size_bytes: Option<i64>,
    /// 制品压缩格式白名单，空表示只导 `xz`。
    pub archive_formats: Vec<String>,
}

/// 规整后的导出任务请求，写入 `job.request_json`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRustupExportRequest {
    /// 选择模式 code。
    pub mode: i32,
    /// 规整后的版本列表。
    pub versions: Vec<String>,
    /// 规整后的版本链选择。
    pub version_selections: Vec<RustupVersionChainSelection>,
    /// 是否仅导出已下载文件。
    pub downloaded_only: bool,
    /// 是否包含发布目录。
    pub include_release_catalog: bool,
    /// 是否包含 channel 指针。
    pub include_channel_pointers: bool,
    /// 多卷单卷字节上限。
    pub max_volume_size_bytes: Option<i64>,
    /// 规整后的压缩格式白名单。
    pub archive_formats: Vec<String>,
}

/// 导出产物描述。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupExportArtifact {
    /// 产物类型 code：1 单卷、2 多卷清单、3 分卷。
    pub kind: i32,
    /// 存储相对路径。
    pub relative_path: String,
    /// 下载文件名。
    pub file_name: String,
    /// 字节数。
    pub size_bytes: i64,
    /// SHA-256。
    pub sha256: Option<String>,
}

/// 导出任务结果，写入 `job.result_json`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupExportTaskResult {
    /// 主产物存储相对路径。
    pub relative_path: String,
    /// 主产物下载文件名。
    pub file_name: String,
    /// 全部产物总字节数。
    pub size_bytes: i64,
    /// 顶层产物 SHA-256。
    pub sha256: Option<String>,
    /// 快照数。
    pub snapshot_count: i64,
    /// 快照版本列表。
    pub versions: Vec<String>,
    /// 是否仅导出已下载文件。
    pub downloaded_only: bool,
    /// 选择模式 code。
    pub mode: i32,
    /// 是否包含发布目录。
    pub include_release_catalog: bool,
    /// 是否包含 channel 指针。
    pub include_channel_pointers: bool,
    /// 多卷单卷字节上限。
    pub max_volume_size_bytes: Option<i64>,
    /// 产物列表。
    pub artifacts: Vec<RustupExportArtifact>,
}

/// 待下载的导出文件。
#[derive(Debug, Clone)]
pub struct RustupExportFile {
    /// 文件绝对路径。
    pub path: PathBuf,
    /// 下载文件名。
    pub file_name: String,
    /// 强 ETag，已含引号；为空表示不发送。
    pub etag: Option<String>,
}

/// rustup 仓库异步导出任务服务。
#[derive(Debug, Clone)]
pub struct RustupExportTaskService {
    db: DatabaseConnection,
    storage: LocalStorage,
    export: RustupRepositoryExportService,
    queue: Option<std::sync::Arc<JobQueue>>,
}

impl RustupExportTaskService {
    /// 构造导出任务服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        config: &rsp_config::Config,
        capacity: std::sync::Arc<rsp_infra::ExportCapacityGuard>,
    ) -> Self {
        let planner =
            RustupRepositoryExportPlanner::new(db.clone(), storage.clone()).with_config(config);
        Self {
            export: RustupRepositoryExportService::new(planner, storage.clone(), capacity),
            db,
            storage,
            queue: None,
        }
    }

    /// 注入任务队列；未注入时回退为直接 spawn。
    pub fn with_queue(mut self, queue: Option<std::sync::Arc<JobQueue>>) -> Self {
        self.queue = queue;
        self
    }

    /// 依据全局配置构造导出任务服务。
    pub fn from_config(
        db: DatabaseConnection,
        storage: LocalStorage,
        config: &rsp_config::Config,
    ) -> Self {
        Self::new(
            db,
            storage,
            config,
            rsp_infra::ExportCapacityGuard::from_config(config),
        )
    }

    /// 创建导出任务并提交后台执行。
    pub async fn create_task(
        &self,
        request: Option<CreateRustupExportTaskRequest>,
    ) -> Result<JobView, AppError> {
        let normalized = normalize_request(request)?;
        let title = build_title(&normalized);
        let request_json =
            serde_json::to_string(&normalized).map_err(|error| json_error(&error))?;
        let job = self
            .lifecycle()
            .create(JobType::Export, &title, Some(&request_json))
            .await?;
        self.enqueue(job.id).await;
        Ok(JobView::from_model(&job))
    }

    /// 查询导出任务，任务不存在或类型不符时报错。
    pub async fn get_task(&self, job_id: i64) -> Result<JobView, AppError> {
        let job = self.require_export_job(job_id).await?;
        Ok(JobView::from_model(&job))
    }

    /// 下载已完成任务的主产物。
    pub async fn download_task(&self, job_id: i64) -> Result<RustupExportFile, AppError> {
        let job = self.require_export_job(job_id).await?;
        ensure_success(&job)?;
        let result = read_result(&job)?;
        let relative_path = result.relative_path.trim();
        if relative_path.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::RustupExportResultInvalid,
                "rustup 导出任务结果缺少文件路径",
            ));
        }
        let path = self.resolve_export(relative_path)?;
        let file_name = if result.file_name.trim().is_empty() {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            result.file_name.clone()
        };
        Ok(RustupExportFile {
            path,
            file_name,
            etag: None,
        })
    }

    /// 下载任务结果中登记的单个产物。
    pub async fn download_artifact(
        &self,
        job_id: i64,
        file_name: &str,
    ) -> Result<RustupExportFile, AppError> {
        let job = self.require_export_job(job_id).await?;
        ensure_success(&job)?;
        let name = file_name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_FILE_NAME_LENGTH
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
        {
            return Err(AppError::new(ErrorCode::RustupExportFileNameInvalid));
        }
        let result = read_result(&job)?;
        let artifact = result
            .artifacts
            .iter()
            .find(|artifact| artifact.file_name == name)
            .ok_or_else(|| AppError::new(ErrorCode::RustupExportArtifactNotFound))?;
        let path = self.resolve_export(&artifact.relative_path)?;
        let etag = artifact
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("\"{value}\""));
        Ok(RustupExportFile {
            path,
            file_name: artifact.file_name.clone(),
            etag,
        })
    }

    /// 执行导出任务，由后台任务调用。
    pub async fn run_export_task(&self, job_id: i64) {
        let job = match self.require_export_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "rustup 导出任务无法启动");
                return;
            }
        };
        match self.lifecycle().mark_running(job_id, 5).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "rustup 导出任务状态更新失败");
                return;
            }
        }
        let outcome = self.export_task(&job, job_id).await;
        match outcome {
            Ok(result) => {
                let result_json = match serde_json::to_string(&result) {
                    Ok(value) => value,
                    Err(error) => {
                        self.fail(job_id, &json_error(&error)).await;
                        return;
                    }
                };
                if let Err(error) = self
                    .lifecycle()
                    .mark_success(job_id, Some(&result_json))
                    .await
                {
                    tracing::warn!(job_id, error = %error, "rustup 导出任务结果写入失败");
                }
                tracing::info!(
                    job_id,
                    artifacts = result.artifacts.len(),
                    "rustup 导出任务完成"
                );
            }
            Err(error) => self.fail(job_id, &error).await,
        }
    }

    async fn export_task(
        &self,
        job: &job::Model,
        job_id: i64,
    ) -> Result<RustupExportTaskResult, AppError> {
        let request = read_request(job)?;
        let selection = RustupRepositoryExportSelection {
            mode: Some(request.mode),
            versions: request.versions.clone(),
            version_selections: request.version_selections.clone(),
            downloaded_only: Some(request.downloaded_only),
            include_release_catalog: Some(request.include_release_catalog),
            include_channel_pointers: Some(request.include_channel_pointers),
            archive_formats: request.archive_formats.clone(),
        };
        // 进度上报改为有界通道：导出进度最多约 100 次上报，容量 128 足够；
        // 队列满时丢弃过期采样（try_send），避免后台任务异常时无论界堆积。
        let (sender, mut receiver) = tokio::sync::mpsc::channel::<(i64, i64)>(128);
        let lifecycle = self.lifecycle();
        let progress_task = tokio::spawn(async move {
            let last = AtomicI32::new(5);
            while let Some((completed, total)) = receiver.recv().await {
                let progress = if total <= 0 {
                    5
                } else {
                    let ratio = (completed as f64) * 90.0 / (total as f64);
                    5 + ratio.min(90.0) as i32
                };
                if progress >= last.load(Ordering::Relaxed) + 2 {
                    last.store(progress, Ordering::Relaxed);
                    if let Err(error) = lifecycle.update_progress(job_id, progress).await {
                        tracing::warn!(job_id, error = %error, "rustup 导出任务进度更新失败");
                    }
                }
            }
        });
        let progress = move |completed: i64, total: i64| {
            // 进度采样允许丢失：消费者只在 +2 步进时写库，旧采样无意义。
            let _ = sender.try_send((completed, total));
        };
        let outcome = match request.max_volume_size_bytes {
            Some(max_volume_size_bytes) => self
                .export
                .export_multi_volume_with_progress(
                    Some(&selection),
                    max_volume_size_bytes,
                    progress,
                )
                .await
                .map(ExportOutcome::Multi),
            None => self
                .export
                .export_single_with_progress(Some(&selection), progress)
                .await
                .map(ExportOutcome::Single),
        };
        progress_task.abort();
        let outcome = outcome?;
        Ok(build_task_result(&request, outcome))
    }

    async fn fail(&self, job_id: i64, error: &AppError) {
        let message = safe_message(error);
        if let Err(error) = self.lifecycle().mark_failed(job_id, &message, None).await {
            tracing::warn!(job_id, error = %error, "rustup 导出任务失败状态写入失败");
        }
    }

    async fn require_export_job(&self, job_id: i64) -> Result<job::Model, AppError> {
        let job = JobEntity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::RustupExportTaskNotFound))?;
        if job.job_type != JobType::Export.code() {
            return Err(AppError::new(ErrorCode::RustupExportTaskTypeInvalid));
        }
        Ok(job)
    }

    async fn enqueue(&self, job_id: i64) {
        if let Some(queue) = self.queue.as_ref()
            && queue.submit(JobTask::new(job_id, JobType::Export)).is_ok()
        {
            return;
        }
        let service = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn(async move {
                    service.run_export_task(job_id).await;
                });
            }
            Err(_) => {
                tracing::error!(job_id, "提交 rustup 导出后台任务失败");
                let message = "提交 rustup 导出后台任务失败，请重试";
                if let Err(error) = self.lifecycle().mark_pending_failed(job_id, message).await {
                    tracing::warn!(job_id, error = %error, "rustup 导出任务失败状态写入失败");
                }
            }
        }
    }

    fn resolve_export(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        let path = self
            .storage
            .resolve(Path::new(relative_path))
            .map_err(|_| AppError::new(ErrorCode::RustupExportFileNotFound))?;
        if !path.is_file() {
            return Err(AppError::new(ErrorCode::RustupExportFileNotFound));
        }
        Ok(path)
    }

    fn lifecycle(&self) -> JobLifecycle {
        JobLifecycle::new(self.db.clone())
    }
}

/// 导出结果形态。
enum ExportOutcome {
    /// 单卷 tar。
    Single(RustupRepositoryExportResult),
    /// 多卷 tar + manifest。
    Multi(RustupRepositoryMultiVolumeExportResponse),
}

/// 规整导出任务请求。
pub fn normalize_request(
    request: Option<CreateRustupExportTaskRequest>,
) -> Result<NormalizedRustupExportRequest, AppError> {
    let request = request.unwrap_or_default();
    let mode = resolve_export_mode(request.mode)?;
    let selector = RustupVersionChainSelector::of(&request.version_selections)?;
    let versions = normalize_versions(&request.versions)?;
    if mode == EXPORT_MODE_VERSIONS && versions.is_empty() && !selector.has_selections() {
        return Err(AppError::with_message(
            ErrorCode::RustupExportVersionsEmpty,
            "指定版本导出必须选择至少一个版本",
        ));
    }
    if let Some(max_volume_size_bytes) = request.max_volume_size_bytes {
        if max_volume_size_bytes <= 0 {
            return Err(AppError::with_message(
                ErrorCode::RustupExportVolumeSizeInvalid,
                "单卷大小必须大于 0",
            ));
        }
        if max_volume_size_bytes < MIN_VOLUME_SIZE_BYTES {
            return Err(AppError::new(ErrorCode::RustupExportVolumeSizeTooSmall));
        }
    }
    Ok(NormalizedRustupExportRequest {
        mode,
        versions,
        version_selections: selector.normalized_selections(),
        downloaded_only: request.downloaded_only != Some(false),
        include_release_catalog: request.include_release_catalog != Some(false),
        include_channel_pointers: request.include_channel_pointers != Some(false),
        max_volume_size_bytes: request.max_volume_size_bytes,
        archive_formats: normalize_archive_formats(&request.archive_formats)?,
    })
}

/// 构造任务标题。
pub fn build_title(request: &NormalizedRustupExportRequest) -> String {
    match request.mode {
        EXPORT_MODE_ALL => "rustup 导出 全部版本".to_owned(),
        EXPORT_MODE_VERSIONS => {
            let mut versions: Vec<String> = request
                .version_selections
                .iter()
                .map(|selection| selection.version.clone())
                .collect();
            if versions.is_empty() {
                versions = request.versions.clone();
            }
            format!("rustup 导出 {}", versions.join(","))
        }
        _ => "rustup 导出 channel 指针版本".to_owned(),
    }
}

fn normalize_versions(values: &[String]) -> Result<Vec<String>, AppError> {
    let mut versions: Vec<String> = Vec::new();
    for value in values {
        let normalized = value.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            continue;
        }
        let valid = normalized
            .chars()
            .all(|item| item.is_ascii_alphanumeric() || matches!(item, '.' | '_' | '+' | '-'));
        if !valid {
            return Err(AppError::with_message(
                ErrorCode::RustupExportVersionInvalid,
                format!("rustup 版本号不合法: {value}"),
            ));
        }
        if !versions.iter().any(|item| item == &normalized) {
            versions.push(normalized);
        }
    }
    Ok(versions)
}

fn build_task_result(
    request: &NormalizedRustupExportRequest,
    outcome: ExportOutcome,
) -> RustupExportTaskResult {
    match outcome {
        ExportOutcome::Single(result) => {
            let artifacts = build_artifacts(&result);
            let primary = artifacts.first().cloned().unwrap_or_default();
            RustupExportTaskResult {
                relative_path: primary.relative_path.clone(),
                file_name: primary.file_name.clone(),
                size_bytes: result.total_size_bytes,
                sha256: result.archive_sha256.clone(),
                snapshot_count: result.snapshot_count,
                versions: result.versions.clone(),
                downloaded_only: request.downloaded_only,
                mode: request.mode,
                include_release_catalog: request.include_release_catalog,
                include_channel_pointers: request.include_channel_pointers,
                max_volume_size_bytes: request.max_volume_size_bytes,
                artifacts,
            }
        }
        ExportOutcome::Multi(response) => {
            let artifacts = build_multi_artifacts(&response);
            let primary = artifacts.first().cloned().unwrap_or_default();
            RustupExportTaskResult {
                relative_path: primary.relative_path.clone(),
                file_name: primary.file_name.clone(),
                size_bytes: response.total_size_bytes,
                sha256: primary.sha256.clone(),
                snapshot_count: response.snapshot_count,
                versions: response.versions.clone(),
                downloaded_only: request.downloaded_only,
                mode: request.mode,
                include_release_catalog: request.include_release_catalog,
                include_channel_pointers: request.include_channel_pointers,
                max_volume_size_bytes: request.max_volume_size_bytes,
                artifacts,
            }
        }
    }
}

fn build_artifacts(result: &RustupRepositoryExportResult) -> Vec<RustupExportArtifact> {
    let Some(archive_path) = result.archive_path.as_deref() else {
        return Vec::new();
    };
    vec![RustupExportArtifact {
        kind: EXPORT_ARTIFACT_ARCHIVE,
        relative_path: export_relative_path(archive_path),
        file_name: file_name_of(archive_path),
        size_bytes: result.total_size_bytes,
        sha256: result.archive_sha256.clone(),
    }]
}

fn build_multi_artifacts(
    response: &RustupRepositoryMultiVolumeExportResponse,
) -> Vec<RustupExportArtifact> {
    let mut artifacts: Vec<RustupExportArtifact> = Vec::new();
    if !response.manifest_relative_path.trim().is_empty() {
        artifacts.push(RustupExportArtifact {
            kind: EXPORT_ARTIFACT_MANIFEST,
            relative_path: export_relative_path(&response.manifest_relative_path),
            file_name: response.manifest_file_name.clone(),
            size_bytes: 0,
            sha256: None,
        });
    }
    for (index, path) in response.volume_relative_paths.iter().enumerate() {
        let file_name = response
            .volume_file_names
            .get(index)
            .cloned()
            .unwrap_or_else(|| file_name_of(path));
        artifacts.push(RustupExportArtifact {
            kind: EXPORT_ARTIFACT_VOLUME,
            relative_path: export_relative_path(path),
            file_name,
            size_bytes: 0,
            sha256: None,
        });
    }
    artifacts
}

fn export_relative_path(path: &str) -> String {
    format!("exports/{}", file_name_of(path))
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn ensure_success(job: &job::Model) -> Result<(), AppError> {
    if job.status != JobStatus::Success.code() {
        return Err(AppError::with_message(
            ErrorCode::RustupExportTaskNotReady,
            "rustup 导出任务尚未完成",
        ));
    }
    Ok(())
}

fn read_request(job: &job::Model) -> Result<NormalizedRustupExportRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::RustupExportRequestInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::RustupExportRequestInvalid))
}

fn read_result(job: &job::Model) -> Result<RustupExportTaskResult, AppError> {
    let raw = job.result_json.as_deref().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::RustupExportResultInvalid,
            "rustup 导出任务结果无法解析",
        )
    })?;
    serde_json::from_str(raw).map_err(|_| {
        AppError::with_message(
            ErrorCode::RustupExportResultInvalid,
            "rustup 导出任务结果无法解析",
        )
    })
}

fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        format!("rustup 导出任务失败，错误 ID {}", Uuid::new_v4())
    } else {
        message.to_owned()
    }
}

fn json_error(error: &serde_json::Error) -> AppError {
    tracing::error!(%error, "rustup 导出任务 JSON 序列化失败");
    AppError::new(ErrorCode::RustupExportJsonInvalid)
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(%error, "rustup 导出任务数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_versions_mode_without_selection() {
        let error = normalize_request(Some(CreateRustupExportTaskRequest {
            mode: Some(EXPORT_MODE_VERSIONS),
            ..Default::default()
        }))
        .expect_err("缺少版本应报错");
        assert_eq!(error.code(), ErrorCode::RustupExportVersionsEmpty);
    }

    #[test]
    fn normalize_defaults_flags_to_true() {
        let normalized = normalize_request(None).expect("默认请求应可规整");
        assert_eq!(normalized.mode, EXPORT_MODE_ALL);
        assert!(normalized.downloaded_only);
        assert!(normalized.include_release_catalog);
        assert!(normalized.include_channel_pointers);
        assert_eq!(normalized.max_volume_size_bytes, None);
    }

    #[test]
    fn normalize_rejects_small_volume_size() {
        let error = normalize_request(Some(CreateRustupExportTaskRequest {
            max_volume_size_bytes: Some(MIN_VOLUME_SIZE_BYTES - 1),
            ..Default::default()
        }))
        .expect_err("过小的单卷上限应报错");
        assert_eq!(error.code(), ErrorCode::RustupExportVolumeSizeTooSmall);
    }

    #[test]
    fn build_title_prefers_chain_versions() {
        let normalized = normalize_request(Some(CreateRustupExportTaskRequest {
            mode: Some(EXPORT_MODE_VERSIONS),
            versions: vec!["1.75.0".to_owned()],
            version_selections: vec![RustupVersionChainSelection {
                version: "1.76.0".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        }))
        .expect("请求应可规整");
        assert_eq!(build_title(&normalized), "rustup 导出 1.76.0");
    }

    #[test]
    fn export_relative_path_keeps_only_file_name() {
        assert_eq!(
            export_relative_path("exports/rust-rsp-rustup-repository-v2-a.tar"),
            "exports/rust-rsp-rustup-repository-v2-a.tar"
        );
    }
}
