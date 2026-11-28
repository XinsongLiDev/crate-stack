//! Cargo 仓库包（v2 ZIP）导入与完整性分析。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipArchive};

use rsp_common::{AppError, ErrorCode};
use rsp_config::CargoImportConfig;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use rsp_infra::storage::LocalStorage;

use crate::bundle::{
    ARTIFACT_KIND_CARGO_CRATE, CARGO_REPOSITORY_V2_FORMAT, CHECKSUMS_ENTRY, CRATE_CONTENT_TYPE,
    CargoRepositoryBundleCrate, CargoRepositoryBundleManifest, MANIFEST_ENTRY, MAX_MANIFEST_BYTES,
    expected_bundle_path, safe_filename, validate_safe_zip_entry_path,
};
use crate::index::CargoIndexPath;
use crate::manifest::{CrateMetadata, read_metadata};
use crate::model::CargoIndexDependency;
use crate::registry::normalize_registry_code;
use crate::semver_req;

/// 导入制品来源：命令行上传。
pub const ARTIFACT_SOURCE_CLI_UPLOAD: i32 = 2;
/// 导入 crate 版本来源：命令行上传。
pub const CRATE_VERSION_SOURCE_CLI_UPLOAD: i32 = 3;
/// checksums.sha256 最大读取字节数。
pub const MAX_CHECKSUMS_BYTES: usize = 64 * 1024 * 1024;
/// 单次 IN 查询的分片大小。
const QUERY_CHUNK: usize = 500;
/// 缺少 .crate 文件的原因文案。
const MISSING_FILE_REASON: &str = "manifest 声明但离线包中缺少 .crate 文件";
/// 外部 registry 依赖的判定文案。
const EXTERNAL_REGISTRY_REASON: &str = "依赖指定外部 registry，无法在当前 registry 内自动判定";
/// 无法解析版本约束的判定文案。
const UNPARSED_REQUIREMENT_REASON: &str = "版本约束无法自动解析";

/// 导入时被跳过的元数据条目（manifest 声明但缺少文件）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoImportMetadataOnlyEntry {
    /// registry 编码。
    pub registry_code: String,
    /// crate 名称。
    pub crate_name: String,
    /// crate 版本。
    pub crate_version: String,
    /// crate 文件 SHA-256。
    pub sha256: String,
    /// 跳过原因。
    pub reason: String,
}

/// 导入后缺失的依赖。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoImportMissingDependency {
    /// registry 编码。
    pub registry_code: String,
    /// 发起依赖的 crate 名称。
    pub crate_name: String,
    /// 发起依赖的 crate 版本。
    pub crate_version: String,
    /// 依赖名称（已归一化为小写）。
    pub dependency_name: String,
    /// 依赖版本约束。
    pub requirement: String,
    /// 依赖类型：normal/dev/build。
    pub kind: String,
    /// 依赖目标平台。
    pub target: Option<String>,
    /// 是否为可选依赖。
    pub optional: bool,
}

/// 导入后无法自动判定的依赖。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoImportUnresolvedDependency {
    /// registry 编码。
    pub registry_code: String,
    /// 发起依赖的 crate 名称。
    pub crate_name: String,
    /// 发起依赖的 crate 版本。
    pub crate_version: String,
    /// 依赖名称（已归一化为小写）。
    pub dependency_name: String,
    /// 依赖版本约束。
    pub requirement: String,
    /// 依赖类型：normal/dev/build。
    pub kind: String,
    /// 依赖目标平台。
    pub target: Option<String>,
    /// 是否为可选依赖。
    pub optional: bool,
    /// 无法判定的原因。
    pub reason: String,
}

/// 导入完整性报告。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoImportCompletenessReport {
    /// registry 编码。
    pub registry_code: String,
    /// 参与检查的 crate 版本数。
    pub checked_versions: i64,
    /// 仅元数据跳过的条目数。
    pub metadata_only_skipped: i64,
    /// 缺失依赖数。
    pub missing_dependency_count: i64,
    /// 无法判定依赖数。
    pub unresolved_dependency_count: i64,
    /// 仅元数据条目明细。
    pub metadata_only_entries: Vec<CargoImportMetadataOnlyEntry>,
    /// 缺失依赖明细。
    pub missing_dependencies: Vec<CargoImportMissingDependency>,
    /// 无法判定依赖明细。
    pub unresolved_dependencies: Vec<CargoImportUnresolvedDependency>,
}

/// 仓库包导入结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactImportResponse {
    /// 新增 crate 版本数。
    pub imported: i64,
    /// 跳过数（同版本同摘要）。
    pub skipped: i64,
    /// 冲突数（同版本不同摘要）。
    pub conflicts: i64,
    /// 完整性报告。
    pub completeness: CargoImportCompletenessReport,
}

/// 仓库级导入结果，对齐 Java `RepositoryImportResponse`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryImportResult {
    /// 仓库类型稳定 code：Cargo=1、rustup=2。
    pub repository_kind: i32,
    /// 新增数量；Cargo 表示制品数量。
    pub imported: i64,
    /// 跳过数量。
    pub skipped: i64,
    /// 同版本不同内容的冲突数量。
    pub conflicts: i64,
    /// rustup 快照数量；Cargo 固定为 0。
    pub snapshots: i64,
    /// Cargo 导入完整性报告。
    pub completeness: CargoImportCompletenessReport,
}

impl RepositoryImportResult {
    /// 由 Cargo 仓库包导入结果构造仓库级导入结果。
    pub fn from_cargo(response: ArtifactImportResponse) -> Self {
        Self {
            repository_kind: 1,
            imported: response.imported,
            skipped: response.skipped,
            conflicts: response.conflicts,
            snapshots: 0,
            completeness: response.completeness,
        }
    }
}

/// 已登记的制品引用。
#[derive(Debug, Clone)]
struct ArtifactRef {
    /// 存储相对路径。
    storage_path: String,
    /// 原始文件名。
    file_name: String,
}

/// zip 内的 crate 条目。
#[derive(Debug, Clone)]
struct BundleZipEntry {
    /// 条目下标。
    index: usize,
    /// 条目路径。
    path: String,
    /// 是否为 STORED 方式。
    stored: bool,
}

/// 解析后的仓库包。
#[derive(Debug, Clone)]
struct ParsedBundle {
    /// 清单。
    manifest: CargoRepositoryBundleManifest,
    /// 按路径索引的清单条目。
    crates_by_path: BTreeMap<String, CargoRepositoryBundleCrate>,
    /// 校验和表：路径 -> 小写 SHA-256。
    checksums: BTreeMap<String, String>,
    /// zip 条目列表（不含前两个清单条目与目录）。
    entries: Vec<BundleZipEntry>,
}

/// 已完成落盘与元数据校验的 crate。
#[derive(Debug, Clone)]
struct PreparedCrate {
    /// 清单条目。
    declared: CargoRepositoryBundleCrate,
    /// crate 元数据。
    metadata: CrateMetadata,
    /// 新写入文件的相对路径。
    relative_path: String,
    /// 落库使用的存储相对路径。
    storage_path: String,
    /// 落库使用的文件名。
    file_name: String,
    /// crate 文件 SHA-256（小写）。
    sha256: String,
    /// crate 文件字节数。
    size_bytes: i64,
    /// 版本唯一键。
    version_key: String,
    /// 是否需要新建制品记录。
    new_artifact: bool,
}

/// Cargo 仓库包导入服务。
pub struct CargoRepositoryImportService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: CargoImportConfig,
}

impl CargoRepositoryImportService {
    /// 构造导入服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: CargoImportConfig) -> Self {
        Self {
            db,
            storage,
            config,
        }
    }

    /// 导入 Cargo 仓库包（v2 ZIP 字节流）。
    pub async fn import_bundle(
        &self,
        bytes: Vec<u8>,
        registry_code: &str,
    ) -> Result<ArtifactImportResponse, AppError> {
        let bytes = std::sync::Arc::new(bytes);
        let parsed = {
            let bytes = bytes.clone();
            tokio::task::spawn_blocking(move || read_bundle(Cursor::new(bytes.as_slice())))
                .await
                .map_err(join_error)??
        };
        let registry = resolve_registry(registry_code, &parsed.manifest)?;
        let prepared = {
            let storage = self.storage.clone();
            let parsed = parsed.clone();
            let bytes = bytes.clone();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || {
                extract_crates(&storage, Cursor::new(bytes.as_slice()), &parsed, &registry)
            })
            .await
            .map_err(join_error)??
        };
        self.import_prepared(parsed, prepared, registry_code).await
    }

    /// 从磁盘上的 Cargo 仓库包导入，避免把整包读入内存。
    pub async fn import_bundle_from_path(
        &self,
        path: PathBuf,
        registry_code: &str,
    ) -> Result<ArtifactImportResponse, AppError> {
        let parsed = {
            let path = path.clone();
            tokio::task::spawn_blocking(move || open_bundle(&path))
                .await
                .map_err(join_error)??
        };
        let registry = resolve_registry(registry_code, &parsed.manifest)?;
        let prepared = {
            let storage = self.storage.clone();
            let parsed = parsed.clone();
            let path = path.clone();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || {
                let mut reader = open_bundle_reader(&path)?;
                extract_crates(&storage, &mut reader, &parsed, &registry)
            })
            .await
            .map_err(join_error)??
        };
        self.import_prepared(parsed, prepared, registry_code).await
    }

    async fn import_prepared(
        &self,
        parsed: ParsedBundle,
        prepared: Vec<PreparedCrate>,
        registry_code: &str,
    ) -> Result<ArtifactImportResponse, AppError> {
        let registry = resolve_registry(registry_code, &parsed.manifest)?;
        let mut artifacts = self.preload_artifacts(&parsed).await?;
        let mut versions = self.preload_versions(&registry, &parsed).await?;

        let batch_size = self.config.batch_size.max(1) as usize;
        let mut imported = 0_i64;
        let mut skipped = 0_i64;
        let mut conflicts = 0_i64;
        let mut pending: Vec<PreparedCrate> = Vec::new();
        let mut imported_paths: BTreeSet<String> = BTreeSet::new();
        let mut kept_files: Vec<String> = Vec::new();

        for mut item in prepared {
            imported_paths.insert(item.declared.path.clone());
            if let Some(existing_sha) = versions.get(&item.version_key) {
                if existing_sha.eq_ignore_ascii_case(&item.sha256) {
                    skipped += 1;
                } else {
                    conflicts += 1;
                }
                remove_quietly(&self.storage, &item.relative_path);
                continue;
            }
            if let Some(existing) = artifacts.get(&item.sha256) {
                remove_quietly(&self.storage, &item.relative_path);
                item.storage_path = existing.storage_path.clone();
                item.file_name = existing.file_name.clone();
                item.new_artifact = false;
            } else {
                kept_files.push(item.relative_path.clone());
                artifacts.insert(
                    item.sha256.clone(),
                    ArtifactRef {
                        storage_path: item.storage_path.clone(),
                        file_name: item.file_name.clone(),
                    },
                );
            }
            versions.insert(item.version_key.clone(), item.sha256.clone());
            pending.push(item);
            imported += 1;
            if pending.len() >= batch_size {
                let batch = std::mem::take(&mut pending);
                if let Err(error) = insert_batch(&self.db, &batch).await {
                    cleanup_files(&self.storage, &kept_files);
                    return Err(error);
                }
            }
        }
        if !pending.is_empty() {
            let batch = std::mem::take(&mut pending);
            if let Err(error) = insert_batch(&self.db, &batch).await {
                cleanup_files(&self.storage, &kept_files);
                return Err(error);
            }
        }

        let missing: Vec<CargoRepositoryBundleCrate> = parsed
            .manifest
            .crates
            .iter()
            .filter(|item| !imported_paths.contains(&item.path))
            .cloned()
            .collect();
        if !missing.is_empty() && !self.config.allow_partial {
            cleanup_files(&self.storage, &kept_files);
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                format!(
                    "Cargo 仓库 zip 缺少 manifest 声明的 crate 条目: {}",
                    missing
                        .iter()
                        .map(|item| item.path.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }

        let completeness = self
            .analyze_completeness(&parsed.manifest, &registry, &missing)
            .await?;
        Ok(ArtifactImportResponse {
            imported,
            skipped,
            conflicts,
            completeness,
        })
    }

    async fn preload_artifacts(
        &self,
        parsed: &ParsedBundle,
    ) -> Result<HashMap<String, ArtifactRef>, AppError> {
        let shas: BTreeSet<String> = parsed
            .manifest
            .crates
            .iter()
            .map(|item| item.sha256.to_ascii_lowercase())
            .collect();
        let mut map = HashMap::new();
        let values: Vec<String> = shas.into_iter().collect();
        for chunk in values.chunks(QUERY_CHUNK) {
            let rows = ArtifactEntity::find()
                .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
                .filter(ArtifactColumn::Sha256.is_in(chunk.to_vec()))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for row in rows {
                map.insert(
                    row.sha256.to_ascii_lowercase(),
                    ArtifactRef {
                        storage_path: row.storage_path,
                        file_name: row.file_name,
                    },
                );
            }
        }
        Ok(map)
    }

    async fn preload_versions(
        &self,
        registry: &str,
        parsed: &ParsedBundle,
    ) -> Result<HashMap<String, String>, AppError> {
        let names: BTreeSet<String> = parsed
            .manifest
            .crates
            .iter()
            .map(|item| CargoIndexPath::normalize_crate_name(&item.name))
            .collect();
        let mut map = HashMap::new();
        let values: Vec<String> = names.into_iter().collect();
        for chunk in values.chunks(QUERY_CHUNK) {
            let rows = VersionEntity::find()
                .filter(VersionColumn::RegistryCode.eq(registry))
                .filter(VersionColumn::CrateName.is_in(chunk.to_vec()))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for row in rows {
                let key = version_key(registry, &row.crate_name, &row.crate_version);
                map.insert(key, row.sha256);
            }
        }
        Ok(map)
    }

    async fn analyze_completeness(
        &self,
        manifest: &CargoRepositoryBundleManifest,
        registry: &str,
        missing: &[CargoRepositoryBundleCrate],
    ) -> Result<CargoImportCompletenessReport, AppError> {
        let metadata_only_entries: Vec<CargoImportMetadataOnlyEntry> = missing
            .iter()
            .map(|item| CargoImportMetadataOnlyEntry {
                registry_code: registry.to_owned(),
                crate_name: item.name.clone(),
                crate_version: item.version.clone(),
                sha256: item.sha256.clone(),
                reason: MISSING_FILE_REASON.to_owned(),
            })
            .collect();
        let imported_shas: BTreeSet<String> = manifest
            .crates
            .iter()
            .map(|item| item.sha256.to_ascii_lowercase())
            .collect();
        let mut names: BTreeSet<String> = BTreeSet::new();
        for item in &manifest.crates {
            names.insert(item.name.clone());
            names.insert(CargoIndexPath::normalize_crate_name(&item.name));
        }
        let values: Vec<String> = names.into_iter().collect();
        let mut checked = Vec::new();
        for chunk in values.chunks(QUERY_CHUNK) {
            let rows = VersionEntity::find()
                .filter(VersionColumn::RegistryCode.eq(registry))
                .filter(VersionColumn::CrateName.is_in(chunk.to_vec()))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for row in rows {
                if !row.sha256.is_empty()
                    && imported_shas.contains(&row.sha256.to_ascii_lowercase())
                {
                    checked.push(row);
                }
            }
        }

        let mut dependency_names: BTreeSet<String> = BTreeSet::new();
        let mut parsed_dependencies: Vec<Vec<CargoIndexDependency>> =
            Vec::with_capacity(checked.len());
        for row in &checked {
            let dependencies = crate::line::read_dependencies(&row.dependencies_json)?;
            for dependency in &dependencies {
                dependency_names.insert(CargoIndexPath::normalize_crate_name(&dependency.name));
            }
            parsed_dependencies.push(dependencies);
        }
        let mut candidates: HashMap<String, Vec<String>> = HashMap::new();
        let values: Vec<String> = dependency_names.into_iter().collect();
        for chunk in values.chunks(QUERY_CHUNK) {
            let rows = VersionEntity::find()
                .filter(VersionColumn::RegistryCode.eq(registry))
                .filter(VersionColumn::CrateName.is_in(chunk.to_vec()))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for row in rows {
                candidates
                    .entry(row.crate_name)
                    .or_default()
                    .push(row.crate_version);
            }
        }

        let mut missing_dependencies = Vec::new();
        let mut unresolved_dependencies = Vec::new();
        let empty: Vec<String> = Vec::new();
        for (index, row) in checked.iter().enumerate() {
            for dependency in &parsed_dependencies[index] {
                let dependency_name = CargoIndexPath::normalize_crate_name(&dependency.name);
                if let Some(value) = dependency.registry.as_deref()
                    && !value.trim().is_empty()
                {
                    unresolved_dependencies.push(CargoImportUnresolvedDependency {
                        registry_code: registry.to_owned(),
                        crate_name: row.crate_name.clone(),
                        crate_version: row.crate_version.clone(),
                        dependency_name,
                        requirement: dependency.req.clone(),
                        kind: dependency.kind.clone(),
                        target: dependency.target.clone(),
                        optional: dependency.optional,
                        reason: EXTERNAL_REGISTRY_REASON.to_owned(),
                    });
                    continue;
                }
                let versions = candidates.get(&dependency_name).unwrap_or(&empty);
                match semver_req::matches_requirement(&dependency.req, versions) {
                    Some(true) => {}
                    Some(false) => {
                        missing_dependencies.push(CargoImportMissingDependency {
                            registry_code: registry.to_owned(),
                            crate_name: row.crate_name.clone(),
                            crate_version: row.crate_version.clone(),
                            dependency_name,
                            requirement: dependency.req.clone(),
                            kind: dependency.kind.clone(),
                            target: dependency.target.clone(),
                            optional: dependency.optional,
                        });
                    }
                    None => {
                        unresolved_dependencies.push(CargoImportUnresolvedDependency {
                            registry_code: registry.to_owned(),
                            crate_name: row.crate_name.clone(),
                            crate_version: row.crate_version.clone(),
                            dependency_name,
                            requirement: dependency.req.clone(),
                            kind: dependency.kind.clone(),
                            target: dependency.target.clone(),
                            optional: dependency.optional,
                            reason: UNPARSED_REQUIREMENT_REASON.to_owned(),
                        });
                    }
                }
            }
        }

        Ok(CargoImportCompletenessReport {
            registry_code: registry.to_owned(),
            checked_versions: checked.len() as i64,
            metadata_only_skipped: metadata_only_entries.len() as i64,
            missing_dependency_count: missing_dependencies.len() as i64,
            unresolved_dependency_count: unresolved_dependencies.len() as i64,
            metadata_only_entries,
            missing_dependencies,
            unresolved_dependencies,
        })
    }
}

/// 打开磁盘上的仓库包并解析清单。
fn open_bundle(path: &Path) -> Result<ParsedBundle, AppError> {
    let mut reader = open_bundle_reader(path)?;
    read_bundle(&mut reader)
}

/// 以缓冲读取方式打开磁盘上的仓库包。
fn open_bundle_reader(path: &Path) -> Result<BufReader<File>, AppError> {
    let file = File::open(path).map_err(io_error)?;
    Ok(BufReader::new(file))
}

/// 解析仓库包：清单、校验和与条目列表。
fn read_bundle<R: Read + Seek>(reader: R) -> Result<ParsedBundle, AppError> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    if archive.is_empty() {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipEmpty));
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
        let path = file.name().to_owned();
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
fn read_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<CargoRepositoryBundleManifest, AppError> {
    let file = archive.by_index(0).map_err(zip_error)?;
    let path = file.name().to_owned();
    if file.is_dir() || path != MANIFEST_ENTRY {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipManifestFirstRequired,
            "Cargo v2 仓库 zip 必须把 manifest.json 放在第一个条目",
        ));
    }
    validate_safe_zip_entry_path(&path)?;
    let mut buffer = Vec::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if buffer.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipManifestTooLarge));
    }
    if buffer.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipManifestInvalid,
            "Cargo 仓库 zip manifest 内容为空",
        ));
    }
    let manifest: CargoRepositoryBundleManifest =
        serde_json::from_slice(&buffer).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipManifestInvalid,
                "Cargo 仓库 zip manifest 内容无法解析",
            )
            .with_source(error)
        })?;
    if manifest.format != CARGO_REPOSITORY_V2_FORMAT {
        return Err(AppError::new(ErrorCode::CargoRepositoryV2FormatInvalid));
    }
    Ok(manifest)
}

/// 读取并解析第二个条目 checksums.sha256。
fn read_checksums<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<BTreeMap<String, String>, AppError> {
    if archive.len() < 2 {
        return Err(AppError::new(
            ErrorCode::CargoRepositoryZipChecksumsRequired,
        ));
    }
    let file = archive.by_index(1).map_err(zip_error)?;
    if file.is_dir() || file.name() != CHECKSUMS_ENTRY {
        return Err(AppError::new(
            ErrorCode::CargoRepositoryZipChecksumsRequired,
        ));
    }
    let mut buffer = Vec::new();
    file.take(MAX_CHECKSUMS_BYTES as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(io_error)?;
    if buffer.len() > MAX_CHECKSUMS_BYTES {
        return Err(AppError::new(ErrorCode::CargoRepositoryZipChecksumsInvalid));
    }
    let text = String::from_utf8(buffer).map_err(|error| {
        AppError::new(ErrorCode::CargoRepositoryZipChecksumsInvalid).with_source(error)
    })?;
    parse_checksums(&text)
}

/// 解析 checksums.sha256 文本。
fn parse_checksums(text: &str) -> Result<BTreeMap<String, String>, AppError> {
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
fn validate_manifest_crates(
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
                ErrorCode::CargoRepositoryZipManifestInvalid,
                "Cargo 仓库 zip manifest crate 条目不完整",
            ));
        }
        validate_safe_zip_entry_path(&item.path)?;
        let file_name = safe_filename(Some(item.file_name.as_str()));
        if !file_name.ends_with(".crate") {
            return Err(AppError::new(ErrorCode::CrateFileSuffixInvalid));
        }
        let expected = expected_bundle_path(&item.name, &item.version, &file_name);
        if expected != item.path {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipManifestInvalid,
                "Cargo 仓库 zip manifest crate 路径与名称、版本或文件名不一致",
            ));
        }
        if map.insert(item.path.clone(), item.clone()).is_some() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipDuplicateEntry,
                "Cargo 仓库 zip manifest 存在重复 crate 路径",
            ));
        }
    }
    Ok(map)
}

/// 逐条校验并落盘 crate 条目。
fn extract_crates<R: Read + Seek>(
    storage: &LocalStorage,
    reader: R,
    parsed: &ParsedBundle,
    registry: &str,
) -> Result<Vec<PreparedCrate>, AppError> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    let mut prepared = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &parsed.entries {
        if entry.path == MANIFEST_ENTRY || entry.path == CHECKSUMS_ENTRY {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipDuplicateEntry,
                "Cargo 仓库 zip 存在重复的清单或校验和条目",
            ));
        }
        let Some(declared) = parsed.crates_by_path.get(&entry.path) else {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipUnexpectedEntry,
                format!("Cargo 仓库 zip 存在未声明的条目: {}", entry.path),
            ));
        };
        if !entry.stored {
            return Err(AppError::new(
                ErrorCode::CargoRepositoryZipCompressionInvalid,
            ));
        }
        if !seen.insert(entry.path.clone()) {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipDuplicateEntry,
                format!("Cargo 仓库 zip 存在重复 crate 条目: {}", entry.path),
            ));
        }
        match parsed.checksums.get(&entry.path) {
            Some(checksum) if checksum.eq_ignore_ascii_case(&declared.sha256) => {}
            Some(_) => {
                return Err(AppError::with_message(
                    ErrorCode::CargoRepositoryZipChecksumsMismatch,
                    format!(
                        "checksums.sha256 与 manifest SHA-256 不一致: {}",
                        entry.path
                    ),
                ));
            }
            None => {
                return Err(AppError::with_message(
                    ErrorCode::CargoRepositoryZipChecksumsMismatch,
                    format!("checksums.sha256 缺少 manifest 条目: {}", entry.path),
                ));
            }
        }
        let file_name = safe_filename(Some(declared.file_name.as_str()));
        let relative_path = format!(
            "cargo/{registry}/imports/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        let mut file = archive.by_index(entry.index).map_err(zip_error)?;
        let stored = match storage.save_verified(
            Path::new(&relative_path),
            &mut file,
            Some(declared.size_bytes as u64),
            Some(&declared.sha256),
        ) {
            Ok(value) => value,
            Err(error) => return Err(map_verify_error(error)),
        };
        let crate_path = storage.resolve(Path::new(&relative_path))?;
        let metadata = match read_metadata(&crate_path) {
            Ok(value) => value,
            Err(error) => {
                remove_quietly(storage, &relative_path);
                return Err(error);
            }
        };
        if CargoIndexPath::normalize_crate_name(&metadata.name)
            != CargoIndexPath::normalize_crate_name(&declared.name)
            || metadata.version != declared.version
        {
            remove_quietly(storage, &relative_path);
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMetadataMismatch));
        }
        let sha256 = stored.sha256.to_ascii_lowercase();
        prepared.push(PreparedCrate {
            declared: declared.clone(),
            metadata,
            relative_path: relative_path.clone(),
            storage_path: relative_path,
            file_name,
            sha256: sha256.clone(),
            size_bytes: stored.size as i64,
            version_key: version_key(registry, &declared.name, &declared.version),
            new_artifact: true,
        });
    }
    Ok(prepared)
}

/// 单事务写入一批 artifact 与 crate_version。
async fn insert_batch(db: &DatabaseConnection, batch: &[PreparedCrate]) -> Result<(), AppError> {
    let now = Utc::now().fixed_offset();
    let mut artifacts = Vec::new();
    let mut versions = Vec::new();
    for item in batch {
        if item.new_artifact {
            artifacts.push(artifact::ActiveModel {
                kind: Set(ARTIFACT_KIND_CARGO_CRATE),
                source: Set(ARTIFACT_SOURCE_CLI_UPLOAD),
                package_name: Set(Some(item.metadata.name.clone())),
                package_version: Set(Some(item.metadata.version.clone())),
                file_name: Set(item.file_name.clone()),
                storage_path: Set(item.storage_path.clone()),
                size_bytes: Set(item.size_bytes),
                sha256: Set(item.sha256.clone()),
                content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        versions.push(crate_version::ActiveModel {
            registry_code: Set(version_registry(&item.version_key)),
            crate_name: Set(CargoIndexPath::normalize_crate_name(&item.metadata.name)),
            crate_display_name: Set(Some(item.metadata.name.clone())),
            crate_version: Set(item.metadata.version.clone()),
            semver_key: Set(crate::version::uniqueness_key(&item.metadata.version).ok()),
            dependencies_json: Set(item.metadata.dependencies_json.clone()),
            features_json: Set(item.metadata.features_json.clone()),
            features2_json: Set(item.metadata.features2_json.clone()),
            links: Set(item.metadata.links.clone()),
            rust_version: Set(item.metadata.rust_version.clone()),
            description: Set(item.metadata.description.clone()),
            yanked: Set(false),
            size_bytes: Set(item.size_bytes),
            sha256: Set(item.sha256.clone()),
            file_name: Set(item.file_name.clone()),
            storage_path: Set(item.storage_path.clone()),
            source: Set(CRATE_VERSION_SOURCE_CLI_UPLOAD),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        });
    }
    db.transaction(move |txn| {
        Box::pin(async move {
            for model in artifacts {
                model.insert(txn).await.map_err(map_db_error)?;
            }
            for model in versions {
                model.insert(txn).await.map_err(map_db_error)?;
            }
            Ok(())
        })
    })
    .await
    .map_err(map_txn_error)
}

/// 由版本唯一键还原 registry 编码。
fn version_registry(key: &str) -> String {
    key.split('\u{0}').next().unwrap_or_default().to_owned()
}

/// 版本唯一键：registry + NUL + 归一化名称 + NUL + SemVer 键。
fn version_key(registry: &str, name: &str, version: &str) -> String {
    let normalized = CargoIndexPath::normalize_crate_name(name);
    let semver = crate::version::uniqueness_key(version).unwrap_or_else(|_| version.to_owned());
    format!("{registry}\u{0}{normalized}\u{0}{semver}")
}

/// 解析目标 registry。
fn resolve_registry(
    registry_code: &str,
    manifest: &CargoRepositoryBundleManifest,
) -> Result<String, AppError> {
    if registry_code.trim().is_empty() {
        normalize_registry_code(&manifest.repository_code)
    } else {
        normalize_registry_code(registry_code)
    }
}

/// 校验 64 位十六进制摘要。
fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn checksums_invalid() -> AppError {
    AppError::with_message(
        ErrorCode::CargoRepositoryZipChecksumsInvalid,
        "checksums.sha256 内容无法解析",
    )
}

fn remove_quietly(storage: &LocalStorage, relative_path: &str) {
    if let Err(error) = storage.remove(Path::new(relative_path)) {
        tracing::warn!(error = %error, path = %relative_path, "清理导入文件失败");
    }
}

fn cleanup_files(storage: &LocalStorage, files: &[String]) {
    for file in files {
        remove_quietly(storage, file);
    }
}

fn map_verify_error(error: AppError) -> AppError {
    let code = match error.code() {
        ErrorCode::StorageSizeMismatch => ErrorCode::CargoRepositoryZipSizeMismatch,
        ErrorCode::StorageSha256Mismatch => ErrorCode::CargoRepositoryZipSha256Mismatch,
        other => other,
    };
    AppError::with_message(code, error.message().to_owned())
}

fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包导入读取失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn zip_error(error: zip::result::ZipError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包 zip 解析失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包导入后台任务失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_parse_standard_lines() {
        let text = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  crates/demo/1.0.0/demo-1.0.0.crate\n";
        let map = parse_checksums(text).expect("应解析成功");
        assert_eq!(map.len(), 1);
        assert_eq!(
            map.get("crates/demo/1.0.0/demo-1.0.0.crate")
                .map(String::as_str),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
    }

    #[test]
    fn checksums_reject_invalid_content() {
        assert!(parse_checksums("").is_err());
        assert!(parse_checksums("not-a-digest  path\n").is_err());
        assert!(
            parse_checksums("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n")
                .is_err()
        );
    }

    #[test]
    fn checksums_reject_duplicate_path() {
        let line = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  a.crate\n";
        assert!(parse_checksums(&format!("{line}{line}")).is_err());
    }

    #[test]
    fn manifest_crate_path_must_match_metadata() {
        let manifest = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: "hosted".to_owned(),
            created_at: Utc::now().fixed_offset(),
            crates: vec![CargoRepositoryBundleCrate {
                path: "crates/demo/2.0.0/demo-1.0.0.crate".to_owned(),
                name: "demo".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "demo-1.0.0.crate".to_owned(),
                size_bytes: 10,
                sha256: "a".repeat(64),
            }],
        };
        let error = validate_manifest_crates(&manifest).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoRepositoryZipManifestInvalid);
    }

    #[test]
    fn manifest_crate_requires_digest() {
        let manifest = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: "hosted".to_owned(),
            created_at: Utc::now().fixed_offset(),
            crates: vec![CargoRepositoryBundleCrate {
                path: "crates/demo/1.0.0/demo-1.0.0.crate".to_owned(),
                name: "demo".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "demo-1.0.0.crate".to_owned(),
                size_bytes: 10,
                sha256: "zz".to_owned(),
            }],
        };
        let error = validate_manifest_crates(&manifest).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoRepositoryZipManifestInvalid);
    }

    #[test]
    fn version_key_normalizes_name_and_semver() {
        let key = version_key("hosted", "Demo-Crate", "1.0.0+build.1");
        assert_eq!(key, "hosted\u{0}demo-crate\u{0}1.0.0");
        assert_eq!(version_registry(&key), "hosted");
    }
}
