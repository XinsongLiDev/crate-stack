//! 本地扫描的路径解析、文件识别与错误映射等辅助过程。

use super::*;

pub(super) fn storage_root_path(storage: &LocalStorage) -> Result<PathBuf, AppError> {
    Ok(storage.root())
}

/// 解析扫描根目录。
pub(super) fn resolve_scan_root(
    request: &LocalScanRequest,
    default_root: &Path,
) -> Result<PathBuf, AppError> {
    let default_root = std::path::absolute(default_root).map_err(io_error)?;
    if let Some(value) = request.root_path.as_deref()
        && !value.trim().is_empty()
    {
        let requested = std::path::absolute(Path::new(value.trim())).map_err(io_error)?;
        if !paths_equal(&requested, &default_root) {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!(
                    "rootPath 必须与 import_inbox_root 一致：服务端解析为 {}，请求传入 {}",
                    default_root.display(),
                    requested.display()
                ),
            ));
        }
    }
    Ok(default_root)
}

/// 创建收件箱目录结构。
pub(super) async fn create_inbox_directories(root: &Path) -> Result<(), AppError> {
    for child in [
        CARGO_CRATES_DIR,
        CARGO_BUNDLES_DIR,
        RUSTUP_FILES_DIR,
        RUSTUP_SNAPSHOTS_DIR,
        PROCESSED_DIR,
        FAILED_DIR,
    ] {
        tokio::fs::create_dir_all(root.join(child))
            .await
            .map_err(io_error)?;
    }
    Ok(())
}

/// 统计目录下 .crate 文件数量。
pub(super) async fn count_crate_files(root: PathBuf) -> i64 {
    tokio::task::spawn_blocking(move || {
        let mut files = Vec::new();
        collect_crate_files(&root, &mut files);
        i64::try_from(files.len()).unwrap_or(i64::MAX)
    })
    .await
    .unwrap_or(0)
}

/// 递归收集 .crate 文件。
pub(super) fn collect_crate_files(root: &Path, out: &mut Vec<PathBuf>) {
    let mut files = Vec::new();
    collect_files(root, &mut files);
    out.extend(files.into_iter().filter(|path| {
        path.extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("crate"))
    }));
}

/// 校验路径位于根目录内。
pub(super) fn ensure_under_root(root: &Path, path: &Path) -> Result<(), AppError> {
    if storage_relative_slash_path(path, root).is_some() {
        Ok(())
    } else {
        Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "路径不在扫描根目录内或包含不合法路径段",
        ))
    }
}

/// 生成相对根目录的文本路径。
pub(super) fn relative_text(root: &Path, path: &Path) -> Result<String, AppError> {
    storage_relative_slash_path(path, root).ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "路径不在扫描根目录内或包含不合法路径段",
        )
    })
}

/// 不暴露绝对路径的非法条目展示标签。
pub(super) fn invalid_storage_path_label(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .map(|value| sanitize_file_name(value, "file"))
        .unwrap_or_else(|| "file".to_owned());
    format!("invalid-path/{name}")
}

/// 把路径转换为斜杠分隔文本。
pub(super) fn to_slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 文件修改时间毫秒。
pub(super) async fn modified_millis(path: &Path) -> Option<i64> {
    let metadata = tokio::fs::metadata(path).await.ok()?;
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_millis()).ok()
}

/// 文件字节数。
pub(super) async fn file_size(path: &Path) -> i64 {
    tokio::fs::metadata(path)
        .await
        .ok()
        .and_then(|value| i64::try_from(value.len()).ok())
        .unwrap_or(0)
}

/// 在阻塞线程池统计 rustup 委托侧存储文件数。
pub(super) async fn count_rustup_payload_files(
    delegate: Option<&std::sync::Arc<dyn RustupScanDelegate>>,
    storage_root: PathBuf,
) -> i64 {
    let Some(delegate) = delegate.cloned() else {
        return 0;
    };
    tokio::task::spawn_blocking(move || delegate.count_payload_files(&storage_root))
        .await
        .unwrap_or(0)
}

/// 异步判断路径是否为目录。
pub(super) async fn path_is_dir(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
}

/// 异步判断路径是否为普通文件。
pub(super) async fn path_is_file(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|metadata| metadata.is_file())
        .unwrap_or(false)
}

/// 计算文件 SHA-256。
pub(super) fn file_digest(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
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
            ErrorCode::CargoExportFileNameInvalid,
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
    job: &cratestack_infra::entity::job::Model,
) -> Result<CreateLocalScanTaskRequest, AppError> {
    let raw = job
        .request_json
        .as_deref()
        .ok_or_else(|| AppError::new(ErrorCode::CargoExportFileNameInvalid))?;
    serde_json::from_str(raw).map_err(|_| AppError::new(ErrorCode::CargoExportFileNameInvalid))
}

/// 校验任务类型属于本地扫描。
pub(super) fn require_local_scan_job(
    job: &cratestack_infra::entity::job::Model,
) -> Result<(), AppError> {
    match JobType::from_code(job.job_type) {
        Ok(JobType::LocalImportScan | JobType::MetadataRebuild | JobType::StorageReconcile) => {
            Ok(())
        }
        _ => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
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
    by_path: HashMap<PathBuf, (String, i64)>,
}

impl LocalFileIndex {
    /// 由逐文件摘要结果建立摘要、文件名与路径索引。
    pub(super) fn from_digests(digests: Vec<IndexedFileDigest>) -> Self {
        let mut by_sha256 = HashMap::with_capacity(digests.len());
        let mut by_file_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut by_path = HashMap::with_capacity(digests.len());
        for entry in digests {
            by_sha256
                .entry(entry.sha256.clone())
                .or_insert_with(|| entry.path.clone());
            by_path.insert(entry.path.clone(), (entry.sha256, entry.size_bytes));
            if let Some(name) = entry.path.file_name().and_then(|value| value.to_str()) {
                by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(entry.path);
            }
        }
        Self {
            by_sha256,
            by_file_name,
            by_path,
        }
    }

    /// 按路径读取已计算的摘要与大小，避免扫描阶段重复计算。
    pub(super) fn find_digest_by_path(&self, path: &Path) -> Option<(&str, i64)> {
        self.by_path
            .get(path)
            .map(|(sha256, size_bytes)| (sha256.as_str(), *size_bytes))
    }

    /// 将路径索引转换为相对存储根目录的摘要映射，供 Cargo 索引重建复用。
    pub(super) fn relative_digests(&self, storage_root: &Path) -> HashMap<String, (String, i64)> {
        self.by_path
            .iter()
            .filter_map(|(path, (sha256, size_bytes))| {
                storage_relative_slash_path(path, storage_root)
                    .map(|relative| (relative, (sha256.clone(), *size_bytes)))
            })
            .collect()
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
        scope: &Path,
    ) -> Option<&PathBuf> {
        let mut candidates = self
            .find_by_file_name(file_name)
            .iter()
            .filter(|file| storage_relative_slash_path(file, scope).is_some());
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
pub(super) async fn find_local_artifact_file(
    storage_root: &Path,
    artifact: &artifact::Model,
    index: Option<&LocalFileIndex>,
) -> Option<String> {
    let scope = artifact_scope_root(storage_root, artifact.kind);
    if let Some(index) = index {
        if let Some(found) = index
            .find_by_sha256(&artifact.sha256)
            .filter(|path| storage_relative_slash_path(path, &scope).is_some())
        {
            return storage_relative_slash_path(found, storage_root);
        }
        return index
            .find_unique_by_file_name(&artifact.file_name, &scope)
            .and_then(|found| storage_relative_slash_path(found, storage_root));
    }
    let storage_root = storage_root.to_path_buf();
    let file_name = artifact.file_name.clone();
    let sha256 = artifact.sha256.clone();
    tokio::task::spawn_blocking(move || {
        let mut files = Vec::new();
        collect_files(&scope, &mut files);
        let mut name_match: Option<String> = None;
        let mut name_matches = 0_usize;
        for file in files {
            let Some(relative) = storage_relative_slash_path(&file, &storage_root) else {
                continue;
            };
            if file_digest(&file)
                .map(|digest| digest.eq_ignore_ascii_case(&sha256))
                .unwrap_or(false)
            {
                return Some(relative);
            }
            if file
                .file_name()
                .and_then(|value| value.to_str())
                .map(|value| value == file_name)
                .unwrap_or(false)
            {
                name_matches += 1;
                name_match = Some(relative);
            }
        }
        if name_matches == 1 { name_match } else { None }
    })
    .await
    .ok()
    .flatten()
}

/// 按制品类型限定本地文件检索子根，避免 cargo 与 rustup 同名或同摘要文件互相误匹配。
pub(super) fn artifact_scope_root(storage_root: &Path, kind: i32) -> PathBuf {
    match kind {
        1 => storage_root.join("cargo"),
        2 => storage_root.join("rustup"),
        _ => storage_root.to_path_buf(),
    }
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

/// JSON 序列化错误。
pub(super) fn json_error(error: serde_json::Error) -> AppError {
    AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error)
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
