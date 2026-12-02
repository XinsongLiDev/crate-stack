//! Cargo 仓库包（v2 ZIP）导出与打包。

use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use rsp_infra::storage::{ExportCapacityGuard, ExportCapacityLease, LocalStorage};

use crate::registry::normalize_registry_code;

/// 导出包元数据的预留字节数（清单与校验和条目）。
pub const EXPORT_METADATA_RESERVE_BYTES: i64 = 1024 * 1024;

/// Cargo 仓库包格式标识。
pub const CARGO_REPOSITORY_V2_FORMAT: &str = "rust-rsp-cargo-repository-v2";
/// 仓库包内清单条目名。
pub const MANIFEST_ENTRY: &str = "manifest.json";
/// 仓库包内校验和条目名。
pub const CHECKSUMS_ENTRY: &str = "checksums.sha256";
/// 清单最大读取字节数。
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;
/// crate 制品类型（Cargo crate）。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// crate 内容类型。
pub const CRATE_CONTENT_TYPE: &str = "application/gzip";
/// 导出包内容类型。
pub const BUNDLE_CONTENT_TYPE: &str = "application/octet-stream";

/// Cargo 仓库包清单。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryBundleManifest {
    /// 格式标识，固定为 [`CARGO_REPOSITORY_V2_FORMAT`]。
    pub format: String,
    /// 仓库编码。
    pub repository_code: String,
    /// 生成时间。
    pub created_at: DateTime<FixedOffset>,
    /// crate 条目列表。
    pub crates: Vec<CargoRepositoryBundleCrate>,
}

/// 清单中的单个 crate 条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryBundleCrate {
    /// zip 内相对路径。
    pub path: String,
    /// crate 名称。
    pub name: String,
    /// crate 版本。
    pub version: String,
    /// 文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 文件 SHA-256。
    pub sha256: String,
}

/// 导出筛选条件。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CargoRepositoryExportSelection {
    /// 仓库编码，空白时按 hosted 处理。
    pub registry_code: Option<String>,
    /// crate 名称精确筛选。
    pub package_name: Option<String>,
    /// crate 版本精确筛选。
    pub package_version: Option<String>,
    /// 版本来源筛选。
    pub source: Option<i32>,
    /// 严格模式，缺省为 true。
    pub strict: Option<bool>,
}

/// 导出包生成结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryExportBundleResult {
    /// 相对存储路径。
    pub relative_path: String,
    /// 文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 文件 SHA-256。
    pub sha256: String,
    /// 导出的 crate 数量。
    pub crate_count: i32,
    /// 宽松模式下跳过的缺失文件数量。
    pub skipped_missing_count: i32,
    /// 仓库编码。
    pub registry_code: String,
}

/// 内存中已就绪的导出包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedBundle {
    /// 相对存储路径。
    pub relative_path: String,
    /// 文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// crate 数量。
    pub crate_count: i32,
}

/// 规整导出筛选条件。
pub fn normalize_selection(
    selection: CargoRepositoryExportSelection,
) -> Result<CargoRepositoryExportSelection, AppError> {
    let registry_code = normalize_registry_code(selection.registry_code.as_deref().unwrap_or(""))?;
    let package_name = normalize_optional(selection.package_name.as_deref());
    let package_version = normalize_optional(selection.package_version.as_deref());
    if let Some(source) = selection.source
        && !is_valid_version_source(source)
    {
        return Err(AppError::new(ErrorCode::CargoRepositoryExportSourceInvalid));
    }
    Ok(CargoRepositoryExportSelection {
        registry_code: Some(registry_code),
        package_name,
        package_version,
        source: selection.source,
        strict: Some(selection.strict.unwrap_or(true)),
    })
}

/// 判断版本来源 code 是否合法。
pub fn is_valid_version_source(code: i32) -> bool {
    matches!(code, 1..=6)
}

/// 规整可选文本，空白视为缺失。
pub fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 从原始文件名中取安全文件名。
pub fn safe_filename(original: Option<&str>) -> String {
    let Some(original) = normalize_optional(original) else {
        return "upload.crate".to_owned();
    };
    let replaced = original.replace('\\', "/");
    let name = replaced.rsplit('/').next().unwrap_or("upload.crate").trim();
    if name.is_empty() {
        "upload.crate".to_owned()
    } else {
        name.to_owned()
    }
}

/// 把任意文本规整为 zip 路径片段。
pub fn safe_zip_path_segment(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return value.to_owned();
    }
    trimmed
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// 校验 zip 条目路径安全。
pub fn validate_safe_zip_entry_path(entry_path: &str) -> Result<(), AppError> {
    let invalid = entry_path.trim().is_empty()
        || entry_path.contains('\\')
        || entry_path.contains(':')
        || entry_path.starts_with('/')
        || entry_path == "."
        || entry_path == ".."
        || entry_path.starts_with("../")
        || entry_path.contains("/../")
        || entry_path.ends_with("/..")
        || entry_path.contains("//");
    if invalid {
        return Err(AppError::new(ErrorCode::ZipEntryPathInvalid));
    }
    Ok(())
}

/// 计算清单声明的 zip 内路径。
pub fn expected_bundle_path(crate_name: &str, crate_version: &str, file_name: &str) -> String {
    format!(
        "crates/{}/{}/{}",
        safe_zip_path_segment(crate_name),
        safe_zip_path_segment(crate_version),
        file_name
    )
}

/// 构造导出包文件名。
pub fn bundle_file_name(registry_code: &str, now: DateTime<Utc>) -> String {
    format!(
        "rust-rsp-cargo-{}-{}-{}.zip",
        registry_code,
        now.format("%Y%m%d%H%M%S"),
        uuid::Uuid::new_v4()
    )
}

/// 计算文件 SHA-256 与字节数。
pub fn file_digest(path: &Path) -> Result<(i64, String), AppError> {
    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    let mut size = 0_i64;
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as i64;
    }
    Ok((size, hex::encode(hasher.finalize())))
}

/// 在写入过程中同步计算 SHA-256 与字节数，并把 Seek 委托给底层文件。
struct HashingFile {
    file: std::fs::File,
    hasher: Sha256,
    size: i64,
}

impl HashingFile {
    fn new(file: std::fs::File) -> Self {
        Self {
            file,
            hasher: Sha256::new(),
            size: 0,
        }
    }

    fn finish(self) -> (std::fs::File, i64, String) {
        let digest = hex::encode(self.hasher.finalize());
        (self.file, self.size, digest)
    }
}

impl Write for HashingFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.size += written as i64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for HashingFile {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }
}

/// 已解析的磁盘 crate 条目。
#[derive(Debug, Clone)]
pub struct BundleEntry {
    /// 源文件绝对路径。
    pub source_path: PathBuf,
    /// zip 内路径。
    pub entry_path: String,
    /// 清单条目。
    pub crate_entry: CargoRepositoryBundleCrate,
}

/// Cargo 仓库包导出服务。
#[derive(Debug, Clone)]
pub struct CargoRepositoryExportService {
    db: DatabaseConnection,
    storage: LocalStorage,
    capacity: Arc<ExportCapacityGuard>,
}

impl CargoRepositoryExportService {
    /// 创建导出服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        capacity: Arc<ExportCapacityGuard>,
    ) -> Self {
        Self {
            db,
            storage,
            capacity,
        }
    }

    /// 依据全局配置创建导出服务。
    pub fn from_config(db: DatabaseConnection, storage: LocalStorage, config: &Config) -> Self {
        Self::new(db, storage, ExportCapacityGuard::from_config(config))
    }

    /// 申请导出容量租约，租约在导出结束时释放。
    fn acquire_capacity(&self, estimated_bytes: i64) -> Result<ExportCapacityLease, AppError> {
        let export_dir = self
            .storage
            .resolve(Path::new(rsp_infra::storage::retention::EXPORT_DIRECTORY))?;
        self.capacity.acquire(&export_dir, estimated_bytes)
    }

    /// 按筛选条件生成 v2 仓库包。
    pub async fn create_bundle(
        &self,
        selection: CargoRepositoryExportSelection,
    ) -> Result<CargoRepositoryExportBundleResult, AppError> {
        let selection = normalize_selection(selection)?;
        let registry_code = selection.registry_code.clone().unwrap_or_default();
        let mut query = VersionEntity::find()
            .filter(VersionColumn::RegistryCode.eq(registry_code.clone()))
            .order_by_asc(VersionColumn::CrateName)
            .order_by_asc(VersionColumn::CrateVersion);
        if let Some(package_name) = selection.package_name.as_deref() {
            query = query.filter(VersionColumn::CrateName.eq(package_name));
        }
        if let Some(package_version) = selection.package_version.as_deref() {
            query = query.filter(VersionColumn::CrateVersion.eq(package_version));
        }
        if let Some(source) = selection.source {
            query = query.filter(VersionColumn::Source.eq(source));
        }
        let versions = query.all(&self.db).await.map_err(map_db_error)?;
        if versions.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportEmpty,
                "没有匹配导出条件的 Cargo crate",
            ));
        }
        let strict = selection.strict.unwrap_or(true);
        let (entries, skipped_missing_count) = self.prepare_entries(&versions, strict)?;
        if entries.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportEmpty,
                "所有匹配的 Cargo crate 文件均缺失，无法生成导出包",
            ));
        }
        let estimated_bytes = entries
            .iter()
            .fold(EXPORT_METADATA_RESERVE_BYTES, |total, entry| {
                total.saturating_add(entry.crate_entry.size_bytes)
            });
        let lease = self.acquire_capacity(estimated_bytes)?;
        let file_name = bundle_file_name(&registry_code, Utc::now());
        let relative_path = format!("exports/{file_name}");
        let crate_count = entries.len() as i32;
        let (size_bytes, sha256) = {
            let entries = entries.clone();
            let storage = self.storage.clone();
            let registry = registry_code.clone();
            let file_name = file_name.clone();
            let relative = relative_path.clone();
            tokio::task::spawn_blocking(move || {
                write_bundle(&storage, &relative, &file_name, &registry, &entries)
            })
            .await
            .map_err(join_error)??
        };
        drop(lease);
        Ok(CargoRepositoryExportBundleResult {
            relative_path,
            file_name,
            size_bytes,
            sha256,
            crate_count,
            skipped_missing_count,
            registry_code,
        })
    }

    /// 把用户上传的 `.crate` 文件打包为 v2 仓库包。
    ///
    /// `files` 每项是（原始文件名，已落盘的临时文件路径）。文件由调用方流式写入，
    /// 服务内部只持有路径，避免大包上传时把全部字节读入内存。
    pub async fn pack(
        &self,
        registry_code: Option<&str>,
        files: Vec<(String, PathBuf)>,
    ) -> Result<PackedBundle, AppError> {
        let registry_code = normalize_registry_code(registry_code.unwrap_or(""))?;
        if files.is_empty() {
            return Err(AppError::new(ErrorCode::CargoRepositoryPackEmpty));
        }
        let mut estimated_bytes = EXPORT_METADATA_RESERVE_BYTES;
        for (_, path) in &files {
            let len = std::fs::metadata(path).map_err(io_error)?.len();
            estimated_bytes =
                estimated_bytes.saturating_add(i64::try_from(len).unwrap_or(i64::MAX));
        }
        let lease = self.acquire_capacity(estimated_bytes)?;
        let storage = self.storage.clone();
        let registry = registry_code.clone();
        let result = tokio::task::spawn_blocking(move || pack_bundle(&storage, &registry, files))
            .await
            .map_err(join_error)?;
        drop(lease);
        result
    }

    fn prepare_entries(
        &self,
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
            let resolved = self.storage.resolve(Path::new(&storage_path));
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
                },
            });
        }
        Ok((entries, skipped_missing_count))
    }
}

/// 写出 v2 仓库包，返回字节数与 SHA-256。
fn write_bundle(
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
            let _ = std::fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    if let Err(error) = std::fs::rename(&temp_path, &export_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(io_error(error));
    }
    Ok((size_bytes, sha256))
}

fn write_bundle_inner(
    temp_path: &Path,
    registry_code: &str,
    entries: &[BundleEntry],
) -> Result<(i64, String), AppError> {
    let file = std::fs::File::create(temp_path).map_err(io_error)?;
    let mut zip = ZipWriter::new(HashingFile::new(file));
    let manifest = CargoRepositoryBundleManifest {
        format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
        repository_code: registry_code.to_owned(),
        created_at: Utc::now().fixed_offset(),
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
        let mut source = std::fs::File::open(&entry.source_path).map_err(io_error)?;
        std::io::copy(&mut source, &mut zip).map_err(io_error)?;
    }
    let hashing = zip.finish().map_err(zip_error)?;
    let (file, size_bytes, sha256) = hashing.finish();
    file.sync_all().map_err(io_error)?;
    Ok((size_bytes, sha256))
}

fn write_bytes_entry<W: Write + Seek>(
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

fn pack_bundle(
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
    let _ = std::fs::remove_dir_all(&work_dir);
    result
}

fn pack_bundle_inner(
    storage: &LocalStorage,
    registry_code: &str,
    files: Vec<(String, PathBuf)>,
    work_dir: &Path,
) -> Result<PackedBundle, AppError> {
    let mut entries = Vec::new();
    let mut identities = BTreeSet::new();
    for (original_name, uploaded_path) in files {
        let original_name = safe_filename(Some(&original_name));
        if !original_name.to_ascii_lowercase().ends_with(".crate") {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryPackFileInvalid,
                format!("只支持 .crate 文件: {original_name}"),
            ));
        }
        let source_path = work_dir.join(&original_name);
        std::fs::rename(&uploaded_path, &source_path).map_err(io_error)?;
        let metadata = crate::manifest::read_metadata(&source_path)?;
        let expected_base = format!("{}-{}", metadata.name, metadata.version);
        let actual_base = original_name
            .strip_suffix(".crate")
            .unwrap_or(original_name.as_str());
        if actual_base != expected_base {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryPackFileInvalid,
                format!("文件名与 crate 元数据不一致，应为 {expected_base}.crate: {original_name}"),
            ));
        }
        let identity = format!("{}\u{0}{}", metadata.name, metadata.version);
        if !identities.insert(identity) {
            tracing::warn!(name = %metadata.name, version = %metadata.version, "Cargo 打包跳过重复 crate");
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
            },
        });
    }
    if entries.is_empty() {
        return Err(AppError::new(ErrorCode::CargoRepositoryPackEmpty));
    }
    let file_name = bundle_file_name(registry_code, Utc::now());
    let relative_path = format!("exports/{file_name}");
    let crate_count = entries.len() as i32;
    let (size_bytes, _sha256) =
        write_bundle(storage, &relative_path, &file_name, registry_code, &entries)?;
    Ok(PackedBundle {
        relative_path,
        file_name,
        size_bytes,
        crate_count,
    })
}

fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包文件操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn json_error(error: serde_json::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包清单序列化失败");
    AppError::from(ErrorCode::CargoExportJsonInvalid).with_source(error)
}

fn zip_error(error: zip::result::ZipError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包 zip 写入失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包后台任务失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_segment_replaces_unsafe_characters() {
        assert_eq!(safe_zip_path_segment("serde/json"), "serde_json");
        assert_eq!(safe_zip_path_segment("a b"), "a_b");
        assert_eq!(safe_zip_path_segment("1.0.0"), "1.0.0");
    }

    #[test]
    fn safe_filename_strips_directories() {
        assert_eq!(
            safe_filename(Some("dir/demo-1.0.0.crate")),
            "demo-1.0.0.crate"
        );
        assert_eq!(safe_filename(None), "upload.crate");
    }

    #[test]
    fn unsafe_entry_paths_are_rejected() {
        assert!(validate_safe_zip_entry_path("crates/demo/1.0.0/demo-1.0.0.crate").is_ok());
        assert!(validate_safe_zip_entry_path("../evil").is_err());
        assert!(validate_safe_zip_entry_path("a//b").is_err());
        assert!(validate_safe_zip_entry_path("C:/x").is_err());
    }

    #[test]
    fn bundle_path_uses_safe_segments() {
        assert_eq!(
            expected_bundle_path("demo", "1.0.0", "demo-1.0.0.crate"),
            "crates/demo/1.0.0/demo-1.0.0.crate"
        );
    }

    #[test]
    fn selection_defaults_to_strict_hosted() {
        let selection = normalize_selection(CargoRepositoryExportSelection::default())
            .expect("默认筛选条件应合法");
        assert_eq!(selection.registry_code.as_deref(), Some("hosted"));
        assert_eq!(selection.strict, Some(true));
    }

    #[test]
    fn unknown_source_is_rejected() {
        let selection = CargoRepositoryExportSelection {
            source: Some(9),
            ..Default::default()
        };
        assert!(normalize_selection(selection).is_err());
    }
}
