//! 仓库包与多卷包的写出、打包与错误映射。

use super::*;

use std::io::Read;

use sha2::Digest;

/// 边读取边计算 SHA-256，用于核对写出到 zip 的 crate 字节与清单一致。
struct HashingReader<R> {
    inner: R,
    hasher: sha2::Sha256,
    bytes: u64,
}

impl<R> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: <sha2::Sha256 as sha2::Digest>::new(),
            bytes: 0,
        }
    }

    fn finish(self) -> (u64, String) {
        (self.bytes, hex::encode(self.hasher.finalize()))
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        if read > 0 {
            self.hasher.update(&buf[..read]);
            self.bytes = self.bytes.saturating_add(read as u64);
        }
        Ok(read)
    }
}

pub(super) fn prepare_entries_with(
    storage: &LocalStorage,
    versions: &[crate_version::Model],
    strict: bool,
) -> Result<(Vec<BundleEntry>, i32), AppError> {
    let mut entries = Vec::new();
    let mut skipped_missing_count = 0_i32;
    for version in versions {
        let storage_path = normalize_optional(Some(version.storage_path.as_str()));
        let file_name = normalize_optional(Some(version.file_name.as_str()));
        let (Some(storage_path), Some(file_name)) = (storage_path, file_name) else {
            if strict {
                return Err(AppError::new(ErrorCode::CargoRepositoryExportFileMissing));
            }
            skipped_missing_count += 1;
            continue;
        };
        let resolved = storage.resolve(Path::new(&storage_path));
        let source_path = match resolved {
            Ok(path) => path,
            Err(_) if strict => {
                return Err(AppError::new(ErrorCode::CargoRepositoryExportFileMissing));
            }
            Err(_) => {
                skipped_missing_count += 1;
                continue;
            }
        };
        if !source_path.is_file() {
            if strict {
                return Err(AppError::new(ErrorCode::CargoRepositoryExportFileMissing));
            }
            skipped_missing_count += 1;
            continue;
        }
        let (size_bytes, sha256) = file_digest(&source_path)?;
        let size_changed = size_bytes != version.size_bytes;
        let digest_changed =
            !version.sha256.is_empty() && !version.sha256.eq_ignore_ascii_case(&sha256);
        if size_changed || digest_changed {
            if strict {
                return Err(AppError::new(ErrorCode::CargoRepositoryExportFileCorrupted));
            }
            skipped_missing_count += 1;
            continue;
        }
        let entry_path =
            expected_bundle_path(&version.crate_name, &version.crate_version, &file_name);
        entries.push(BundleEntry {
            source_path,
            entry_path: entry_path.clone(),
            crate_entry: CargoRepositoryBundleCrate {
                path: entry_path,
                name: version.crate_name.clone(),
                version: version.crate_version.clone(),
                file_name,
                size_bytes,
                sha256,
                yanked: version.yanked,
                published_at: version.published_at,
            },
        });
    }
    Ok((entries, skipped_missing_count))
}

/// 写出 v2 仓库包，返回字节数与 SHA-256。
pub(super) fn write_bundle(
    storage: &LocalStorage,
    relative_path: &str,
    file_name: &str,
    registry_code: &str,
    entries: &[BundleEntry],
) -> Result<(i64, String), AppError> {
    let export_path = storage.resolve(Path::new(relative_path))?;
    let parent = export_path
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
    std::fs::create_dir_all(parent).map_err(io_error)?;
    let temp_path = parent.join(format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4()));
    let result = write_bundle_inner(&temp_path, registry_code, entries);
    let (size_bytes, sha256) = match result {
        Ok(value) => value,
        Err(error) => {
            remove_file_quietly(&temp_path, "清理 Cargo 仓库包临时文件失败");
            return Err(error);
        }
    };
    if let Err(error) = std::fs::rename(&temp_path, &export_path) {
        remove_file_quietly(&temp_path, "清理 Cargo 仓库包临时文件失败");
        return Err(io_error(error));
    }
    Ok((size_bytes, sha256))
}

pub(super) fn write_bundle_inner(
    temp_path: &Path,
    registry_code: &str,
    entries: &[BundleEntry],
) -> Result<(i64, String), AppError> {
    let file = std::fs::File::create(temp_path).map_err(io_error)?;
    let mut zip = ZipWriter::new(HashingFile::new(file));
    let manifest = CargoRepositoryBundleManifest {
        format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
        repository_code: registry_code.to_owned(),
        created_at: cratestack_common::time::now().fixed_offset(),
        crates: entries
            .iter()
            .map(|entry| entry.crate_entry.clone())
            .collect(),
    };
    let manifest_bytes = serde_json::to_vec(&manifest).map_err(json_error)?;
    write_bytes_entry(&mut zip, MANIFEST_ENTRY, &manifest_bytes)?;
    let mut checksums = String::new();
    for entry in entries {
        checksums.push_str(&entry.crate_entry.sha256);
        checksums.push_str("  ");
        checksums.push_str(&entry.entry_path);
        checksums.push('\n');
    }
    write_bytes_entry(&mut zip, CHECKSUMS_ENTRY, checksums.as_bytes())?;
    for entry in entries {
        validate_safe_zip_entry_path(&entry.entry_path)?;
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file(entry.entry_path.clone(), options)
            .map_err(zip_error)?;
        let source = std::fs::File::open(&entry.source_path).map_err(io_error)?;
        let mut source = HashingReader::new(source);
        std::io::copy(&mut source, &mut zip).map_err(io_error)?;
        let (written_bytes, written_sha256) = source.finish();
        let expected_bytes = u64::try_from(entry.crate_entry.size_bytes).unwrap_or(u64::MAX);
        if written_bytes != expected_bytes
            || !entry
                .crate_entry
                .sha256
                .eq_ignore_ascii_case(&written_sha256)
        {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportFileCorrupted,
                format!("crate 文件在导出校验后发生变化: {}", entry.entry_path),
            ));
        }
    }
    let hashing = zip.finish().map_err(zip_error)?;
    let (file, size_bytes, sha256, trusted) = hashing.finish();
    file.sync_all().map_err(io_error)?;
    drop(file);
    if trusted {
        return Ok((size_bytes, sha256));
    }
    // 写入过程中发生过回退覆盖，增量摘要不再代表落盘内容，改为读盘复核。
    file_digest(temp_path)
}

/// 已写出的卷文件摘要（供清单与测试复用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WrittenVolume {
    pub(super) volume_index: i32,
    pub(super) file_name: String,
    pub(super) size_bytes: i64,
    pub(super) sha256: String,
    pub(super) crate_count: i32,
}

/// 多卷写出结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WrittenMultiVolume {
    pub(super) manifest_file_name: String,
    pub(super) manifest_size_bytes: i64,
    pub(super) manifest_sha256: String,
    pub(super) volumes: Vec<WrittenVolume>,
}

/// 写出多卷包与清单；任一步失败时回滚已发布的卷和清单。
pub(super) fn write_multi_volume_bundle(
    storage: &LocalStorage,
    prefix: &str,
    registry_code: &str,
    entries: &[BundleEntry],
    max_volume_size_bytes: i64,
) -> Result<WrittenMultiVolume, AppError> {
    let groups = plan_volume_groups(entries, max_volume_size_bytes);
    if groups.is_empty() {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let mut volumes: Vec<WrittenVolume> = Vec::new();
    for (offset, group) in groups.iter().enumerate() {
        let volume_index = match offset
            .checked_add(1)
            .and_then(|value| i32::try_from(value).ok())
        {
            Some(index) => index,
            None => {
                rollback_volumes(storage, &volumes);
                return Err(AppError::with_message(
                    ErrorCode::CargoExportRegistryLimitExceeded,
                    "导出卷数量超出范围",
                ));
            }
        };
        let file_name = volume_file_name(prefix, volume_index);
        let relative_path = format!("exports/{file_name}");
        let selected: Vec<BundleEntry> = group
            .iter()
            .filter_map(|index| entries.get(*index).cloned())
            .collect();
        let crate_count = match i32::try_from(selected.len()) {
            Ok(count) => count,
            Err(_) => {
                rollback_volumes(storage, &volumes);
                return Err(AppError::with_message(
                    ErrorCode::CargoExportRegistryLimitExceeded,
                    "单卷 crate 数量超出范围",
                ));
            }
        };
        let written = write_bundle(
            storage,
            &relative_path,
            &file_name,
            registry_code,
            &selected,
        );
        let (size_bytes, sha256) = match written {
            Ok(value) => value,
            Err(error) => {
                rollback_volumes(storage, &volumes);
                return Err(error);
            }
        };
        volumes.push(WrittenVolume {
            volume_index,
            file_name,
            size_bytes,
            sha256,
            crate_count,
        });
    }
    let manifest = CargoRepositoryMultiVolumeManifest {
        format: MULTIVOLUME_FORMAT.to_owned(),
        version: MULTIVOLUME_VERSION,
        repository_code: registry_code.to_owned(),
        created_at: cratestack_common::time::now().fixed_offset(),
        total_volumes: i32::try_from(volumes.len()).unwrap_or(i32::MAX),
        max_volume_size_bytes,
        crate_count: volumes.iter().map(|volume| volume.crate_count).sum(),
        volumes: volumes
            .iter()
            .map(|volume| CargoRepositoryVolumeMetadata {
                volume_index: volume.volume_index,
                file_name: volume.file_name.clone(),
                size_bytes: volume.size_bytes,
                sha256: volume.sha256.clone(),
                crate_count: volume.crate_count,
            })
            .collect(),
    };
    let manifest_file_name = multi_volume_manifest_file_name(prefix);
    let body = serde_json::to_vec(&manifest).map_err(json_error)?;
    let written = write_manifest_file(storage, &manifest_file_name, &body);
    match written {
        Ok((manifest_size_bytes, manifest_sha256)) => Ok(WrittenMultiVolume {
            manifest_file_name,
            manifest_size_bytes,
            manifest_sha256,
            volumes,
        }),
        Err(error) => {
            rollback_volumes(storage, &volumes);
            Err(error)
        }
    }
}

/// 回滚已经发布的卷文件。
pub(super) fn rollback_volumes(storage: &LocalStorage, volumes: &[WrittenVolume]) {
    for volume in volumes {
        if let Ok(path) = storage.resolve(Path::new(&format!("exports/{}", volume.file_name))) {
            remove_file_quietly(&path, "回滚 Cargo 导出分卷失败");
        }
    }
}

/// 在 `exports/` 下原子写出小清单文件，返回字节数与 SHA-256。
///
/// 写临时文件 → flush + fsync → 原子重命名；提交前掉电时最多留下一个残留临时文件，
/// 不会出现半截清单。Cargo 仓库包与多卷包、导出任务清单都走这里。
pub(crate) fn write_manifest_file(
    storage: &LocalStorage,
    file_name: &str,
    body: &[u8],
) -> Result<(i64, String), AppError> {
    let export_dir = storage.resolve(Path::new("exports"))?;
    std::fs::create_dir_all(&export_dir).map_err(io_error)?;
    let target = export_dir.join(file_name);
    let temp_path = export_dir.join(format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4()));
    let write_result = (|| -> Result<(), AppError> {
        let mut file = std::fs::File::create(&temp_path).map_err(io_error)?;
        file.write_all(body).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        Ok(())
    })();
    if let Err(error) = write_result {
        remove_file_quietly(&temp_path, "清理 Cargo 导出清单临时文件失败");
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp_path, &target) {
        remove_file_quietly(&temp_path, "清理 Cargo 导出清单临时文件失败");
        return Err(io_error(error));
    }
    file_digest(&target)
}

pub(super) fn write_bytes_entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    entry_path: &str,
    content: &[u8],
) -> Result<(), AppError> {
    validate_safe_zip_entry_path(entry_path)?;
    zip.start_file(entry_path.to_owned(), SimpleFileOptions::default())
        .map_err(zip_error)?;
    zip.write_all(content).map_err(io_error)?;
    Ok(())
}

pub(super) fn pack_bundle(
    storage: &LocalStorage,
    registry_code: &str,
    files: Vec<(String, PathBuf)>,
) -> Result<PackedBundle, AppError> {
    let work_dir = storage.resolve(Path::new(&format!(
        "tmp/cargo-pack-{}",
        uuid::Uuid::new_v4()
    )))?;
    std::fs::create_dir_all(&work_dir).map_err(io_error)?;
    let result = pack_bundle_inner(storage, registry_code, files, &work_dir);
    remove_dir_quietly(&work_dir, "清理 Cargo 打包临时目录失败");
    result
}

pub(super) fn pack_bundle_inner(
    storage: &LocalStorage,
    registry_code: &str,
    files: Vec<(String, PathBuf)>,
    work_dir: &Path,
) -> Result<PackedBundle, AppError> {
    let mut entries = Vec::new();
    let mut identities = BTreeSet::new();
    let mut skipped_files: Vec<String> = Vec::new();
    // 落盘用「序号-原名」，避免目录批量上传里的同名文件互相覆盖（先入包的条目还要用原文件写 zip）。
    for (position, (original_name, uploaded_path)) in files.into_iter().enumerate() {
        let original_name = safe_filename(Some(&original_name));
        if !original_name.to_ascii_lowercase().ends_with(".crate") {
            // 目录批量上传常会带上 README、索引等文件，逐个跳过而不是让整包失败。
            tracing::warn!(file = %original_name, "Cargo 打包跳过非 .crate 文件");
            skipped_files.push(format!("{original_name}: 不是 .crate 文件"));
            remove_file_quietly(&uploaded_path, "清理 Cargo 打包暂存文件失败");
            continue;
        }
        let source_path = work_dir.join(format!("{position}-{original_name}"));
        if let Err(error) = std::fs::rename(&uploaded_path, &source_path) {
            return Err(io_error(error));
        }
        let metadata = match crate::manifest::read_metadata(&source_path) {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(file = %original_name, error = %error.message(), "Cargo 打包跳过元数据不可读的 crate");
                remove_file_quietly(&source_path, "清理 Cargo 打包暂存文件失败");
                skipped_files.push(format!("{original_name}: crate 元数据无法解析"));
                continue;
            }
        };
        let expected_base = format!("{}-{}", metadata.name, metadata.version);
        let actual_base = original_name
            .strip_suffix(".crate")
            .unwrap_or(original_name.as_str());
        if actual_base != expected_base {
            tracing::warn!(
                file = %original_name,
                expected = %expected_base,
                "Cargo 打包跳过文件名与元数据不一致的 crate"
            );
            remove_file_quietly(&source_path, "清理 Cargo 打包暂存文件失败");
            skipped_files.push(format!("{original_name}: 文件名应为 {expected_base}.crate"));
            continue;
        }
        let identity = format!("{}\u{0}{}", metadata.name, metadata.version);
        if !identities.insert(identity) {
            tracing::warn!(name = %metadata.name, version = %metadata.version, "Cargo 打包跳过重复 crate");
            remove_file_quietly(&source_path, "清理 Cargo 打包暂存文件失败");
            skipped_files.push(format!(
                "{original_name}: 与已有条目重复（{} {}）",
                metadata.name, metadata.version
            ));
            continue;
        }
        let (size_bytes, sha256) = file_digest(&source_path)?;
        let entry_path = expected_bundle_path(&metadata.name, &metadata.version, &original_name);
        entries.push(BundleEntry {
            source_path,
            entry_path: entry_path.clone(),
            crate_entry: CargoRepositoryBundleCrate {
                path: entry_path,
                name: metadata.name.clone(),
                version: metadata.version.clone(),
                file_name: original_name,
                size_bytes,
                sha256,
                // 打包输入是散装 .crate 文件，文件本身不携带 yank 状态与发布时间。
                yanked: false,
                published_at: None,
            },
        });
    }
    if entries.is_empty() {
        let detail = if skipped_files.is_empty() {
            String::new()
        } else {
            format!("（已跳过 {} 个文件）", skipped_files.len())
        };
        return Err(AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            format!("没有可打包的 .crate 文件{detail}"),
        ));
    }
    let file_name = bundle_file_name(registry_code, cratestack_common::time::now());
    let relative_path = format!("exports/{file_name}");
    let crate_count = i32::try_from(entries.len()).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            "导出的 crate 数量超出范围",
        )
    })?;
    let (size_bytes, _sha256) =
        write_bundle(storage, &relative_path, &file_name, registry_code, &entries)?;
    let skipped_count = i32::try_from(skipped_files.len()).unwrap_or(i32::MAX);
    if !skipped_files.is_empty() {
        tracing::warn!(
            skipped = skipped_count,
            packed = crate_count,
            "Cargo 打包存在被跳过的文件"
        );
    }
    Ok(PackedBundle {
        relative_path,
        file_name,
        size_bytes,
        crate_count,
        skipped_count,
        skipped_files,
    })
}

pub(super) fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包文件操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包清单序列化失败");
    AppError::from(ErrorCode::CargoExportJsonInvalid).with_source(error)
}

pub(super) fn zip_error(error: zip::result::ZipError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包 zip 写入失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包后台任务失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn remove_file_quietly(path: &Path, message: &str) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "{message}");
    }
}

fn remove_dir_quietly(path: &Path, message: &str) {
    if let Err(error) = std::fs::remove_dir_all(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "{message}");
    }
}
