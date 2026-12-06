//! Cargo 仓库异步导出任务：任务创建、后台执行与产物下载。
//!
//! 一次任务可导出多个 registry，
//! 多 registry 时额外生成集合 manifest（`rust-rsp-cargo-repository-set-v1`）。

use std::path::{Path, PathBuf};

use chrono::Utc;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::job::{self, Entity as JobEntity};
use rsp_infra::storage::LocalStorage;
use rsp_platform::job::{JobLifecycle, JobQueue, JobStatus, JobTask, JobType, JobView};

use crate::bundle::{
    CargoRepositoryExportBundleResult, CargoRepositoryExportSelection,
    CargoRepositoryExportService, CargoRepositoryMultiVolumeExportResult, MIN_VOLUME_SIZE_BYTES,
    file_digest, is_valid_version_source, normalize_optional,
};
use crate::registry::{DEFAULT_REGISTRY_CODE, normalize_registry_code};

/// 单个任务允许的 registry 数量上限。
pub const MAX_REGISTRY_COUNT: usize = 50;
/// 多 registry 集合 manifest 的格式标识。
pub const EXPORT_SET_FORMAT: &str = "rust-rsp-cargo-repository-set-v1";
/// 集合 manifest 协议版本。
pub const EXPORT_SET_VERSION: i32 = 1;
/// 产物类型：单 registry zip。
pub const ARTIFACT_KIND_ZIP: i32 = 1;
/// 产物类型：集合 manifest。
pub const ARTIFACT_KIND_MANIFEST: i32 = 2;
/// 集合 manifest 内容类型。
pub const EXPORT_MANIFEST_CONTENT_TYPE: &str = "application/json";

/// 创建 Cargo 仓库导出任务的请求。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCargoExportTaskRequest {
    /// 单个 registry 编码，为空时使用 `hosted`。
    #[serde(default)]
    pub registry_code: Option<String>,
    /// 多个 registry 编码，与 `registryCode` 合并去重。
    #[serde(default)]
    pub registry_codes: Option<Vec<String>>,
    /// crate 名称精确过滤。
    #[serde(default)]
    pub package_name: Option<String>,
    /// crate 版本精确过滤。
    #[serde(default)]
    pub package_version: Option<String>,
    /// crate 来源稳定 code。
    #[serde(default)]
    pub source: Option<i32>,
    /// 是否要求选中文件全部存在，缺省为 true。
    #[serde(default)]
    pub strict: Option<bool>,
    /// 单卷大小上限（字节）。缺省表示不切卷；设置后每个 registry 产出一组卷与清单。
    #[serde(default)]
    pub max_volume_size_bytes: Option<i64>,
}

/// 规整后的导出任务请求，写入 `job.request_json`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedCargoExportRequest {
    /// 首个 registry 编码。
    pub registry_code: String,
    /// 去重后的 registry 列表，非空。
    pub registry_codes: Vec<String>,
    /// crate 名称精确过滤。
    pub package_name: Option<String>,
    /// crate 版本精确过滤。
    pub package_version: Option<String>,
    /// crate 来源稳定 code。
    pub source: Option<i32>,
    /// 是否要求选中文件全部存在。
    pub strict: bool,
    /// 单卷大小上限（字节），缺省表示不切卷。
    #[serde(default)]
    pub max_volume_size_bytes: Option<i64>,
}

/// 导出任务产物描述。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoExportArtifact {
    /// 产物类型 code，1 registry zip，2 集合 manifest。
    pub kind: i32,
    /// 存储根目录下的相对路径。
    pub relative_path: String,
    /// 下载文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 文件 SHA-256。
    pub sha256: Option<String>,
    /// registry 编码，集合 manifest 为空。
    pub registry_code: Option<String>,
}

/// 导出任务结果，写入 `job.result_json`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoExportTaskResult {
    /// 主产物相对路径。
    pub relative_path: Option<String>,
    /// 主产物下载文件名。
    pub file_name: Option<String>,
    /// 全部产物字节数之和。
    pub size_bytes: i64,
    /// 包内 crate 数量。
    pub crate_count: i32,
    /// 宽松模式下跳过的缺失文件数量。
    pub skipped_missing_count: i32,
    /// 导出 registry 编码（首个）。
    pub registry_code: Option<String>,
    /// crate 名称过滤条件。
    pub package_name: Option<String>,
    /// crate 版本过滤条件。
    pub package_version: Option<String>,
    /// 来源 code 过滤条件。
    pub source: Option<i32>,
    /// 是否使用严格模式。
    pub strict: bool,
    /// 本次实际导出的 registry 列表。
    pub registry_codes: Vec<String>,
    /// 集合 manifest 与独立 registry zip 产物。
    pub artifacts: Vec<CargoExportArtifact>,
}

/// 单个 registry 的导出产物：单卷 zip 或多卷卷集。
#[derive(Debug, Clone)]
enum RegistryExport {
    /// 单卷 zip 包。
    Bundle(CargoRepositoryExportBundleResult),
    /// 多卷卷集，主产物是卷清单。
    Volumes(CargoRepositoryMultiVolumeExportResult),
}

impl RegistryExport {
    fn crate_count(&self) -> i32 {
        match self {
            Self::Bundle(bundle) => bundle.crate_count,
            Self::Volumes(result) => result.crate_count,
        }
    }

    fn skipped_missing_count(&self) -> i32 {
        match self {
            Self::Bundle(bundle) => bundle.skipped_missing_count,
            Self::Volumes(result) => result.skipped_missing_count,
        }
    }

    /// 展平为下载产物列表：多卷先列清单，再按卷序列各卷。
    fn artifacts(&self) -> Vec<CargoExportArtifact> {
        match self {
            Self::Bundle(bundle) => vec![CargoExportArtifact {
                kind: ARTIFACT_KIND_ZIP,
                relative_path: bundle.relative_path.clone(),
                file_name: bundle.file_name.clone(),
                size_bytes: bundle.size_bytes,
                sha256: Some(bundle.sha256.clone()),
                registry_code: Some(bundle.registry_code.clone()),
            }],
            Self::Volumes(result) => {
                let mut artifacts = Vec::with_capacity(result.volumes.len() + 1);
                artifacts.push(CargoExportArtifact {
                    kind: ARTIFACT_KIND_MANIFEST,
                    relative_path: result.manifest_relative_path.clone(),
                    file_name: result.manifest_file_name.clone(),
                    size_bytes: result.manifest_size_bytes,
                    sha256: Some(result.manifest_sha256.clone()),
                    registry_code: Some(result.registry_code.clone()),
                });
                for volume in &result.volumes {
                    artifacts.push(CargoExportArtifact {
                        kind: ARTIFACT_KIND_ZIP,
                        relative_path: volume.relative_path.clone(),
                        file_name: volume.file_name.clone(),
                        size_bytes: volume.size_bytes,
                        sha256: Some(volume.sha256.clone()),
                        registry_code: Some(result.registry_code.clone()),
                    });
                }
                artifacts
            }
        }
    }

    /// 失败回滚需要删除的相对路径。
    fn relative_paths(&self) -> Vec<String> {
        self.artifacts()
            .into_iter()
            .map(|artifact| artifact.relative_path)
            .collect()
    }
}

/// 集合 manifest 中的单个 registry 条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryExportSetEntry {
    /// registry 编码。
    pub registry_code: String,
    /// zip 文件名。
    pub file_name: String,
    /// zip 字节数。
    pub size_bytes: i64,
    /// zip SHA-256。
    pub sha256: String,
    /// zip 内 crate 数量。
    pub crate_count: i32,
    /// 宽松模式下跳过的缺失文件数量。
    pub skipped_missing_count: i32,
}

/// 多 registry 集合导出 manifest。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryExportSetManifest {
    /// 固定格式标识 [`EXPORT_SET_FORMAT`]。
    pub format: String,
    /// 协议版本 [`EXPORT_SET_VERSION`]。
    pub version: i32,
    /// 生成时间。
    pub created_at: chrono::DateTime<chrono::FixedOffset>,
    /// crate 名称过滤条件。
    pub package_name: Option<String>,
    /// crate 版本过滤条件。
    pub package_version: Option<String>,
    /// 来源 code 过滤条件。
    pub source: Option<i32>,
    /// 是否使用严格模式。
    pub strict: bool,
    /// registry 产物列表。
    pub repositories: Vec<CargoRepositoryExportSetEntry>,
}

/// 待下载的导出文件。
#[derive(Debug, Clone)]
pub struct ExportFile {
    /// 文件绝对路径。
    pub path: PathBuf,
    /// 下载文件名。
    pub file_name: String,
    /// 强 ETag，已含引号；为空表示不发送。
    pub etag: Option<String>,
}

/// Cargo 仓库异步导出任务服务。
#[derive(Debug, Clone)]
pub struct CargoExportTaskService {
    db: DatabaseConnection,
    storage: LocalStorage,
    export: CargoRepositoryExportService,
    queue: Option<std::sync::Arc<JobQueue>>,
}

impl CargoExportTaskService {
    /// 构造导出任务服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        capacity: std::sync::Arc<rsp_infra::ExportCapacityGuard>,
    ) -> Self {
        Self {
            export: CargoRepositoryExportService::new(db.clone(), storage.clone(), capacity),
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
            rsp_infra::ExportCapacityGuard::from_config(config),
        )
    }

    /// 创建导出任务并提交后台执行。
    pub async fn create_task(
        &self,
        request: Option<CreateCargoExportTaskRequest>,
    ) -> Result<JobView, AppError> {
        let normalized = normalize_request(request)?;
        let title = build_title(&normalized);
        let request_json =
            serde_json::to_string(&normalized).map_err(|error| json_error(&error))?;
        let job = self
            .lifecycle()
            .create(JobType::CargoExport, &title, Some(&request_json))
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
    pub async fn download_task(&self, job_id: i64) -> Result<ExportFile, AppError> {
        let job = self.require_export_job(job_id).await?;
        ensure_success(&job)?;
        let result = read_result(&job)?;
        let relative_path = result
            .relative_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::with_message(
                    ErrorCode::CargoExportResultInvalid,
                    "Cargo 导出任务结果缺少文件路径",
                )
            })?;
        let path = self.resolve_export(relative_path)?;
        let file_name = result
            .file_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        Ok(ExportFile {
            path,
            file_name,
            etag: None,
        })
    }

    /// 下载任务结果中登记的单个产物（registry zip 或集合 manifest）。
    pub async fn download_artifact(
        &self,
        job_id: i64,
        file_name: &str,
    ) -> Result<ExportFile, AppError> {
        let job = self.require_export_job(job_id).await?;
        ensure_success(&job)?;
        let name = file_name.trim();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        let result = read_result(&job)?;
        let artifact = result
            .artifacts
            .iter()
            .find(|artifact| artifact.file_name == name)
            .ok_or_else(|| AppError::new(ErrorCode::CargoExportArtifactNotFound))?;
        let path = self.resolve_export(&artifact.relative_path)?;
        let etag = artifact
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("\"{value}\""));
        Ok(ExportFile {
            path,
            file_name: artifact.file_name.clone(),
            etag,
        })
    }

    /// 执行导出任务，由后台线程调用。
    pub async fn run_export_task(&self, job_id: i64) {
        let job = match self.require_export_job(job_id).await {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 导出任务无法启动");
                return;
            }
        };
        match self.lifecycle().mark_running(job_id, 5).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(job_id, error = %error, "Cargo 导出任务状态更新失败");
                return;
            }
        }
        let mut exported: Vec<RegistryExport> = Vec::new();
        let outcome = self.export_all(&job, &mut exported).await;
        match outcome {
            Ok(result) => {
                let result_json = match serde_json::to_string(&result) {
                    Ok(value) => value,
                    Err(error) => {
                        self.fail(job_id, &exported, json_error(&error)).await;
                        return;
                    }
                };
                if let Err(error) = self
                    .lifecycle()
                    .mark_success(job_id, Some(&result_json))
                    .await
                {
                    tracing::warn!(job_id, error = %error, "Cargo 导出任务结果写入失败");
                }
                tracing::info!(
                    job_id,
                    artifacts = result.artifacts.len(),
                    "Cargo 导出任务完成"
                );
            }
            Err(error) => self.fail(job_id, &exported, error).await,
        }
    }

    async fn export_all(
        &self,
        job: &job::Model,
        exported: &mut Vec<RegistryExport>,
    ) -> Result<CargoExportTaskResult, AppError> {
        let request = read_request(job)?;
        for registry_code in &request.registry_codes {
            let selection = CargoRepositoryExportSelection {
                registry_code: Some(registry_code.clone()),
                package_name: request.package_name.clone(),
                package_version: request.package_version.clone(),
                source: request.source,
                strict: Some(request.strict),
            };
            let exported_item = match request.max_volume_size_bytes {
                Some(limit) => RegistryExport::Volumes(
                    self.export.create_multi_volume(selection, limit).await?,
                ),
                None => RegistryExport::Bundle(self.export.create_bundle(selection).await?),
            };
            exported.push(exported_item);
        }
        self.build_task_result(&request, exported).await
    }

    async fn fail(&self, job_id: i64, exported: &[RegistryExport], error: AppError) {
        // 多 registry 任务中途失败时，先前 registry 已发布的 zip（含多卷的每一卷与清单）
        // 不属于任何成功集合，必须整组回滚。
        for item in exported {
            for relative_path in item.relative_paths() {
                delete_quietly(&self.storage, &relative_path).await;
            }
        }
        let message = safe_message(&error);
        if let Err(failure) = self.lifecycle().mark_failed(job_id, &message, None).await {
            tracing::warn!(job_id, error = %failure, "Cargo 导出任务失败状态写入失败");
        }
        tracing::warn!(job_id, error = %message, "Cargo 导出任务失败");
    }

    async fn build_task_result(
        &self,
        request: &NormalizedCargoExportRequest,
        exported: &[RegistryExport],
    ) -> Result<CargoExportTaskResult, AppError> {
        let mut artifacts: Vec<CargoExportArtifact> = Vec::new();
        let mut primary_relative_path: Option<String> = None;
        let mut primary_file_name: Option<String> = None;
        // 多 registry 且全部为单卷时，额外写一份集合清单作为主产物。
        let needs_set_manifest = exported.len() > 1
            && exported
                .iter()
                .all(|item| matches!(item, RegistryExport::Bundle(_)));
        if needs_set_manifest {
            let bundles: Vec<CargoRepositoryExportBundleResult> = exported
                .iter()
                .filter_map(|item| match item {
                    RegistryExport::Bundle(bundle) => Some(bundle.clone()),
                    RegistryExport::Volumes(_) => None,
                })
                .collect();
            let manifest = self.write_export_set_manifest(request, &bundles).await?;
            primary_relative_path = Some(manifest.relative_path.clone());
            primary_file_name = Some(manifest.file_name.clone());
            artifacts.push(manifest);
        }
        let mut crate_count = 0_i32;
        let mut skipped_missing_count = 0_i32;
        for item in exported {
            crate_count += item.crate_count();
            skipped_missing_count += item.skipped_missing_count();
            for artifact in item.artifacts() {
                if primary_relative_path.is_none() {
                    primary_relative_path = Some(artifact.relative_path.clone());
                    primary_file_name = Some(artifact.file_name.clone());
                }
                artifacts.push(artifact);
            }
        }
        let size_bytes = artifacts.iter().map(|artifact| artifact.size_bytes).sum();
        Ok(CargoExportTaskResult {
            relative_path: primary_relative_path,
            file_name: primary_file_name,
            size_bytes,
            crate_count,
            skipped_missing_count,
            registry_code: Some(request.registry_code.clone()),
            package_name: request.package_name.clone(),
            package_version: request.package_version.clone(),
            source: request.source,
            strict: request.strict,
            registry_codes: request.registry_codes.clone(),
            artifacts,
        })
    }

    async fn write_export_set_manifest(
        &self,
        request: &NormalizedCargoExportRequest,
        bundles: &[CargoRepositoryExportBundleResult],
    ) -> Result<CargoExportArtifact, AppError> {
        let manifest = CargoRepositoryExportSetManifest {
            format: EXPORT_SET_FORMAT.to_owned(),
            version: EXPORT_SET_VERSION,
            created_at: Utc::now().fixed_offset(),
            package_name: request.package_name.clone(),
            package_version: request.package_version.clone(),
            source: request.source,
            strict: request.strict,
            repositories: bundles
                .iter()
                .map(|bundle| CargoRepositoryExportSetEntry {
                    registry_code: bundle.registry_code.clone(),
                    file_name: bundle.file_name.clone(),
                    size_bytes: bundle.size_bytes,
                    sha256: bundle.sha256.clone(),
                    crate_count: bundle.crate_count,
                    skipped_missing_count: bundle.skipped_missing_count,
                })
                .collect(),
        };
        let body = serde_json::to_vec(&manifest).map_err(|error| json_error(&error))?;
        let timestamp = Utc::now().format("%Y%m%d%H%M%S").to_string();
        let file_name = format!(
            "rust-rsp-cargo-repositories-{timestamp}-{}-manifest.json",
            Uuid::new_v4()
        );
        let relative_path = format!("exports/{file_name}");
        let storage = self.storage.clone();
        let written_name = file_name.clone();
        let (size_bytes, sha256) = tokio::task::spawn_blocking(move || {
            write_manifest_file(&storage, &written_name, &body)
        })
        .await
        .map_err(join_error)??;
        Ok(CargoExportArtifact {
            kind: ARTIFACT_KIND_MANIFEST,
            relative_path,
            file_name,
            size_bytes,
            sha256: Some(sha256),
            registry_code: None,
        })
    }

    async fn require_export_job(&self, job_id: i64) -> Result<job::Model, AppError> {
        let job = JobEntity::find_by_id(job_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::CargoExportTaskNotFound))?;
        if job.job_type != JobType::CargoExport.code() {
            return Err(AppError::new(ErrorCode::CargoExportTaskTypeInvalid));
        }
        Ok(job)
    }

    async fn enqueue(&self, job_id: i64) {
        if let Some(queue) = self.queue.as_ref()
            && queue
                .submit(JobTask::new(job_id, JobType::CargoExport))
                .is_ok()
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
                tracing::error!(job_id, "提交 Cargo 导出后台任务失败");
                let message = "提交 Cargo 导出后台任务失败，请重试";
                if let Err(error) = self.lifecycle().mark_pending_failed(job_id, message).await {
                    tracing::warn!(job_id, error = %error, "Cargo 导出任务失败状态写入失败");
                }
            }
        }
    }

    fn resolve_export(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        let path = self
            .storage
            .resolve(Path::new(relative_path))
            .map_err(|_| AppError::new(ErrorCode::CargoExportFileNotFound))?;
        if !path.is_file() {
            return Err(AppError::new(ErrorCode::CargoExportFileNotFound));
        }
        Ok(path)
    }

    fn lifecycle(&self) -> JobLifecycle {
        JobLifecycle::new(self.db.clone())
    }
}

/// 规整导出任务请求。
pub fn normalize_request(
    request: Option<CreateCargoExportTaskRequest>,
) -> Result<NormalizedCargoExportRequest, AppError> {
    let request = request.unwrap_or_default();
    let mut registry_codes: Vec<String> = Vec::new();
    let mut push_registry = |value: &str| -> Result<(), AppError> {
        let normalized = normalize_registry_code(value)?;
        if !registry_codes.iter().any(|code| code == &normalized) {
            registry_codes.push(normalized);
        }
        Ok(())
    };
    if let Some(value) = request.registry_code.as_deref()
        && !value.trim().is_empty()
    {
        ensure_length("registryCode", value, 128)?;
        push_registry(value)?;
    }
    if let Some(values) = request.registry_codes.as_deref() {
        for value in values {
            if value.trim().is_empty() {
                continue;
            }
            ensure_length("registryCodes", value, 128)?;
            push_registry(value)?;
        }
    }
    if registry_codes.is_empty() {
        registry_codes.push(DEFAULT_REGISTRY_CODE.to_owned());
    }
    if registry_codes.len() > MAX_REGISTRY_COUNT {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let package_name = normalize_optional(request.package_name.as_deref());
    if let Some(value) = package_name.as_deref() {
        ensure_length("packageName", value, 256)?;
    }
    let package_version = normalize_optional(request.package_version.as_deref());
    if let Some(value) = package_version.as_deref() {
        ensure_length("packageVersion", value, 128)?;
    }
    if let Some(source) = request.source
        && !is_valid_version_source(source)
    {
        return Err(AppError::new(ErrorCode::CargoExportSourceInvalid));
    }
    let strict = request.strict != Some(false);
    let max_volume_size_bytes = match request.max_volume_size_bytes {
        None => None,
        Some(value) if value <= 0 => {
            return Err(AppError::new(ErrorCode::CargoRepositoryVolumeSizeInvalid));
        }
        Some(value) if value < MIN_VOLUME_SIZE_BYTES => {
            return Err(AppError::new(ErrorCode::CargoRepositoryVolumeSizeTooSmall));
        }
        Some(value) => Some(value),
    };
    let registry_code = registry_codes
        .first()
        .cloned()
        .unwrap_or_else(|| DEFAULT_REGISTRY_CODE.to_owned());
    Ok(NormalizedCargoExportRequest {
        registry_code,
        registry_codes,
        package_name,
        package_version,
        source: request.source,
        strict,
        max_volume_size_bytes,
    })
}

/// 构造任务标题。
pub fn build_title(request: &NormalizedCargoExportRequest) -> String {
    let registries = request.registry_codes.join(",");
    let mut title = format!("Cargo 导出 {registries}");
    if let Some(package_name) = request.package_name.as_deref() {
        title.push(' ');
        title.push_str(package_name);
    }
    if let Some(package_version) = request.package_version.as_deref() {
        title.push(' ');
        title.push_str(package_version);
    }
    title
}

fn ensure_success(job: &job::Model) -> Result<(), AppError> {
    if job.status != JobStatus::Success.code() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportTaskNotReady,
            "Cargo 导出任务尚未完成",
        ));
    }
    Ok(())
}

fn read_request(job: &job::Model) -> Result<NormalizedCargoExportRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::CargoExportRequestInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::CargoExportRequestInvalid))
}

fn read_result(job: &job::Model) -> Result<CargoExportTaskResult, AppError> {
    let raw = job.result_json.as_deref().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoExportResultInvalid,
            "Cargo 导出任务结果无法解析",
        )
    })?;
    serde_json::from_str(raw).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportResultInvalid,
            "Cargo 导出任务结果无法解析",
        )
    })
}

fn write_manifest_file(
    storage: &LocalStorage,
    file_name: &str,
    body: &[u8],
) -> Result<(i64, String), AppError> {
    let export_dir = storage
        .resolve(Path::new("exports"))
        .map_err(|error| io_error(&error.to_string()))?;
    std::fs::create_dir_all(&export_dir).map_err(|error| io_error(&error.to_string()))?;
    let target = export_dir.join(file_name);
    let temp = export_dir.join(format!(".{file_name}.tmp-{}", Uuid::new_v4()));
    if let Err(error) = std::fs::write(&temp, body) {
        let _ = std::fs::remove_file(&temp);
        return Err(io_error(&error.to_string()));
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(io_error(&error.to_string()));
    }
    file_digest(&target)
}

async fn delete_quietly(storage: &LocalStorage, relative_path: &str) {
    if let Err(error) = storage.remove(Path::new(relative_path)) {
        tracing::warn!(path = relative_path, error = %error, "清理 Cargo 导出产物失败");
    }
}

fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        format!("Cargo 导出任务失败，错误 ID {}", Uuid::new_v4())
    } else {
        message.to_owned()
    }
}

fn ensure_length(field: &str, value: &str, max: usize) -> Result<(), AppError> {
    if value.trim().chars().count() > max {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("{field} 最长 {max} 个字符"),
        ));
    }
    Ok(())
}

fn json_error(error: &serde_json::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 导出任务 JSON 序列化失败");
    AppError::new(ErrorCode::CargoExportJsonInvalid)
}

fn io_error(message: &str) -> AppError {
    tracing::error!(message, "Cargo 导出任务文件操作失败");
    AppError::new(ErrorCode::CargoExportDownloadFailed)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "Cargo 导出任务阻塞任务失败");
    AppError::new(ErrorCode::InternalError)
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        registry_code: Option<&str>,
        codes: Option<Vec<&str>>,
    ) -> CreateCargoExportTaskRequest {
        CreateCargoExportTaskRequest {
            registry_code: registry_code.map(str::to_owned),
            registry_codes: codes.map(|values| values.into_iter().map(str::to_owned).collect()),
            ..Default::default()
        }
    }

    #[test]
    fn default_registry_is_hosted() {
        let normalized = normalize_request(None).expect("normalize");
        assert_eq!(normalized.registry_codes, vec!["hosted".to_owned()]);
        assert_eq!(normalized.registry_code, "hosted");
        assert!(normalized.strict);
    }

    #[test]
    fn registries_are_deduplicated_in_order() {
        let normalized = normalize_request(Some(request(
            Some("Hosted"),
            Some(vec!["team-a", "hosted"]),
        )))
        .expect("normalize");
        assert_eq!(
            normalized.registry_codes,
            vec!["hosted".to_owned(), "team-a".to_owned()]
        );
        assert_eq!(normalized.registry_code, "hosted");
    }

    #[test]
    fn registry_limit_is_enforced() {
        let codes: Vec<String> = (0..51).map(|index| format!("reg-{index}")).collect();
        let mut value = request(None, None);
        value.registry_codes = Some(codes);
        let error = normalize_request(Some(value)).expect_err("limit");
        assert_eq!(error.code(), ErrorCode::CargoExportRegistryLimitExceeded);
    }

    #[test]
    fn invalid_source_is_rejected() {
        let mut value = request(None, None);
        value.source = Some(9);
        let error = normalize_request(Some(value)).expect_err("source");
        assert_eq!(error.code(), ErrorCode::CargoExportSourceInvalid);
    }

    #[test]
    fn strict_defaults_to_true_and_can_be_disabled() {
        let mut value = request(None, None);
        value.strict = Some(false);
        assert!(!normalize_request(Some(value)).expect("normalize").strict);
    }

    #[test]
    fn volume_size_is_validated() {
        let mut value = request(None, None);
        value.max_volume_size_bytes = Some(0);
        let error = normalize_request(Some(value)).expect_err("zero");
        assert_eq!(error.code(), ErrorCode::CargoRepositoryVolumeSizeInvalid);

        let mut value = request(None, None);
        value.max_volume_size_bytes = Some(MIN_VOLUME_SIZE_BYTES - 1);
        let error = normalize_request(Some(value)).expect_err("too small");
        assert_eq!(error.code(), ErrorCode::CargoRepositoryVolumeSizeTooSmall);

        let mut value = request(None, None);
        value.max_volume_size_bytes = Some(MIN_VOLUME_SIZE_BYTES);
        let normalized = normalize_request(Some(value)).expect("normalize");
        assert_eq!(
            normalized.max_volume_size_bytes,
            Some(MIN_VOLUME_SIZE_BYTES)
        );
    }

    #[test]
    fn title_lists_registries_and_filters() {
        let mut value = request(Some("hosted"), Some(vec!["team-a"]));
        value.package_name = Some("serde".to_owned());
        value.package_version = Some("1.0.0".to_owned());
        let normalized = normalize_request(Some(value)).expect("normalize");
        assert_eq!(
            build_title(&normalized),
            "Cargo 导出 hosted,team-a serde 1.0.0"
        );
    }
}
