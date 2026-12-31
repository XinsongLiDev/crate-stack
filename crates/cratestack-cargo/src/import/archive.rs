//! Cargo 仓库包（v2 ZIP）解析：集合清单、多卷清单、包打开与 crate 条目提取。

use super::*;

/// 多卷导入时从卷清单中读到的最小信息集。
#[derive(Debug, Clone)]
pub(super) struct ScannedMultiVolume {
    /// 清单声明的仓库编码。
    pub(super) repository_code: String,
    /// 清单生成时间。
    pub(super) created_at: DateTime<FixedOffset>,
    /// 卷条目，按卷序排列。
    pub(super) volumes: Vec<CargoRepositoryVolumeMetadata>,
}

/// 读取并校验多 registry 集合清单。
pub(super) fn read_export_set_manifest(
    path: &Path,
) -> Result<CargoRepositoryExportSetManifest, AppError> {
    let bytes = std::fs::read(path).map_err(io_error)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "集合清单超过允许的大小",
        ));
    }
    let manifest: CargoRepositoryExportSetManifest =
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "集合清单内容无法解析",
            )
        })?;
    if manifest.format != EXPORT_SET_FORMAT {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("集合清单格式必须为 {EXPORT_SET_FORMAT}"),
        ));
    }
    if manifest.version != EXPORT_SET_VERSION {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("集合清单版本必须为 {EXPORT_SET_VERSION}"),
        ));
    }
    if manifest.repositories.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "集合清单至少需要一个仓库条目",
        ));
    }
    if manifest.repositories.len() > MAX_REGISTRY_COUNT {
        return Err(AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            format!("集合清单仓库条目数超过上限 {MAX_REGISTRY_COUNT}"),
        ));
    }
    for (position, entry) in manifest.repositories.iter().enumerate() {
        let index = position.saturating_add(1);
        if normalize_registry_code(&entry.registry_code).is_err()
            || entry.file_name.trim().is_empty()
            || entry.size_bytes <= 0
            || !is_sha256(&entry.sha256)
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("集合清单第 {index} 个仓库条目不合法"),
            ));
        }
    }
    Ok(manifest)
}

/// 把上传的 zip 与集合清单条目配对：优先按原始文件名匹配，匹配不到时按清单顺序取，
/// 逐个校验字节数与 SHA-256。
pub(super) fn pair_set_bundles(
    manifest: &CargoRepositoryExportSetManifest,
    bundles: Vec<(String, PathBuf)>,
) -> Result<Vec<(CargoRepositoryExportSetEntry, PathBuf)>, AppError> {
    if manifest.repositories.len() != bundles.len() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!(
                "zip 数量与集合清单不一致：清单 {} 个，上传 {} 个",
                manifest.repositories.len(),
                bundles.len()
            ),
        ));
    }
    let mut remaining: Vec<Option<(String, PathBuf)>> = bundles.into_iter().map(Some).collect();
    let mut pairs = Vec::with_capacity(manifest.repositories.len());
    for entry in &manifest.repositories {
        // 优先按上传时的原始文件名配对：浏览器多选上传不保证顺序，
        // 名字对不上时才退回按清单顺序取下一个未占用的 zip。
        let position = remaining
            .iter()
            .position(|item| {
                matches!(item, Some((name, _)) if name.eq_ignore_ascii_case(&entry.file_name))
            })
            .or_else(|| remaining.iter().position(Option::is_some))
            .ok_or_else(|| {
                AppError::with_message(
                    ErrorCode::CargoRepositoryZipMissingEntry,
                    format!("集合包缺少 {} 的 zip 文件", entry.registry_code),
                )
            })?;
        let path = remaining[position]
            .take()
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?
            .1;
        let (size_bytes, sha256) = file_digest(&path)?;
        if size_bytes != entry.size_bytes || !sha256.eq_ignore_ascii_case(&entry.sha256) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!(
                    "{} 的 zip 与集合清单记录的字节数或摘要不一致",
                    entry.registry_code
                ),
            ));
        }
        pairs.push((entry.clone(), path));
    }
    Ok(pairs)
}
/// 读取并校验多卷清单（`*-manifest.json`）。
pub(super) fn read_multi_volume_manifest(path: &Path) -> Result<ScannedMultiVolume, AppError> {
    let bytes = std::fs::read(path).map_err(io_error)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let manifest: CargoRepositoryMultiVolumeManifest =
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "多卷清单内容无法解析",
            )
        })?;
    if manifest.format != MULTIVOLUME_FORMAT {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("多卷清单格式必须为 {MULTIVOLUME_FORMAT}"),
        ));
    }
    if manifest.version != MULTIVOLUME_VERSION {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("多卷清单版本必须为 {MULTIVOLUME_VERSION}"),
        ));
    }
    if manifest.volumes.is_empty() {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
    }
    if manifest.total_volumes != i32::try_from(manifest.volumes.len()).unwrap_or(i32::MAX) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "多卷清单 total_volumes 与 volumes 数量不一致",
        ));
    }
    for (position, volume) in manifest.volumes.iter().enumerate() {
        let expected_index = i32::try_from(position)
            .unwrap_or(i32::MAX)
            .saturating_add(1);
        if volume.volume_index != expected_index
            || volume.file_name.trim().is_empty()
            || volume.size_bytes <= 0
            || !is_sha256(&volume.sha256)
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("第 {expected_index} 卷的清单条目不合法"),
            ));
        }
    }
    Ok(ScannedMultiVolume {
        repository_code: manifest.repository_code,
        created_at: manifest.created_at,
        volumes: manifest.volumes,
    })
}

/// 校验卷文件字节数与 SHA-256 是否与清单一致。
pub(super) fn verify_volume_file(
    path: &Path,
    expected: &CargoRepositoryVolumeMetadata,
    index: i32,
) -> Result<(), AppError> {
    let (size_bytes, sha256) = file_digest(path)?;
    if size_bytes != expected.size_bytes || !sha256.eq_ignore_ascii_case(&expected.sha256) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("第 {index} 卷与清单记录的字节数或摘要不一致"),
        ));
    }
    Ok(())
}

/// 打开磁盘上的仓库包并解析清单。
pub(super) fn open_bundle(path: &Path) -> Result<ParsedBundle, AppError> {
    let mut reader = open_bundle_reader(path)?;
    read_bundle(&mut reader)
}

/// 以缓冲读取方式打开磁盘上的仓库包。
pub(super) fn open_bundle_reader(path: &Path) -> Result<BufReader<File>, AppError> {
    let file = File::open(path).map_err(io_error)?;
    Ok(BufReader::new(file))
}

/// 解析仓库包：清单、校验和与条目列表。
pub(super) fn read_bundle<R: Read + Seek>(reader: R) -> Result<ParsedBundle, AppError> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    if archive.is_empty() {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let manifest = read_manifest(&mut archive)?;
    let checksums = read_checksums(&mut archive)?;
    let crates_by_path = validate_manifest_crates(&manifest)?;
    let mut entries = Vec::new();
    for index in 2..archive.len() {
        let file = archive.by_index(index).map_err(zip_error)?;
        if file.is_dir() {
            continue;
        }
        let path = file.name().map_err(zip_error)?.into_owned();
        validate_safe_zip_entry_path(&path)?;
        entries.push(BundleZipEntry {
            index,
            path,
            stored: file.compression() == CompressionMethod::Stored,
        });
    }
    Ok(ParsedBundle {
        manifest,
        crates_by_path,
        checksums,
        entries,
    })
}

/// 读取并校验第一个条目 manifest.json。
pub(super) fn read_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<CargoRepositoryBundleManifest, AppError> {
    let file = archive.by_index(0).map_err(zip_error)?;
    let path = file.name().map_err(zip_error)?.into_owned();
    if file.is_dir() || path != MANIFEST_ENTRY {
        return Err(AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            "Cargo v2 仓库 zip 必须把 manifest.json 放在第一个条目",
        ));
    }
    validate_safe_zip_entry_path(&path)?;
    let mut buffer = Vec::new();
    let manifest_limit = u64::try_from(MAX_MANIFEST_BYTES)
        .map_err(|_| AppError::new(ErrorCode::CargoExportRegistryLimitExceeded))?
        .saturating_add(1);
    file.take(manifest_limit)
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if buffer.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    if buffer.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo 仓库 zip manifest 内容为空",
        ));
    }
    let manifest: CargoRepositoryBundleManifest =
        serde_json::from_slice(&buffer).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo 仓库 zip manifest 内容无法解析",
            )
            .with_source(error)
        })?;
    if manifest.format != CARGO_REPOSITORY_V2_FORMAT {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(manifest)
}

/// 读取并解析第二个条目 checksums.sha256。
pub(super) fn read_checksums<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<BTreeMap<String, String>, AppError> {
    if archive.len() < 2 {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let file = archive.by_index(1).map_err(zip_error)?;
    let path = file.name().map_err(zip_error)?.into_owned();
    if file.is_dir() || path != CHECKSUMS_ENTRY {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let mut buffer = Vec::new();
    let checksums_limit = u64::try_from(MAX_CHECKSUMS_BYTES)
        .map_err(|_| AppError::new(ErrorCode::CargoExportFileNameInvalid))?
        .saturating_add(1);
    file.take(checksums_limit)
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if buffer.len() > MAX_CHECKSUMS_BYTES {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let text = String::from_utf8(buffer)
        .map_err(|error| AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error))?;
    parse_checksums(&text)
}

/// 解析 checksums.sha256 文本。
pub(super) fn parse_checksums(text: &str) -> Result<BTreeMap<String, String>, AppError> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() < 66 {
            return Err(checksums_invalid());
        }
        let (sha, rest) = line.split_at(64);
        if !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(checksums_invalid());
        }
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.len() == rest.len() {
            return Err(checksums_invalid());
        }
        let path = trimmed.strip_prefix('*').unwrap_or(trimmed).trim();
        if path.is_empty() {
            return Err(checksums_invalid());
        }
        if map
            .insert(path.to_owned(), sha.to_ascii_lowercase())
            .is_some()
        {
            return Err(checksums_invalid());
        }
    }
    if map.is_empty() {
        return Err(checksums_invalid());
    }
    Ok(map)
}

/// 校验清单条目并建立路径索引。
pub(super) fn validate_manifest_crates(
    manifest: &CargoRepositoryBundleManifest,
) -> Result<BTreeMap<String, CargoRepositoryBundleCrate>, AppError> {
    let mut map = BTreeMap::new();
    for item in &manifest.crates {
        let complete = !item.path.trim().is_empty()
            && !item.name.trim().is_empty()
            && !item.version.trim().is_empty()
            && !item.file_name.trim().is_empty()
            && item.size_bytes > 0
            && is_sha256(&item.sha256);
        if !complete {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo 仓库 zip manifest crate 条目不完整",
            ));
        }
        validate_safe_zip_entry_path(&item.path)?;
        let file_name = safe_filename(Some(item.file_name.as_str()));
        if !file_name.ends_with(".crate") {
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        let expected = expected_bundle_path(&item.name, &item.version, &file_name);
        if expected != item.path {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo 仓库 zip manifest crate 路径与名称、版本或文件名不一致",
            ));
        }
        if map.insert(item.path.clone(), item.clone()).is_some() {
            return Err(AppError::with_message(
                ErrorCode::CargoOwnerLast,
                "Cargo 仓库 zip manifest 存在重复 crate 路径",
            ));
        }
    }
    Ok(map)
}

/// 记录一条被跳过的条目；能关联到清单声明时带上 crate 名称与版本。
pub(super) fn push_skipped(
    skipped: &mut Vec<CargoImportSkippedEntry>,
    path: &str,
    declared: Option<&CargoRepositoryBundleCrate>,
    reason: &str,
) {
    let (crate_name, crate_version) = match declared {
        Some(item) => (item.name.clone(), item.version.clone()),
        None => (String::new(), String::new()),
    };
    skipped.push(CargoImportSkippedEntry {
        path: path.to_owned(),
        crate_name,
        crate_version,
        reason: reason.to_owned(),
    });
}

/// 逐条校验并落盘 crate 条目。
///
/// `strict = true`（对应 `cargo.import.allow_partial = false`）时任一条目异常都会中断导入；
/// 默认非严格模式下，单条条目损坏只记录到 `skipped` 并继续处理后续条目。
pub(super) fn extract_crates<R: Read + Seek>(
    storage: &LocalStorage,
    reader: R,
    parsed: &ParsedBundle,
    registry: &str,
    skipped: &mut Vec<CargoImportSkippedEntry>,
    strict: bool,
) -> Result<Vec<PreparedCrate>, AppError> {
    let mut prepared = Vec::new();
    match extract_crates_inner(
        storage,
        reader,
        parsed,
        registry,
        skipped,
        strict,
        &mut prepared,
    ) {
        Ok(()) => Ok(prepared),
        Err(error) => {
            cleanup_owned_files(storage, &prepared);
            Err(error)
        }
    }
}

fn extract_crates_inner<R: Read + Seek>(
    storage: &LocalStorage,
    reader: R,
    parsed: &ParsedBundle,
    registry: &str,
    skipped: &mut Vec<CargoImportSkippedEntry>,
    strict: bool,
    prepared: &mut Vec<PreparedCrate>,
) -> Result<(), AppError> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &parsed.entries {
        if entry.path == MANIFEST_ENTRY || entry.path == CHECKSUMS_ENTRY {
            let error = AppError::with_message(
                ErrorCode::CargoOwnerLast,
                "Cargo 仓库 zip 存在重复的清单或校验和条目",
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &entry.path, None, SKIP_DUPLICATE_ENTRY);
            continue;
        }
        let Some(declared) = parsed.crates_by_path.get(&entry.path) else {
            let error = AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("Cargo 仓库 zip 存在未声明的条目: {}", entry.path),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &entry.path, None, SKIP_UNEXPECTED_ENTRY);
            continue;
        };
        if !entry.stored {
            if strict {
                return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
            }
            push_skipped(
                skipped,
                &entry.path,
                Some(declared),
                SKIP_COMPRESSION_INVALID,
            );
            continue;
        }
        if !seen.insert(entry.path.clone()) {
            let error = AppError::with_message(
                ErrorCode::CargoOwnerLast,
                format!("Cargo 仓库 zip 存在重复 crate 条目: {}", entry.path),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &entry.path, Some(declared), SKIP_DUPLICATE_ENTRY);
            continue;
        }
        match parsed.checksums.get(&entry.path) {
            Some(checksum) if checksum.eq_ignore_ascii_case(&declared.sha256) => {}
            Some(_) => {
                let error = AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!(
                        "checksums.sha256 与 manifest SHA-256 不一致: {}",
                        entry.path
                    ),
                );
                if strict {
                    return Err(error);
                }
                push_skipped(skipped, &entry.path, Some(declared), SKIP_CHECKSUM_MISMATCH);
                continue;
            }
            None => {
                let error = AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("checksums.sha256 缺少 manifest 条目: {}", entry.path),
                );
                if strict {
                    return Err(error);
                }
                push_skipped(skipped, &entry.path, Some(declared), SKIP_CHECKSUM_MISMATCH);
                continue;
            }
        }
        let file_name = safe_filename(Some(declared.file_name.as_str()));
        let relative_path = format!(
            "cargo/{registry}/imports/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        let mut file = archive.by_index(entry.index).map_err(zip_error)?;
        let expected_size = u64::try_from(declared.size_bytes).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "清单 sizeBytes 不能为负",
            )
        })?;
        let stored = match storage.save_verified(
            Path::new(&relative_path),
            &mut file,
            Some(expected_size),
            Some(&declared.sha256),
        ) {
            Ok(value) => value,
            Err(error) => {
                let checksum_mismatch = error.code() == ErrorCode::ProxyUpstreamInvalid;
                let error = map_verify_error(error);
                if strict {
                    return Err(error);
                }
                tracing::warn!(path = %entry.path, error = %error.message(), "Cargo 导入跳过摘要或大小校验失败的条目");
                let reason = if checksum_mismatch {
                    SKIP_CHECKSUM_MISMATCH
                } else {
                    SKIP_ENTRY_READ
                };
                push_skipped(skipped, &entry.path, Some(declared), reason);
                continue;
            }
        };
        let crate_path = storage.resolve(Path::new(&relative_path))?;
        let metadata = match read_metadata(&crate_path) {
            Ok(value) => value,
            Err(error) => {
                remove_quietly(storage, &relative_path);
                if strict {
                    return Err(error);
                }
                tracing::warn!(path = %entry.path, error = %error.message(), "Cargo 导入跳过元数据不可读的条目");
                push_skipped(
                    skipped,
                    &entry.path,
                    Some(declared),
                    SKIP_METADATA_UNREADABLE,
                );
                continue;
            }
        };
        if CargoIndexPath::normalize_crate_name(&metadata.name)
            != CargoIndexPath::normalize_crate_name(&declared.name)
            || metadata.version != declared.version
        {
            remove_quietly(storage, &relative_path);
            let error = AppError::new(ErrorCode::CargoExportFileNameInvalid);
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &entry.path, Some(declared), SKIP_METADATA_MISMATCH);
            continue;
        }
        let sha256 = stored.sha256.to_ascii_lowercase();
        let size_bytes = i64::try_from(stored.size).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo crate 文件大小超出范围",
            )
        })?;
        prepared.push(PreparedCrate {
            declared: declared.clone(),
            metadata,
            relative_path: relative_path.clone(),
            storage_path: relative_path,
            file_name,
            sha256: sha256.clone(),
            size_bytes,
            version_key: version_key(registry, &declared.name, &declared.version),
            new_artifact: true,
        });
    }
    Ok(())
}
