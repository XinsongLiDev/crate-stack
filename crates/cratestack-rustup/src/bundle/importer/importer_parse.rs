//! rustup 仓库 v2 导入：tar 归档解析与缓存文件校验。

use cratestack_platform::sha256_cache::Sha256MtimeCache;

use super::*;
use crate::bundle::{RustupVersionChainSelector, saturated_add};

/// 单卷清单最大字节数。
const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// tar 解包时给卷文件套的读缓冲大小。
///
/// tar 以 512 字节为单位读块头，直接读裸文件等于每块一次系统调用；
/// 1 MiB 缓冲把整卷顺序读的调用次数压到千分之一量级。
const ARCHIVE_BUFFER_SIZE: usize = 1024 * 1024;

pub(super) fn open_archive(path: &Path) -> Result<tar::Archive<ReadSeek>, AppError> {
    let file = std::fs::File::open(path).map_err(|error| {
        AppError::new(ErrorCode::CargoRepositoryZipMissingEntry).with_source(error)
    })?;
    Ok(tar::Archive::new(ReadSeek {
        inner: std::io::BufReader::with_capacity(ARCHIVE_BUFFER_SIZE, file),
    }))
}

/// 同时实现 `Read` 与 `Seek` 的文件包装，满足 tar 解包要求。
///
/// `BufReader` 的 `Seek` 实现会丢弃缓冲后定位，语义与裸文件一致。
pub struct ReadSeek {
    inner: std::io::BufReader<std::fs::File>,
}

impl Read for ReadSeek {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Seek for ReadSeek {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

fn read_limited<R: Read>(reader: &mut R, limit: usize) -> Result<Vec<u8>, AppError> {
    let mut buffer = Vec::new();
    let read = reader
        .take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if read > limit {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 仓库 v2 包 manifest.json 超出大小上限",
        ));
    }
    Ok(buffer)
}

pub(super) fn validate_manifest(manifest: &RustupRepositoryV2Manifest) -> Result<(), AppError> {
    if manifest.format != REPOSITORY_V2_FORMAT || manifest.version != REPOSITORY_V2_VERSION {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    if manifest.repository_code != DEFAULT_RUSTUP_REPOSITORY_CODE {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    for entry in manifest.metadata.entries() {
        validate_v2_entry_path(entry)?;
    }
    let supported = [
        FEATURE_SINGLE_LAYER_TAR,
        FEATURE_ZSTD_JSONL,
        FEATURE_RAW_BLOBS,
    ];
    for feature in &manifest.required_features {
        if !supported.contains(&feature.as_str()) {
            return Err(AppError::new(
                ErrorCode::RustupRepositoryV2FeatureUnsupported,
            ));
        }
    }
    Ok(())
}

fn for_each_jsonl<T, R, F>(reader: R, mut apply: F) -> Result<(), AppError>
where
    T: serde::de::DeserializeOwned,
    R: Read,
    F: FnMut(T) -> Result<(), AppError>,
{
    let decoder = zstd::Decoder::new(reader)
        .map_err(|error| AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error))?;
    let buffered = BufReader::new(decoder);
    for line in buffered.lines() {
        let line = line.map_err(io_error)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let record = serde_json::from_str(trimmed).map_err(|error| {
            AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error)
        })?;
        apply(record)?;
    }
    Ok(())
}

/// 解析一个 tar 卷，返回本卷的导入计划与「本包全部待导入 blob」的索引。
///
/// 多卷导出只在首卷写入 manifest 与元数据，后续卷只有 blob，因此后续卷不能
/// 自行推导 blob 目标路径：调用方需要把首卷得到的 expectations 通过 inherited
/// 传入，后续卷按同一份索引落盘。
pub(super) fn parse_archive(
    storage: &LocalStorage,
    archive: &mut tar::Archive<ReadSeek>,
    selection: Option<&RustupRepositoryImportSelection>,
    strict: bool,
    inherited: Option<&BTreeMap<String, BlobTarget>>,
) -> Result<(ImportPlan, BTreeMap<String, BlobTarget>), AppError> {
    let chain = match selection {
        Some(selection) => RustupVersionChainSelector::of(&selection.version_selections)?,
        None => RustupVersionChainSelector::default(),
    };
    // 无头部的后续卷从首卷继承 blob 索引。
    let headless = inherited.is_some();
    let mut plan = ImportPlan::default();
    let mut manifest: Option<RustupRepositoryV2Manifest> = None;
    let mut expectations: BTreeMap<String, BlobTarget> = inherited.cloned().unwrap_or_default();
    let mut seen_entries: HashSet<String> = HashSet::new();
    let mut metadata_seen: HashSet<String> = HashSet::new();
    let mut first = true;
    let entries = archive.entries().map_err(io_error)?;
    for entry in entries {
        let mut entry = entry.map_err(io_error)?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        let path = entry
            .path()
            .map_err(io_error)?
            .to_string_lossy()
            .replace('\\', "/");
        if first {
            first = false;
            if path == MANIFEST_ENTRY {
                let bytes = read_limited(&mut entry, MAX_MANIFEST_BYTES)?;
                let parsed: RustupRepositoryV2Manifest =
                    serde_json::from_slice(&bytes).map_err(|error| {
                        AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error)
                    })?;
                validate_manifest(&parsed)?;
                plan.manifest = Some(parsed.clone());
                manifest = Some(parsed);
                continue;
            }
            if !headless {
                return Err(AppError::with_message(
                    ErrorCode::CargoRepositoryZipMissingEntry,
                    "rustup 仓库 v2 包缺少首个 manifest.json",
                ));
            }
            // 多卷包的首卷之后各卷没有头部，首个条目就是 blob，继续按普通条目处理。
        }
        validate_v2_entry_path(&path)?;
        if !seen_entries.insert(path.clone()) {
            return Err(AppError::with_message(
                ErrorCode::CargoOwnerLast,
                format!("rustup 仓库 v2 包存在重复条目: {path}"),
            ));
        }
        let is_metadata = manifest
            .as_ref()
            .is_some_and(|item| item.metadata.entries().contains(&path.as_str()));
        if is_metadata {
            collect_metadata(&mut plan, &mut expectations, &path, &mut entry, &chain)?;
            plan.metadata_entries.insert(path.clone());
            metadata_seen.insert(path);
            continue;
        }
        if let Some(target) = expectations.get(&path).cloned() {
            let stored = import_blob(storage, target, &mut entry, &mut plan)?;
            let stored_size =
                i64::try_from(stored.size).map_err(|_| AppError::new(ErrorCode::InternalError))?;
            plan.blob_bytes = saturated_add(plan.blob_bytes, stored_size);
            plan.blob_entries.insert(path);
            continue;
        }
        if path.starts_with("blobs/") {
            if !headless && metadata_seen.len() < 7 {
                return Err(AppError::with_message(
                    ErrorCode::CargoRepositoryZipMissingEntry,
                    "rustup 仓库 v2 分卷必须先携带完整元数据，再携带 blob",
                ));
            }
            // 筛选条件下，未命中的 blob 属于「按选择跳过」，不是包格式错误：
            // 导出侧同样只写入选中的 blob，二者必须对称。
            if chain.has_selections() {
                continue;
            }
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("rustup 仓库 v2 包存在未声明的 blob 条目: {path}"),
            ));
        }
    }
    if !headless && manifest.is_none() {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
    }
    if strict {
        // expectations 保留整个包的 blob 声明（用于单卷场景下的缺失判定，以及不删除
        // 以便跨卷继承），因此缺失检查必须基于「本卷实际落盘的条目」求差集。
        let missing: Vec<String> = expectations
            .keys()
            .filter(|entry| !plan.blob_entries.contains(entry.as_str()))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                format!("rustup 仓库 v2 包缺少 blob 条目: {}", missing.join(", ")),
            ));
        }
    }
    if headless {
        // 无头部卷自身没有元数据，用继承的索引补全「本包应含 blob」的集合，
        // 以便多卷校验按键比对。
        plan.expected_blobs = expectations.keys().cloned().collect();
    }
    Ok((plan, expectations))
}

fn collect_metadata<R: Read>(
    plan: &mut ImportPlan,
    expectations: &mut BTreeMap<String, BlobTarget>,
    path: &str,
    reader: &mut R,
    chain: &RustupVersionChainSelector,
) -> Result<(), AppError> {
    match path {
        SNAPSHOTS_METADATA_ENTRY => {
            for_each_jsonl::<RustupRepositoryV2SnapshotRecord, _, _>(reader, |record| {
                if record.version.trim().is_empty() || record.snapshot.version != record.version {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    return Ok(());
                }
                if let Some(entry) = record.snapshot.manifest_entry.as_deref()
                    && !entry.trim().is_empty()
                {
                    validate_v2_entry_path(entry)?;
                    if expectations.contains_key(entry) {
                        return Err(AppError::with_message(
                            ErrorCode::CargoOwnerLast,
                            format!("rustup 仓库 v2 元数据存在重复 blob 路径: {entry}"),
                        ));
                    }
                    plan.expected_blobs.insert(entry.to_owned());
                    expectations.insert(
                        entry.to_owned(),
                        BlobTarget::Manifest {
                            version: record.version.clone(),
                        },
                    );
                    plan.snapshots.push(SnapshotPlan {
                        version: record.version.clone(),
                        record,
                        manifest_stored: None,
                    });
                    return Ok(());
                }
                plan.snapshots.push(SnapshotPlan {
                    version: record.version.clone(),
                    record,
                    manifest_stored: None,
                });
                Ok(())
            })?;
        }
        PACKAGE_FILES_METADATA_ENTRY => {
            for_each_jsonl::<RustupRepositoryV2PackageFileRecord, _, _>(reader, |record| {
                if record.file.upstream_url.trim().is_empty() {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.snapshot_version) {
                    return Ok(());
                }
                if !chain.includes_package(
                    &record.snapshot_version,
                    record.file.host_triple.as_deref(),
                    record.file.target_triple.as_deref(),
                    &record.file.package_name,
                ) {
                    return Ok(());
                }
                if let Some(sha256) = record.file.sha256.as_deref()
                    && !sha256.trim().is_empty()
                    && !is_sha256_hex(sha256.trim())
                {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                match record.file.path.as_deref().map(str::trim) {
                    Some(entry) if !entry.is_empty() => {
                        validate_v2_entry_path(entry)?;
                        if expectations.contains_key(entry) {
                            return Err(AppError::with_message(
                                ErrorCode::CargoOwnerLast,
                                format!("rustup 仓库 v2 元数据存在重复 blob 路径: {entry}"),
                            ));
                        }
                        plan.expected_blobs.insert(entry.to_owned());
                        expectations.insert(
                            entry.to_owned(),
                            BlobTarget::Package {
                                snapshot_version: record.snapshot_version.clone(),
                                file: Box::new(record.file.clone()),
                            },
                        );
                    }
                    _ => {
                        plan.metadata_only_count += 1;
                    }
                }
                let index = plan.package_files.len();
                plan.package_file_index.insert(
                    (record.snapshot_version.clone(), record.file.path.clone()),
                    index,
                );
                plan.package_files.push(PackageFilePlan {
                    snapshot_version: record.snapshot_version,
                    file: record.file,
                    blob: None,
                });
                Ok(())
            })?;
        }
        MATRIX_METADATA_ENTRY => {
            for_each_jsonl::<RustupRepositoryV2MatrixEntryRecord, _, _>(reader, |record| {
                if record.entry.host_triple.trim().is_empty()
                    || record.entry.target_triple.trim().is_empty()
                    || record.entry.component_name.trim().is_empty()
                {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.snapshot_version) {
                    return Ok(());
                }
                if !chain.includes_matrix(
                    &record.snapshot_version,
                    Some(record.entry.host_triple.as_str()),
                    Some(record.entry.target_triple.as_str()),
                    &record.entry.component_name,
                ) {
                    return Ok(());
                }
                plan.matrix.push(record);
                Ok(())
            })?;
        }
        RELEASE_CATALOG_METADATA_ENTRY => {
            for_each_jsonl::<RustupReleaseCatalogEntryRecord, _, _>(reader, |record| {
                if record.version.trim().is_empty() {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    return Ok(());
                }
                plan.release_catalog.push(record);
                Ok(())
            })?;
        }
        CHANNEL_POINTERS_METADATA_ENTRY => {
            for_each_jsonl::<RustupChannelPointerEntryRecord, _, _>(reader, |record| {
                if record.channel.trim().is_empty() || record.version.trim().is_empty() {
                    return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                }
                if chain.has_selections() && !chain.contains_version(&record.version) {
                    return Ok(());
                }
                plan.channel_pointers.push(record);
                Ok(())
            })?;
        }
        DIST_CACHE_METADATA_ENTRY | UPDATE_CACHE_METADATA_ENTRY => {
            let required_root = if path == DIST_CACHE_METADATA_ENTRY {
                DIST_CACHE_ROOT
            } else {
                "rustup/update-cache"
            };
            for_each_jsonl::<RustupRepositoryCacheFile, _, _>(reader, |record| {
                validate_cache_file(&record, required_root)?;
                if !is_cache_file_selected(&record, chain) {
                    return Ok(());
                }
                if expectations.contains_key(&record.path) {
                    return Err(AppError::with_message(
                        ErrorCode::CargoOwnerLast,
                        format!("rustup 仓库 v2 元数据存在重复 blob 路径: {}", record.path),
                    ));
                }
                plan.expected_blobs.insert(record.path.clone());
                expectations.insert(
                    record.path.clone(),
                    BlobTarget::Cache {
                        storage_path: record.storage_path.clone(),
                        size_bytes: record.size_bytes,
                        sha256: record.sha256.clone(),
                    },
                );
                Ok(())
            })?;
        }
        _ => {
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
    }
    Ok(())
}

pub(super) fn validate_cache_file(
    file: &RustupRepositoryCacheFile,
    required_root: &str,
) -> Result<(), AppError> {
    if !is_safe_relative_path(&file.path) || !is_safe_relative_path(&file.storage_path) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    if let Some(sha256) = file.sha256.as_deref()
        && !is_sha256_hex(sha256.trim())
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    if file.size_bytes.is_some_and(|size| size < 0) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let normalized = normalize_storage_path(Path::new(&file.storage_path));
    let root = Path::new(required_root);
    if normalized == required_root || !Path::new(&normalized).starts_with(root) {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(())
}

pub(super) fn is_cache_file_selected(
    file: &RustupRepositoryCacheFile,
    chain: &RustupVersionChainSelector,
) -> bool {
    if !chain.has_selections() {
        return true;
    }
    let prefix = format!("{DIST_CACHE_ROOT}/dist/");
    let Some(remainder) = file.storage_path.strip_prefix(&prefix) else {
        return true;
    };
    let Some((release_directory, rest)) = remainder.split_once('/') else {
        return true;
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest);
    chain.selected_versions().iter().any(|version| {
        chain.includes_cache_file_name(version, file_name) && !release_directory.is_empty()
    })
}

pub(super) fn manifest_storage_path(version: &str) -> String {
    format!(
        "{DIST_CACHE_ROOT}/{}",
        dist_cache_path(&format!("channel-rust-{version}.toml"))
    )
}

pub(super) fn package_storage_path(upstream_url: &str) -> String {
    format!(
        "{DIST_CACHE_ROOT}/{}",
        dist_cache_path(&request_path_from_upstream_url(upstream_url))
    )
}

pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 仓库 v2 导入写库失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

pub(super) fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(err) => map_db_error(err),
        sea_orm::TransactionError::Transaction(err) => err,
    }
}

/// 判断是否为 `stable-2024-01-01` 形式的带日期 channel。
fn is_dated_channel(value: &str) -> bool {
    crate::path::parse_identity(value).is_some_and(|identity| identity.is_dated())
}

/// 计算快照的版本键：带日期的请求版本优先，否则用解析后的版本。
pub(super) fn snapshot_identity(requested: Option<&str>, resolved: &str) -> String {
    match requested {
        Some(requested) if is_dated_channel(&crate::path::normalize_identity(requested)) => {
            crate::path::normalize_identity(requested)
        }
        _ => crate::path::normalize_identity(resolved),
    }
}

pub(super) async fn find_snapshot_by_version_key<C>(
    txn: &C,
    version_key: &str,
) -> Result<Option<rustup_snapshot::Model>, AppError>
where
    C: sea_orm::ConnectionTrait,
{
    rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::VersionKey.eq(version_key))
        .one(txn)
        .await
        .map_err(map_db_error)
}

/// 计算既有下载文件的摘要，供导入写事务外的复用判定预取使用。
///
/// 注入摘要缓存后按 mtime + size 复用已登记的摘要，重复导入同一批包文件时
/// 不再整读磁盘；未注入时逐文件现算。数据库写入（缓存回填）必须在调用方的
/// 写事务之外完成，避免 SQLite 嵌套写锁。
pub(super) async fn compute_reusable_digest(
    existing: rustup_package_file::Model,
    file: RustupSnapshotBundleFile,
    storage: LocalStorage,
    sha256: Option<&Sha256MtimeCache>,
) -> Option<String> {
    let target = tokio::task::spawn_blocking(move || reusable_target(&existing, &file, &storage))
        .await
        .ok()
        .flatten()?;
    match sha256 {
        Some(cache) => cache.sha256(&target, true).await.ok(),
        None => {
            match tokio::task::spawn_blocking(move || crate::digest::sha256_file(&target)).await {
                Ok(Ok(value)) => Some(value),
                _ => None,
            }
        }
    }
}

/// 复用判定的前半段：状态、路径、登记摘要与文件大小全部对上时返回绝对路径。
///
/// 只做元数据比对，不读文件内容；内容摘要由调用方按是否注入缓存决定怎么算。
pub(super) fn reusable_target(
    existing: &rustup_package_file::Model,
    file: &RustupSnapshotBundleFile,
    storage: &LocalStorage,
) -> Option<PathBuf> {
    if existing.status != PACKAGE_FILE_STATUS_DOWNLOADED {
        return None;
    }
    let storage_path = existing.storage_path.as_deref().map(str::trim)?;
    if storage_path.is_empty() {
        return None;
    }
    let bundle_sha = normalize_hash(file.sha256.as_deref())?;
    if normalize_hash(existing.sha256.as_deref()).as_deref() != Some(bundle_sha.as_str()) {
        return None;
    }
    let normalized = cratestack_common::normalize_relative_slash_path(storage_path).ok()?;
    let absolute = storage.resolve(Path::new(&normalized)).ok()?;
    if !absolute.is_file() {
        return None;
    }
    if let Some(expected) = file.size_bytes.filter(|size| *size > 0) {
        match std::fs::metadata(&absolute) {
            Ok(metadata) if i64::try_from(metadata.len()).ok() == Some(expected) => {}
            _ => return None,
        }
    }
    Some(absolute)
}

/// 生成包文件写入用的 ActiveModel。
pub(super) fn package_file_active(
    existing: Option<&rustup_package_file::Model>,
    file: &RustupSnapshotBundleFile,
    stored: Option<&StoredObject>,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> rustup_package_file::ActiveModel {
    let mut active = match existing {
        Some(model) => {
            let mut active: rustup_package_file::ActiveModel = model.clone().into();
            active.updated_at = Set(now);
            active
        }
        None => rustup_package_file::ActiveModel {
            created_at: Set(now),
            updated_at: Set(now),
            retry_count: Set(0),
            ..Default::default()
        },
    };
    active.package_name = Set(file.package_name.clone());
    active.component_kind = Set(file.component_kind.clone());
    active.host_triple = Set(file.host_triple.clone());
    active.target_triple = Set(file.target_triple.clone());
    active.file_name = Set(file.file_name.clone());
    active.upstream_url = Set(file.upstream_url.clone());
    active.available = Set(file.available.unwrap_or(false));
    active.error_message = Set(None);
    match stored {
        Some(object) => {
            active.storage_path = Set(Some(normalize_storage_path(&object.relative_path)));
            active.size_bytes = Set(i64::try_from(object.size).unwrap_or(i64::MAX));
            active.sha256 = Set(Some(object.sha256.to_ascii_lowercase()));
            active.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
        }
        None => {
            if let Some(sha256) = normalize_hash(file.sha256.as_deref()) {
                active.sha256 = Set(Some(sha256));
            }
            if let Some(size) = file.size_bytes.filter(|size| *size > 0) {
                active.size_bytes = Set(size);
            }
            let already_downloaded =
                existing.is_some_and(|model| model.status == PACKAGE_FILE_STATUS_DOWNLOADED);
            // 导出时按 storage_path 去重，重复行只带元数据；导入侧直接复用包内
            // 声明的 storage_path 与摘要，让该行也保持 DOWNLOADED，
            // 否则提升 channel 的一致性校验会因这一行失败。
            let reusable = file
                .storage_path
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .filter(|_| normalize_hash(file.sha256.as_deref()).is_some())
                .map(|value| normalize_storage_path(Path::new(value)));
            match reusable {
                Some(storage_path) => {
                    active.storage_path = Set(Some(storage_path));
                    active.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
                }
                None if already_downloaded => {
                    active.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
                }
                None => active.status = Set(PACKAGE_FILE_STATUS_PENDING),
            }
        }
    }
    active
}

fn import_blob<R: Read>(
    storage: &LocalStorage,
    target: BlobTarget,
    reader: &mut R,
    plan: &mut ImportPlan,
) -> Result<StoredObject, AppError> {
    let stored = match target {
        BlobTarget::Manifest { version } => {
            let relative = manifest_storage_path(&version);
            let stored = storage.save_verified(Path::new(&relative), reader, None, None)?;
            if let Some(snapshot) = plan
                .snapshots
                .iter_mut()
                .find(|item| item.version == version)
            {
                snapshot.manifest_stored = Some(stored.clone());
            }
            stored
        }
        BlobTarget::Package {
            snapshot_version,
            file,
        } => {
            let relative = package_storage_path(&file.upstream_url);
            let stored = storage.save_verified(Path::new(&relative), reader, None, None)?;
            if let Some(expected) = normalize_hash(file.sha256.as_deref())
                && expected != stored.sha256
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 导入文件摘要不一致: {}", file.file_name),
                ));
            }
            let index = plan
                .package_file_index
                .entry((snapshot_version.clone(), file.path.clone()))
                .or_insert_with(|| plan.package_files.len());
            if let Some(item) = plan.package_files.get_mut(*index) {
                item.blob = Some(stored.clone());
            } else {
                plan.package_files.push(PackageFilePlan {
                    snapshot_version,
                    file: *file,
                    blob: Some(stored.clone()),
                });
            }
            stored
        }
        BlobTarget::Cache {
            storage_path,
            size_bytes,
            sha256,
        } => {
            let stored = storage.save_verified(Path::new(&storage_path), reader, None, None)?;
            if let Some(expected) = normalize_hash(sha256.as_deref())
                && expected != stored.sha256
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 缓存文件摘要不一致: {storage_path}"),
                ));
            }
            if let Some(expected) = size_bytes.filter(|size| *size >= 0)
                && u64::try_from(expected).ok() != Some(stored.size)
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 缓存文件大小不一致: {storage_path}"),
                ));
            }
            stored
        }
    };
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_file_must_stay_under_required_root() {
        let valid = RustupRepositoryCacheFile {
            path: "blobs/cache.tar.gz".to_owned(),
            storage_path: "rustup/dist-cache/dist/rust-std.tar.xz".to_owned(),
            ..Default::default()
        };
        assert!(validate_cache_file(&valid, "rustup/dist-cache").is_ok());

        let sibling_prefix = RustupRepositoryCacheFile {
            storage_path: "rustup/dist-cache-evil/dist/rust-std.tar.xz".to_owned(),
            ..valid.clone()
        };
        assert!(validate_cache_file(&sibling_prefix, "rustup/dist-cache").is_err());

        let root_only = RustupRepositoryCacheFile {
            storage_path: "rustup/dist-cache".to_owned(),
            ..valid
        };
        assert!(validate_cache_file(&root_only, "rustup/dist-cache").is_err());
    }
}
