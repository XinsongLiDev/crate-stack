//! 本地扫描的路径解析、文件识别与错误映射等辅助过程。

use super::*;

pub(super) fn storage_root_path(storage: &LocalStorage) -> Result<PathBuf, AppError> {
    std::path::absolute(storage.root()).map_err(io_error)
}

/// 解析扫描根目录。
pub(super) fn resolve_scan_root(
    request: &LocalScanRequest,
    default_root: &Path,
) -> Result<PathBuf, AppError> {
    match request.root_path.as_deref() {
        Some(value) if !value.trim().is_empty() => {
            std::path::absolute(Path::new(value.trim())).map_err(io_error)
        }
        _ => std::path::absolute(default_root).map_err(io_error),
    }
}

/// 创建收件箱目录结构。
pub(super) fn create_inbox_directories(root: &Path) -> Result<(), AppError> {
    for child in [
        CARGO_CRATES_DIR,
        CARGO_BUNDLES_DIR,
        RUSTUP_FILES_DIR,
        RUSTUP_SNAPSHOTS_DIR,
        PROCESSED_DIR,
        FAILED_DIR,
    ] {
        std::fs::create_dir_all(root.join(child)).map_err(io_error)?;
    }
    Ok(())
}

/// 统计目录下 .crate 文件数量。
pub(super) fn count_crate_files(root: &Path) -> i64 {
    let mut files = Vec::new();
    collect_crate_files(root, &mut files);
    files.len() as i64
}

/// 递归收集 .crate 文件。
pub(super) fn collect_crate_files(root: &Path, out: &mut Vec<PathBuf>) {
    let mut files = Vec::new();
    collect_files(root, &mut files);
    out.extend(
        files
            .into_iter()
            .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("crate")),
    );
}

/// 校验路径位于根目录内。
pub(super) fn ensure_under_root(root: &Path, path: &Path) -> Result<(), AppError> {
    let root = std::path::absolute(root).map_err(io_error)?;
    let target = std::path::absolute(path).map_err(io_error)?;
    if target.starts_with(&root) {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::LocalScanPathEscape))
    }
}

/// 生成相对根目录的文本路径。
pub(super) fn relative_text(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(value) => to_slash_path(value),
        Err(_) => to_slash_path(path),
    }
}

/// 把路径转换为斜杠分隔文本。
pub(super) fn to_slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 文件修改时间毫秒。
pub(super) fn modified_millis(path: &Path) -> Option<i64> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(duration.as_millis() as i64)
}

/// 文件字节数。
pub(super) fn file_size(path: &Path) -> i64 {
    std::fs::metadata(path)
        .map(|value| value.len() as i64)
        .unwrap_or(0)
}

/// 计算文件 SHA-256。
pub(super) fn file_digest(path: &Path) -> Result<String, AppError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_BUFFER_SIZE];
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 规整单次扫描文件数上限。
pub(super) fn normalize_max_files(value: i64) -> i64 {
    if value < 0 {
        -1
    } else if value == 0 {
        DEFAULT_MAX_FILES_PER_RUN
    } else {
        value
    }
}

/// 生成 ISO-8601 时长文本。
pub(super) fn iso_duration(millis: u64) -> String {
    let seconds = millis / 1000;
    let remainder = millis % 1000;
    if remainder == 0 {
        format!("PT{seconds}S")
    } else {
        format!("PT{seconds}.{remainder:03}S")
    }
}

/// 规整任务请求。
pub(super) fn normalize_task_request(
    request: Option<CreateLocalScanTaskRequest>,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let request = request.ok_or_else(|| {
        AppError::with_message(
            ErrorCode::LocalScanTaskRequestInvalid,
            "本地扫描任务请求不能为空",
        )
    })?;
    let root_path = request.root_path.as_deref().and_then(|value| {
        let trimmed = value.trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    });
    Ok(CreateLocalScanTaskRequest {
        scan_type: request.scan_type,
        root_path,
        dry_run: Some(request.dry_run()),
    })
}

/// 构造任务标题。
pub(super) fn build_task_title(scan_type: LocalScanType, dry_run: bool) -> String {
    if dry_run {
        format!("{}（预检）", scan_type.action())
    } else {
        scan_type.action().to_owned()
    }
}

/// 读取任务请求。
pub(super) fn read_task_request(
    job: &rsp_infra::entity::job::Model,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::LocalScanTaskRequestInvalid))
}

/// 校验任务类型属于本地扫描。
pub(super) fn require_local_scan_job(job: &rsp_infra::entity::job::Model) -> Result<(), AppError> {
    match JobType::from_code(job.job_type) {
        Ok(JobType::LocalImportScan | JobType::MetadataRebuild | JobType::StorageReconcile) => {
            Ok(())
        }
        _ => Err(AppError::new(ErrorCode::LocalScanTaskTypeInvalid)),
    }
}

/// 查询已存在的 crate 版本。
pub(super) async fn find_crate_version(
    db: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    crate_version: &str,
) -> Result<Option<crate_version::Model>, AppError> {
    let exact = VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::CrateVersion.eq(crate_version))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if exact.is_some() {
        return Ok(exact);
    }
    let Ok(key) = uniqueness_key(crate_version) else {
        return Ok(None);
    };
    VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .filter(VersionColumn::SemverKey.eq(key))
        .one(db)
        .await
        .map_err(map_db_error)
}

/// 本地文件索引：按 SHA-256 与文件名建立倒排，避免逐条记录重复扫描全盘。
#[derive(Debug, Default)]
pub(super) struct LocalFileIndex {
    by_sha256: HashMap<String, PathBuf>,
    by_file_name: HashMap<String, Vec<PathBuf>>,
}

impl LocalFileIndex {
    /// 由 `sha256 -> 路径` 映射反建文件名索引。
    pub(super) fn from_digests(digests: HashMap<String, PathBuf>) -> Self {
        let mut by_file_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for file in digests.values() {
            if let Some(name) = file.file_name().and_then(|value| value.to_str()) {
                by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(file.clone());
            }
        }
        Self {
            by_sha256: digests,
            by_file_name,
        }
    }

    /// 按摘要查找文件。
    pub(super) fn find_by_sha256(&self, sha256: &str) -> Option<&PathBuf> {
        let value = sha256.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        self.by_sha256.get(&value)
    }

    /// 按文件名查找候选文件。
    pub(super) fn find_by_file_name(&self, file_name: &str) -> &[PathBuf] {
        self.by_file_name
            .get(file_name)
            .map(|value| value.as_slice())
            .unwrap_or(&[])
    }

    /// 仅在文件名唯一时返回该文件。
    pub(super) fn find_unique_by_file_name(
        &self,
        file_name: &str,
        storage_root: &Path,
    ) -> Option<&PathBuf> {
        let mut candidates = self
            .find_by_file_name(file_name)
            .iter()
            .filter(|file| file.starts_with(storage_root));
        let first = candidates.next()?;
        if candidates.next().is_some() {
            None
        } else {
            Some(first)
        }
    }
}

/// 元数据条目展示路径。
pub(super) fn metadata_record_path(artifact: &artifact::Model) -> String {
    format!("artifact/{}:{}", artifact.id, artifact.storage_path)
}

/// 是否参与本地文件索引：排除 rustup manifest 与 sha256 侧车文件。
pub(super) fn is_indexable_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    !name.ends_with(".sha256") && !(name.starts_with("channel-rust-") && name.ends_with(".toml"))
}

/// 按 sha256 或文件名查找本地文件。
pub(super) fn find_local_artifact_file(
    storage_root: &Path,
    artifact: &artifact::Model,
    index: Option<&LocalFileIndex>,
) -> Option<String> {
    if let Some(index) = index {
        if let Some(found) = index.find_by_sha256(&artifact.sha256) {
            return found
                .strip_prefix(storage_root)
                .ok()
                .map(|value| value.to_string_lossy().replace('\\', "/"));
        }
        return index
            .find_unique_by_file_name(&artifact.file_name, storage_root)
            .and_then(|found| found.strip_prefix(storage_root).ok())
            .map(|value| value.to_string_lossy().replace('\\', "/"));
    }
    let mut files = Vec::new();
    collect_files(storage_root, &mut files);
    let mut name_match: Option<String> = None;
    let mut name_matches = 0_usize;
    for file in files {
        let Ok(relative) = file.strip_prefix(storage_root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if file_digest(&file)
            .map(|digest| digest.eq_ignore_ascii_case(&artifact.sha256))
            .unwrap_or(false)
        {
            return Some(relative);
        }
        if file
            .file_name()
            .and_then(|value| value.to_str())
            .map(|value| value == artifact.file_name)
            .unwrap_or(false)
        {
            name_matches += 1;
            name_match = Some(relative);
        }
    }
    if name_matches == 1 { name_match } else { None }
}
/// 构造版本 ActiveModel。
pub(super) fn version_active_model(
    registry: &str,
    crate_name: &str,
    metadata: &CrateMetadata,
    artifact: &artifact::Model,
    sha256: &str,
    source: i32,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<crate_version::ActiveModel, AppError> {
    let display_name = CargoIndexPath::normalize_crate_display_name(&metadata.name)?;
    let semver_key = uniqueness_key(&metadata.version)?;
    Ok(crate_version::ActiveModel {
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(display_name)),
        crate_version: Set(metadata.version.clone()),
        semver_key: Set(Some(semver_key)),
        dependencies_json: Set(default_text(&metadata.dependencies_json, "[]")),
        features_json: Set(default_text(&metadata.features_json, "{}")),
        features2_json: Set(metadata.features2_json.clone()),
        links: Set(metadata.links.clone()),
        rust_version: Set(metadata.rust_version.clone()),
        description: Set(normalize_optional(metadata.description.as_deref())),
        license: Set(normalize_optional(metadata.license.as_deref())),
        license_file: Set(normalize_optional(metadata.license_file.as_deref())),
        readme: Set(normalize_optional(metadata.readme.as_deref())),
        documentation: Set(normalize_optional(metadata.documentation.as_deref())),
        homepage: Set(normalize_optional(metadata.homepage.as_deref())),
        repository: Set(normalize_optional(metadata.repository.as_deref())),
        keywords_json: Set(metadata.keywords_json.clone()),
        categories_json: Set(metadata.categories_json.clone()),
        publisher: Set(None),
        downloads: Set(0),
        last_downloaded_at: Set(None),
        yanked: Set(false),
        size_bytes: Set(artifact.size_bytes),
        sha256: Set(sha256.to_owned()),
        file_name: Set(artifact.file_name.clone()),
        storage_path: Set(artifact.storage_path.clone()),
        source: Set(source),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
}

/// 空文本回退默认值。
pub(super) fn default_text(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

/// 空白可选文本转 None。
pub(super) fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 安全错误文案。
pub(super) fn safe_message(error: &AppError) -> String {
    let message = error.message();
    if message.trim().is_empty() {
        "本地扫描失败".to_owned()
    } else {
        message.to_owned()
    }
}

/// JSON 序列化错误。
pub(super) fn json_error(error: serde_json::Error) -> AppError {
    AppError::new(ErrorCode::LocalScanJobJsonInvalid).with_source(error)
}

/// IO 错误。
pub(super) fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "本地扫描文件操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 阻塞任务错误。
pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 数据库错误。
pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 事务错误。
pub(super) fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}
