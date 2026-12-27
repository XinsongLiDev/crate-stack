//! 导出计划的文件收集、体积估算与元数据写出等辅助过程。

use super::*;

/// 将来自数据库或元数据的相对存储路径归一为斜杠形式并校验跨平台合法性。
fn normalize_storage_path_for_lookup(raw: &str) -> Result<String, AppError> {
    cratestack_common::normalize_relative_slash_path(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup 存储相对路径不合法",
        )
        .with_source(error)
    })
}

/// 按预检或正式导出处理单个元数据条目：预检只统计压缩体积，正式导出写临时文件并登记。
fn push_metadata_entries<T: Serialize>(
    precheck: bool,
    storage: &LocalStorage,
    prefix: &str,
    entry: &str,
    records: &[T],
    metadata_entry_sizes: &mut Vec<i64>,
    metadata_entries: &mut Vec<RustupExportMetadataFile>,
) -> Result<(), AppError> {
    if precheck {
        metadata_entry_sizes.push(measure_metadata_file(records)?);
        return Ok(());
    }
    let entry = write_metadata_file(storage, prefix, entry, records)?;
    metadata_entry_sizes.push(entry.size_bytes);
    metadata_entries.push(entry);
    Ok(())
}

// 导出计划由入口一次性传入过滤开关与仓库上下文，参数与配置字段一一对应，拆结构体收益低。
#[allow(clippy::too_many_arguments)]
pub(super) fn build_plan_files(
    storage: LocalStorage,
    mode: i32,
    downloaded_only: bool,
    include_release_catalog: bool,
    include_channel_pointers: bool,
    bundles: Vec<SnapshotBundle>,
    release_entries: Vec<RustupReleaseCatalogEntryRecord>,
    pointer_entries: Vec<RustupChannelPointerEntryRecord>,
    chain: RustupVersionChainSelector,
    archive_formats: Vec<String>,
    precheck: bool,
    cache_digests: CacheDigests,
    rules_by_release_date: BTreeMap<String, Vec<RustupVersionChainRule>>,
) -> Result<RustupRepositoryExportPlan, AppError> {
    let mut blobs: Vec<RustupRepositoryExportBlob> = Vec::new();
    let mut snapshot_records: Vec<RustupRepositoryV2SnapshotRecord> = Vec::new();
    let mut matrix_records: Vec<RustupRepositoryV2MatrixEntryRecord> = Vec::new();
    let mut package_records: Vec<RustupRepositoryV2PackageFileRecord> = Vec::new();
    let mut stats = PackageFileStats::default();
    let mut covered_paths: HashSet<String> = HashSet::new();
    let mut packed_blob_paths: HashSet<String> = HashSet::new();
    let mut versions: Vec<String> = Vec::new();
    let count_i64 =
        |value: usize| i64::try_from(value).map_err(|_| AppError::new(ErrorCode::InternalError));

    for bundle in &bundles {
        let snapshot = &bundle.snapshot;
        versions.push(snapshot.version.clone());
        let manifest_source = resolve_manifest_source(&storage, snapshot.manifest_path.as_deref())?;
        let manifest_entry = manifest_source.as_ref().map(|source| {
            let file_name = source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    format!("channel-rust-{}.toml", safe_filename(&snapshot.version))
                });
            format!(
                "{MANIFEST_BLOB_PREFIX}{}/{}",
                safe_filename(&snapshot.version),
                safe_filename(&file_name)
            )
        });
        if let (Some(entry_path), Some(source)) =
            (manifest_entry.as_ref(), manifest_source.as_ref())
        {
            let size = file_size(source)?;
            blobs.push(RustupRepositoryExportBlob {
                entry_path: entry_path.clone(),
                source_path: source.clone(),
                size_bytes: size,
            });
        }
        snapshot_records.push(RustupRepositoryV2SnapshotRecord {
            version: snapshot.version.clone(),
            snapshot: RustupSnapshotBundleSnapshot {
                requested_version: snapshot.requested_version.clone(),
                version: snapshot.version.clone(),
                channel: Some(snapshot.channel.clone()),
                release_date: snapshot.release_date.clone(),
                sync_mode: Some(snapshot.sync_mode),
                release_status: snapshot.release_status,
                promoted_channel: snapshot.promoted_channel.clone(),
                manifest_path: snapshot.manifest_path.clone(),
                manifest_entry,
            },
        });
        for entry in &bundle.matrix {
            if !chain.includes_matrix(
                &snapshot.version,
                Some(entry.host_triple.as_str()),
                Some(entry.target_triple.as_str()),
                &entry.component_name,
            ) {
                continue;
            }
            matrix_records.push(RustupRepositoryV2MatrixEntryRecord {
                snapshot_version: snapshot.version.clone(),
                entry: RustupSnapshotBundleMatrixEntry {
                    host_triple: entry.host_triple.clone(),
                    target_triple: entry.target_triple.clone(),
                    component_name: entry.component_name.clone(),
                    component_kind: entry.component_kind.clone(),
                    available: Some(entry.available),
                },
            });
        }
        for file in &bundle.files {
            if !chain.includes_package(
                &snapshot.version,
                file.host_triple.as_deref(),
                file.target_triple.as_deref(),
                &file.package_name,
            ) {
                continue;
            }
            if !file_matches_archive_formats(&file.file_name, &archive_formats) {
                continue;
            }
            let prepared = prepare_bundle_file(&storage, file, &snapshot.version, downloaded_only)?;
            let Some((bundle_file, mut blob)) = prepared else {
                continue;
            };
            // 同一 storage_path 在一个快照内可能出现多行（不同上游镜像），
            // blob 只能打进包一次，其余行降级为仅元数据记录。
            if let Some(storage_path) = bundle_file.storage_path.as_deref()
                && !storage_path.trim().is_empty()
                && !packed_blob_paths.insert(normalize_storage_path(Path::new(storage_path.trim())))
            {
                blob = None;
            }
            stats.total_count += 1;
            match blob {
                Some((entry_path, source_path, size)) => {
                    stats.blob_count += 1;
                    stats.total_blob_bytes = saturated_add(stats.total_blob_bytes, size);
                    stats.max_blob_file_size = stats.max_blob_file_size.max(size);
                    blobs.push(RustupRepositoryExportBlob {
                        entry_path,
                        source_path,
                        size_bytes: size,
                    });
                }
                None => stats.metadata_only_count += 1,
            }
            if let Some(storage_path) = bundle_file.storage_path.as_deref()
                && !storage_path.trim().is_empty()
            {
                covered_paths.insert(normalize_storage_path(Path::new(storage_path.trim())));
            }
            package_records.push(RustupRepositoryV2PackageFileRecord {
                snapshot_version: snapshot.version.clone(),
                file: bundle_file,
            });
        }
    }

    for record in &snapshot_records {
        if let Some(manifest_path) = record.snapshot.manifest_path.as_deref()
            && !manifest_path.trim().is_empty()
        {
            covered_paths.insert(normalize_storage_path(Path::new(manifest_path.trim())));
        }
    }

    let dist_cache_files = collect_cache_files(
        &storage,
        Path::new(DIST_CACHE_ROOT_PATH),
        DIST_CACHE_BLOB_PREFIX,
        Some(".sha256"),
        &covered_paths,
        &rules_by_release_date,
        &chain,
        &cache_digests,
    )?;
    let update_cache_files = collect_cache_files(
        &storage,
        Path::new(UPDATE_CACHE_ROOT_PATH),
        UPDATE_CACHE_BLOB_PREFIX,
        None,
        &covered_paths,
        &rules_by_release_date,
        &chain,
        &cache_digests,
    )?;
    for cache_file in dist_cache_files.iter().chain(update_cache_files.iter()) {
        let normalized = normalize_storage_path_for_lookup(&cache_file.storage_path)?;
        let source = storage.resolve(Path::new(&normalized))?;
        blobs.push(RustupRepositoryExportBlob {
            entry_path: cache_file.path.clone(),
            source_path: source,
            size_bytes: cache_file.size_bytes.unwrap_or_default(),
        });
    }

    let mut blob_file_count = stats.blob_count;
    for record in &snapshot_records {
        if record
            .snapshot
            .manifest_entry
            .as_deref()
            .is_some_and(|entry| !entry.trim().is_empty())
        {
            blob_file_count += 1;
        }
    }
    blob_file_count = blob_file_count
        .saturating_add(count_i64(dist_cache_files.len())?)
        .saturating_add(count_i64(update_cache_files.len())?);
    let blob_bytes_total = saturated_add(
        stats.total_blob_bytes,
        saturated_add(
            saturated_add(
                count_snapshot_manifest_bytes(&storage, &snapshot_records)?,
                count_cache_bytes(&dist_cache_files),
            ),
            count_cache_bytes(&update_cache_files),
        ),
    );
    if stats.total_count <= 0 {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    if downloaded_only && (blob_file_count <= 0 || blob_bytes_total <= 0) {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }

    let manifest = RustupRepositoryV2Manifest {
        format: REPOSITORY_V2_FORMAT.to_owned(),
        version: REPOSITORY_V2_VERSION,
        repository_code: DEFAULT_RUSTUP_REPOSITORY_CODE.to_owned(),
        created_at: cratestack_common::time::now().fixed_offset(),
        downloaded_only,
        selection_mode: mode,
        selected_versions: versions.clone(),
        version_selections: chain.normalized_selections(),
        features: vec![
            FEATURE_SINGLE_LAYER_TAR.to_owned(),
            FEATURE_ZSTD_JSONL.to_owned(),
            FEATURE_RAW_BLOBS.to_owned(),
            FEATURE_MANIFEST_FIRST.to_owned(),
            FEATURE_VERSION_CHAIN_SELECTION.to_owned(),
        ],
        required_features: vec![
            FEATURE_SINGLE_LAYER_TAR.to_owned(),
            FEATURE_ZSTD_JSONL.to_owned(),
            FEATURE_RAW_BLOBS.to_owned(),
        ],
        metadata: RustupRepositoryV2MetadataFiles::default(),
        counts: RustupRepositoryV2Counts {
            snapshots: count_i64(snapshot_records.len())?,
            package_files: stats.total_count,
            matrix_entries: count_i64(matrix_records.len())?,
            release_catalog_entries: if include_release_catalog {
                count_i64(release_entries.len())?
            } else {
                0
            },
            channel_pointers: if include_channel_pointers {
                count_i64(pointer_entries.len())?
            } else {
                0
            },
            dist_cache_files: count_i64(dist_cache_files.len())?,
            update_cache_files: count_i64(update_cache_files.len())?,
            blob_files: blob_file_count,
            metadata_only_files: stats.metadata_only_count,
            blob_bytes: blob_bytes_total,
        },
    };
    let manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))?;

    let mut metadata_entries: Vec<RustupExportMetadataFile> = Vec::new();
    let mut metadata_entry_sizes: Vec<i64> = Vec::new();
    // 预检不落盘：只为每个元数据条目算出压缩后的字节数，避免在磁盘上留下无用产物。
    // 导出时写出临时文件，体积与预检完全一致（同一份 zstd 参数与 JSONL 拼装）。
    let result = (|| -> Result<(), AppError> {
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-snapshots-",
            SNAPSHOTS_METADATA_ENTRY,
            &snapshot_records,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-package-files-",
            PACKAGE_FILES_METADATA_ENTRY,
            &package_records,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-matrix-",
            MATRIX_METADATA_ENTRY,
            &matrix_records,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-release-catalog-",
            RELEASE_CATALOG_METADATA_ENTRY,
            &release_entries,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-channel-pointers-",
            CHANNEL_POINTERS_METADATA_ENTRY,
            &pointer_entries,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-dist-cache-",
            DIST_CACHE_METADATA_ENTRY,
            &dist_cache_files,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        push_metadata_entries(
            precheck,
            &storage,
            "rustup-v2-update-cache-",
            UPDATE_CACHE_METADATA_ENTRY,
            &update_cache_files,
            &mut metadata_entry_sizes,
            &mut metadata_entries,
        )?;
        Ok(())
    })();
    if let Err(error) = result {
        cleanup_metadata_files(&metadata_entries);
        return Err(error);
    }

    let metadata_bytes: i64 = metadata_entry_sizes.iter().sum();
    let estimated_bytes = saturated_add(
        blob_bytes_total,
        saturated_add(metadata_bytes, blob_file_count.saturating_mul(1024)),
    );
    Ok(RustupRepositoryExportPlan {
        manifest,
        manifest_bytes,
        metadata_entries,
        blobs,
        versions,
        blob_bytes: blob_bytes_total,
        metadata_entry_sizes,
        estimated_bytes,
    })
}

/// 按导出器的切卷规则模拟计算卷数。
///
/// 首卷先写入 manifest 与 7 个元数据（头部只写一次），后续卷只装 blob；
/// 判据与 `should_roll_volume` 共用，因此预检卷数与真实产物一致。
pub(super) fn estimate_volume_count(
    manifest_bytes: &[u8],
    metadata_entry_sizes: &[i64],
    blobs: &[RustupRepositoryExportBlob],
    limit: i64,
) -> i64 {
    let limit = limit.max(1);
    let mut header_size = tar_entry_bytes(i64::try_from(manifest_bytes.len()).unwrap_or(i64::MAX));
    for size in metadata_entry_sizes {
        header_size = saturated_add(header_size, tar_entry_bytes(*size));
    }
    let mut current = header_size;
    let mut volumes = 1_i64;
    for blob in blobs {
        let entry_bytes = tar_entry_bytes(blob.size_bytes);
        if should_roll_volume(current, header_size, entry_bytes, limit) {
            volumes = volumes.saturating_add(1);
            current = 0;
            header_size = 0;
        }
        current = saturated_add(current, entry_bytes);
    }
    volumes
}

pub(super) fn resolve_manifest_source(
    storage: &LocalStorage,
    manifest_path: Option<&str>,
) -> Result<Option<PathBuf>, AppError> {
    let Some(raw) = manifest_path.map(str::trim).filter(|item| !item.is_empty()) else {
        return Ok(None);
    };
    let normalized = normalize_storage_path_for_lookup(raw)?;
    let source = storage.resolve(Path::new(&normalized))?;
    Ok(source.is_file().then_some(source))
}

pub(super) fn file_size(path: &Path) -> Result<i64, AppError> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok(i64::try_from(metadata.len()).unwrap_or(i64::MAX))
}

pub(super) type PreparedBundleFile = (RustupSnapshotBundleFile, Option<(String, PathBuf, i64)>);

pub(super) fn prepare_bundle_file(
    storage: &LocalStorage,
    file: &rustup_package_file::Model,
    snapshot_version: &str,
    downloaded_only: bool,
) -> Result<Option<PreparedBundleFile>, AppError> {
    let mut entry_path: Option<String> = None;
    let mut size_bytes: Option<i64> = None;
    let mut source_path: Option<PathBuf> = None;
    if let Some(storage_path) = file.storage_path.as_deref()
        && !storage_path.trim().is_empty()
    {
        {
            let normalized = normalize_storage_path_for_lookup(storage_path.trim())?;
            let source = storage.resolve(Path::new(&normalized))?;
            if source.is_file() {
                let unique = file.id.to_string();
                let blob_path = format!(
                    "{DIST_BLOB_PREFIX}{}/{}-{}",
                    safe_filename(snapshot_version),
                    safe_filename(&unique),
                    safe_filename(&file.file_name)
                );
                validate_v2_entry_path(&blob_path)?;
                size_bytes = Some(file_size(&source)?);
                entry_path = Some(blob_path);
                source_path = Some(source);
            }
        }
    }
    if entry_path.is_none() && downloaded_only {
        return Ok(None);
    }
    if entry_path.is_none() {
        size_bytes = Some(file.size_bytes);
    }
    let blob = match (entry_path.clone(), source_path) {
        (Some(entry), Some(source)) => Some((entry, source, size_bytes.unwrap_or_default())),
        _ => None,
    };
    Ok(Some((
        RustupSnapshotBundleFile {
            path: entry_path,
            package_name: file.package_name.clone(),
            component_kind: file.component_kind.clone(),
            host_triple: file.host_triple.clone(),
            target_triple: file.target_triple.clone(),
            file_name: file.file_name.clone(),
            upstream_url: file.upstream_url.clone(),
            storage_path: file.storage_path.clone(),
            sha256: file.sha256.clone(),
            size_bytes,
            available: Some(file.available),
            status: Some(file.status),
        },
        blob,
    )))
}

pub(super) fn build_chain_rules_by_release_date(
    bundles: &[SnapshotBundle],
    chain: &RustupVersionChainSelector,
) -> BTreeMap<String, Vec<RustupVersionChainRule>> {
    let mut rules: BTreeMap<String, Vec<RustupVersionChainRule>> = BTreeMap::new();
    for bundle in bundles {
        let Some(release_date) = bundle.snapshot.release_date.as_deref() else {
            continue;
        };
        rules
            .entry(release_date.to_owned())
            .or_insert_with(|| chain.rules_for(&bundle.snapshot.version));
    }
    rules
}

/// 缓存文件摘要表：存储相对路径 → (字节数, SHA-256)。
pub(super) type CacheDigests = HashMap<String, (i64, String)>;

/// 按后缀与版本链列出缓存根下的候选文件。
///
/// 预取摘要与收集 blob 共用这份筛选，避免两处条件漂移导致摘要漏算。
pub(super) fn list_cache_candidates(
    storage: &LocalStorage,
    cache_root: &Path,
    suffix: Option<&str>,
    rules_by_release_date: &BTreeMap<String, Vec<RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
) -> Result<Vec<(String, PathBuf, i64)>, AppError> {
    let root = storage.resolve(cache_root)?;
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut collected: Vec<(String, PathBuf, i64)> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            let path = entry.path();
            let metadata = entry
                .metadata()
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if let Some(suffix) = suffix
                && !file_name.ends_with(suffix)
            {
                continue;
            }
            let Some(storage_path) =
                cratestack_infra::storage_relative_slash_path(&path, &storage.root())
            else {
                continue;
            };
            let Some(relative) = cratestack_infra::storage_relative_slash_path(&path, &root) else {
                continue;
            };
            if !is_safe_relative_path(&relative) {
                continue;
            }
            if !is_cache_path_selected(&relative, rules_by_release_date, chain) {
                continue;
            }
            let size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
            collected.push((storage_path, path, size));
        }
    }
    collected.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(collected)
}

/// 收集缓存文件清单。
///
/// 摘要优先取自预取表（命中 mtime + size 记录时无需重读磁盘），
/// 未命中才现算，因此每个文件最多读一遍。
// 参数分别来自导出计划上下文与缓存预取记录，合并成结构体会在两个调用点各加一层包装。
#[allow(clippy::too_many_arguments)]
pub(super) fn collect_cache_files(
    storage: &LocalStorage,
    cache_root: &Path,
    entry_prefix: &str,
    suffix: Option<&str>,
    excluded: &HashSet<String>,
    rules_by_release_date: &BTreeMap<String, Vec<RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
    cache_digests: &CacheDigests,
) -> Result<Vec<RustupRepositoryCacheFile>, AppError> {
    let candidates =
        list_cache_candidates(storage, cache_root, suffix, rules_by_release_date, chain)?;
    let mut collected: Vec<RustupRepositoryCacheFile> = Vec::new();
    for (storage_path, path, size) in candidates {
        if excluded.contains(&storage_path) {
            continue;
        }
        let sha256 = match cache_digests.get(&storage_path) {
            Some((_, sha256)) => sha256.clone(),
            None => file_digest(&path)?.1,
        };
        collected.push(RustupRepositoryCacheFile {
            path: format!(
                "{entry_prefix}{}",
                cache_entry_relative(cache_root, &storage_path)
            ),
            storage_path,
            size_bytes: Some(size),
            sha256: Some(sha256),
        });
    }
    Ok(collected)
}

/// 由存储相对路径还原「相对缓存根」的部分，用于生成包内条目路径。
pub(super) fn cache_entry_relative(cache_root: &Path, storage_path: &str) -> String {
    let prefix = format!(
        "{}/",
        cache_root
            .to_string_lossy()
            .replace('\\', "/")
            .trim_matches('/')
    );
    storage_path
        .strip_prefix(&prefix)
        .unwrap_or(storage_path)
        .to_owned()
}

pub(super) fn is_cache_path_selected(
    relative: &str,
    rules_by_release_date: &BTreeMap<String, Vec<RustupVersionChainRule>>,
    chain: &RustupVersionChainSelector,
) -> bool {
    if !chain.has_selections() {
        return true;
    }
    let Some(remainder) = relative.strip_prefix("dist/") else {
        return true;
    };
    let Some((release_directory, rest)) = remainder.split_once('/') else {
        return true;
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest);
    if let Some(rules) = rules_by_release_date.get(release_directory) {
        return rules.iter().any(|rule| rule.includes_file_name(file_name));
    }
    if is_release_directory(release_directory) {
        return false;
    }
    if rules_by_release_date.is_empty() {
        return chain.selected_versions().iter().any(|version| {
            file_name.contains(version.as_str())
                && chain.includes_cache_file_name(version.as_str(), file_name)
        });
    }
    true
}

pub(super) fn is_release_directory(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 => *byte == b'-',
        _ => byte.is_ascii_digit(),
    })
}

pub(super) fn count_snapshot_manifest_bytes(
    storage: &LocalStorage,
    records: &[RustupRepositoryV2SnapshotRecord],
) -> Result<i64, AppError> {
    let mut total = 0_i64;
    for record in records {
        let Some(entry) = record.snapshot.manifest_entry.as_deref() else {
            continue;
        };
        if entry.trim().is_empty() {
            continue;
        }
        let Some(manifest_path) = record.snapshot.manifest_path.as_deref() else {
            continue;
        };
        if manifest_path.trim().is_empty() {
            continue;
        }
        let normalized = normalize_storage_path_for_lookup(manifest_path.trim())?;
        let source = storage.resolve(Path::new(&normalized))?;
        if source.is_file() {
            total = saturated_add(total, file_size(&source)?);
        }
    }
    Ok(total)
}

pub(super) fn count_cache_bytes(files: &[RustupRepositoryCacheFile]) -> i64 {
    files
        .iter()
        .map(|file| file.size_bytes.unwrap_or_default())
        .sum()
}

/// 只累计字节数、不落盘的写入器，供预检估算元数据压缩体积。
#[derive(Default)]
struct CountingWriter {
    len: i64,
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.len = self
            .len
            .saturating_add(i64::try_from(buf.len()).unwrap_or(i64::MAX));
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 按 JSONL 逐行写入压缩流，导出与预检共用，保证两者体积一致。
pub(super) fn write_metadata_records<T: Serialize>(
    encoder: &mut impl Write,
    records: &[T],
) -> Result<(), AppError> {
    for record in records {
        let line = serde_json::to_vec(record)
            .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))?;
        encoder
            .write_all(&line)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        encoder
            .write_all(b"\n")
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    }
    Ok(())
}

/// 预检：只计算元数据条目的压缩字节数，不创建临时文件。
pub(super) fn measure_metadata_file<T: Serialize>(records: &[T]) -> Result<i64, AppError> {
    let mut encoder =
        zstd::Encoder::new(CountingWriter::default(), ZSTD_METADATA_COMPRESSION_LEVEL)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    write_metadata_records(&mut encoder, records)?;
    let writer = encoder
        .finish()
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok(writer.len)
}

pub(super) fn write_metadata_file<T: Serialize>(
    storage: &LocalStorage,
    prefix: &str,
    entry_path: &str,
    records: &[T],
) -> Result<RustupExportMetadataFile, AppError> {
    let temp_dir = storage.resolve(Path::new(METADATA_TMP_DIRECTORY))?;
    std::fs::create_dir_all(&temp_dir)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    let temp_path = temp_dir.join(format!("{prefix}{}.jsonl.zst", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), AppError> {
        let file = std::fs::File::create(&temp_path)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let mut encoder = zstd::Encoder::new(file, ZSTD_METADATA_COMPRESSION_LEVEL)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        write_metadata_records(&mut encoder, records)?;
        encoder
            .finish()
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        Ok(())
    })();
    if let Err(error) = result {
        remove_metadata_file(&temp_path);
        return Err(error);
    }
    let size_bytes = file_size(&temp_path)?;
    Ok(RustupExportMetadataFile {
        entry_path: entry_path.to_owned(),
        temp_path,
        size_bytes,
    })
}

pub(super) fn cleanup_metadata_files(entries: &[RustupExportMetadataFile]) {
    for entry in entries {
        remove_metadata_file(&entry.temp_path);
    }
}

fn remove_metadata_file(path: &std::path::Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "清理 rustup 导出元数据临时文件失败");
    }
}

pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 导出计划查询失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
