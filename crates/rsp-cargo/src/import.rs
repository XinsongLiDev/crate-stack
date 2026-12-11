//! Cargo 仓库包（v2 ZIP）导入与完整性分析。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipArchive};

use rsp_common::{AppError, ErrorCode};
use rsp_config::{CargoImportConfig, ImportCapacityConfig};
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use rsp_infra::storage::LocalStorage;

use crate::bundle::{
    ARTIFACT_KIND_CARGO_CRATE, CARGO_REPOSITORY_V2_FORMAT, CHECKSUMS_ENTRY, CRATE_CONTENT_TYPE,
    CargoRepositoryBundleCrate, CargoRepositoryBundleManifest, CargoRepositoryMultiVolumeManifest,
    CargoRepositoryVolumeMetadata, MANIFEST_ENTRY, MAX_MANIFEST_BYTES, MULTIVOLUME_FORMAT,
    MULTIVOLUME_VERSION, expected_bundle_path, file_digest, safe_filename,
    validate_safe_zip_entry_path,
};
use crate::export_task::{
    CargoRepositoryExportSetEntry, CargoRepositoryExportSetManifest, EXPORT_SET_FORMAT,
    EXPORT_SET_VERSION, MAX_REGISTRY_COUNT,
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
/// 跳过原因：包内存在 manifest 未声明的条目。
const SKIP_UNEXPECTED_ENTRY: &str = "包内存在 manifest 未声明的条目";
/// 跳过原因：条目未使用 STORED 方式存放。
const SKIP_COMPRESSION_INVALID: &str = "crate 条目未使用 STORED 存放，已跳过";
/// 跳过原因：包内存在重复条目。
const SKIP_DUPLICATE_ENTRY: &str = "包内存在重复的 crate 条目，已跳过";
/// 跳过原因：checksums.sha256 与 manifest 记录不一致或缺失。
const SKIP_CHECKSUM_MISMATCH: &str = "checksums.sha256 与 manifest 记录的 SHA-256 不一致或缺失";
/// 跳过原因：crate 包内 Cargo.toml 无法解析。
const SKIP_METADATA_UNREADABLE: &str = "crate 包内 Cargo.toml 无法解析，已跳过";
/// 跳过原因：crate 包元数据与 manifest 声明不一致。
const SKIP_METADATA_MISMATCH: &str = "crate 包元数据与 manifest 声明不一致，已跳过";
/// 跳过原因：同版本已存在但内容不同。
const SKIP_CONTENT_CONFLICT: &str = "同版本已存在且内容不同，保留本地版本";
/// 跳过原因：散装导入的文件不是 .crate。
const SKIP_NOT_CRATE_FILE: &str = "不是 .crate 文件，已跳过";
/// 跳过原因：散装导入的文件名与 crate 元数据不一致。
const SKIP_FILE_NAME_MISMATCH: &str = "文件名与 crate 包元数据不一致，已跳过";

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

/// 导入时被跳过的条目及原因。
///
/// 默认（`cargo.import.allow_partial = true`）单条条目的结构性问题不会中断整包导入，
/// 而是记录在此列表中随响应返回，便于前端逐条展示。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoImportSkippedEntry {
    /// 包内条目路径。
    pub path: String,
    /// crate 名称；条目无法解析清单声明时为空串。
    pub crate_name: String,
    /// crate 版本；条目无法解析清单声明时为空串。
    pub crate_version: String,
    /// 跳过原因。
    pub reason: String,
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
    /// 被跳过条目的明细（结构性损坏条目与内容冲突）。
    pub skipped_entries: Vec<CargoImportSkippedEntry>,
    /// 完整性报告。
    pub completeness: CargoImportCompletenessReport,
}

/// 集合包中单个 registry 的导入结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryImportSetEntryResult {
    /// registry 编码。
    pub registry_code: String,
    /// 该 registry 对应的 zip 文件名。
    pub file_name: String,
    /// 新增 crate 版本数。
    pub imported: i64,
    /// 跳过数（同版本同摘要）。
    pub skipped: i64,
    /// 冲突数（同版本不同摘要）。
    pub conflicts: i64,
    /// 跳过条目明细。
    pub skipped_entries: Vec<CargoImportSkippedEntry>,
}

/// 多 registry 集合包导入结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoRepositoryImportSetResponse {
    /// 逐 registry 的导入结果，顺序与集合清单一致。
    pub repositories: Vec<CargoRepositoryImportSetEntryResult>,
    /// 全部 registry 合计新增版本数。
    pub imported: i64,
    /// 全部 registry 合计跳过数。
    pub skipped: i64,
    /// 全部 registry 合计冲突数。
    pub conflicts: i64,
}

/// 仓库级导入结果，。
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
    /// Cargo 导入跳过条目明细。
    pub skipped_entries: Vec<CargoImportSkippedEntry>,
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
            skipped_entries: response.skipped_entries,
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

/// 导入进度回调：参数为「已完成条目数」与「总条目数」。
pub type ImportProgressFn = std::sync::Arc<dyn Fn(i64, i64) + Send + Sync>;

/// Cargo 仓库包导入服务。
pub struct CargoRepositoryImportService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: CargoImportConfig,
    progress: Option<ImportProgressFn>,
    capacity: Option<ImportCapacityConfig>,
}

impl CargoRepositoryImportService {
    /// 构造导入服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: CargoImportConfig) -> Self {
        Self {
            db,
            storage,
            config,
            progress: None,
            capacity: None,
        }
    }

    /// 注入导入磁盘预检配置；未注入时跳过预检。
    pub fn with_capacity(mut self, capacity: Option<ImportCapacityConfig>) -> Self {
        self.capacity = capacity;
        self
    }

    /// 导入前检查目标磁盘可用空间。
    ///
    /// 只做只读探测，不占并发许可：导入是「边解压边落盘」的过程，
    /// 峰值占用约为包体积乘以配置里的安全系数。
    async fn ensure_capacity(&self, expected_bytes: i64) -> Result<(), AppError> {
        let Some(config) = self.capacity.as_ref() else {
            return Ok(());
        };
        rsp_infra::storage::ensure_import_capacity(&self.storage.root(), expected_bytes, config)
            .await
    }

    /// 注入导入进度回调，每完成一批入库回调一次。
    ///
    /// 用 builder 而不是构造参数，避免影响既有 5 处调用点。
    pub fn with_progress(mut self, progress: Option<ImportProgressFn>) -> Self {
        self.progress = progress;
        self
    }

    /// 上报导入进度；未注入回调时为空操作。
    fn report_progress(&self, completed: i64, total: i64) {
        if let Some(callback) = self.progress.as_ref() {
            callback(completed, total);
        }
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
        let declared_bytes = parsed
            .manifest
            .crates
            .iter()
            .fold(0_i64, |sum, item| sum.saturating_add(item.size_bytes));
        self.ensure_capacity(declared_bytes).await?;
        let (prepared, skipped_entries) = {
            let storage = self.storage.clone();
            let parsed = parsed.clone();
            let path = path.clone();
            let registry = registry.clone();
            let strict = !self.config.allow_partial;
            tokio::task::spawn_blocking(move || {
                let mut reader = open_bundle_reader(&path)?;
                let mut skipped = Vec::new();
                let prepared = extract_crates(
                    &storage,
                    &mut reader,
                    &parsed,
                    &registry,
                    &mut skipped,
                    strict,
                )?;
                Ok::<_, AppError>((prepared, skipped))
            })
            .await
            .map_err(join_error)??
        };
        self.import_prepared(parsed, prepared, skipped_entries, registry_code)
            .await
    }

    /// 从磁盘扫描多卷导出产物重建单卷包语义，再按单卷流程逐条导入。
    ///
    /// 卷清单（`*-manifest.json`）给出各卷文件名、字节数与 SHA-256；本方法先校验，
    /// 再把每一卷的 manifest 与 checksums 合并为一个 `ParsedBundle`，仅用其中
    /// `crates_by_path` 做判断，随后逐卷 `extract_crates` 并复用 `import_prepared`，
    /// 从而避免为了多卷引入第二套入库事务逻辑。
    pub async fn import_multi_volume_from_paths(
        &self,
        manifest_path: PathBuf,
        volume_paths: Vec<PathBuf>,
        registry_code: &str,
    ) -> Result<ArtifactImportResponse, AppError> {
        let manifest = {
            let manifest_path = manifest_path.clone();
            tokio::task::spawn_blocking(move || read_multi_volume_manifest(&manifest_path))
                .await
                .map_err(join_error)??
        };
        if volume_paths.is_empty() {
            return Err(AppError::new(
                ErrorCode::CargoRepositoryMultivolumeVolumeMissing,
            ));
        }
        if volume_paths.len() != manifest.volumes.len() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryMultivolumeInvalid,
                format!(
                    "卷文件数量与清单不一致：清单 {} 卷，上传 {} 卷",
                    manifest.volumes.len(),
                    volume_paths.len()
                ),
            ));
        }
        let declared_bytes = manifest
            .volumes
            .iter()
            .fold(0_i64, |sum, volume| sum.saturating_add(volume.size_bytes));
        self.ensure_capacity(declared_bytes).await?;
        let registry = resolve_registry_code(registry_code, &manifest.repository_code)?;
        let mut merged = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: registry.clone(),
            created_at: manifest.created_at,
            crates: Vec::new(),
        };
        let mut crates_by_path: BTreeMap<String, CargoRepositoryBundleCrate> = BTreeMap::new();
        let mut checksums: BTreeMap<String, String> = BTreeMap::new();
        let mut prepared: Vec<PreparedCrate> = Vec::new();
        let mut skipped_entries: Vec<CargoImportSkippedEntry> = Vec::new();
        let strict = !self.config.allow_partial;
        for (position, path) in volume_paths.into_iter().enumerate() {
            let index = i32::try_from(position)
                .unwrap_or(i32::MAX)
                .saturating_add(1);
            let expected = manifest
                .volumes
                .get(position)
                .cloned()
                .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryMultivolumeInvalid))?;
            let storage = self.storage.clone();
            let registry_clone = registry.clone();
            let (parsed, extracted, skipped) = tokio::task::spawn_blocking(move || {
                verify_volume_file(&path, &expected, index)?;
                let parsed = open_bundle(&path)?;
                if parsed.manifest.format != CARGO_REPOSITORY_V2_FORMAT {
                    return Err(AppError::with_message(
                        ErrorCode::CargoRepositoryMultivolumeFormatInvalid,
                        format!("第 {index} 卷的清单格式不兼容"),
                    ));
                }
                let mut reader = open_bundle_reader(&path)?;
                let mut skipped = Vec::new();
                let extracted = extract_crates(
                    &storage,
                    &mut reader,
                    &parsed,
                    &registry_clone,
                    &mut skipped,
                    strict,
                )?;
                Ok::<_, AppError>((parsed, extracted, skipped))
            })
            .await
            .map_err(join_error)??;
            for entry in parsed.manifest.crates {
                crates_by_path.entry(entry.path.clone()).or_insert(entry);
            }
            for (path, sha256) in parsed.checksums {
                checksums.entry(path).or_insert(sha256);
            }
            prepared.extend(extracted);
            skipped_entries.extend(skipped);
        }
        merged.crates = crates_by_path.values().cloned().collect();
        let parsed = ParsedBundle {
            manifest: merged,
            crates_by_path,
            checksums,
            entries: Vec::new(),
        };
        self.import_prepared(parsed, prepared, skipped_entries, registry_code)
            .await
    }

    /// 从磁盘上的一组散装 .crate 文件批量导入，省去「先打包 zip 再上传导入」的往返。
    ///
    /// 与 `import_bundle_from_path` 的差别只在「文件怎么来」：这里没有 zip 与
    /// manifest/checksums 三元组，因此先对每个文件算 SHA-256 与字节数、读包内
    /// `Cargo.toml` 校验名称与版本，再据此合成一份与离线包等价的清单，最后复用
    /// `import_prepared` 完成去重、入库与完整性分析。
    ///
    /// `files` 的元素是「上传时的原始文件名」与「已落盘的临时路径」。非 `.crate`、
    /// 元数据不可读、文件名与元数据不一致、同批重复版本的文件会被跳过并记入
    /// `skipped_entries`；`allow_partial = false` 时前三种情况直接报错。
    pub async fn import_crates_from_paths(
        &self,
        registry_code: &str,
        files: Vec<(String, PathBuf)>,
    ) -> Result<ArtifactImportResponse, AppError> {
        if files.is_empty() {
            return Err(AppError::new(ErrorCode::UploadFileEmpty));
        }
        let registry = resolve_registry_code(registry_code, "")?;
        let declared_bytes = {
            let files = files.clone();
            tokio::task::spawn_blocking(move || {
                files.iter().fold(0_i64, |sum, (_, path)| {
                    let size = std::fs::metadata(path)
                        .map(|metadata| metadata.len())
                        .unwrap_or(0);
                    sum.saturating_add(i64::try_from(size).unwrap_or(i64::MAX))
                })
            })
            .await
            .map_err(join_error)?
        };
        self.ensure_capacity(declared_bytes).await?;
        let (prepared, skipped_entries) = {
            let storage = self.storage.clone();
            let registry = registry.clone();
            let strict = !self.config.allow_partial;
            tokio::task::spawn_blocking(move || {
                let mut skipped = Vec::new();
                let prepared =
                    prepare_crates_from_paths(&storage, &registry, files, &mut skipped, strict)?;
                Ok::<_, AppError>((prepared, skipped))
            })
            .await
            .map_err(join_error)??
        };
        let mut manifest = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: registry,
            created_at: Utc::now().fixed_offset(),
            crates: Vec::new(),
        };
        let mut crates_by_path: BTreeMap<String, CargoRepositoryBundleCrate> = BTreeMap::new();
        for item in &prepared {
            crates_by_path
                .entry(item.declared.path.clone())
                .or_insert_with(|| item.declared.clone());
        }
        manifest.crates = crates_by_path.values().cloned().collect();
        let parsed = ParsedBundle {
            manifest,
            crates_by_path,
            checksums: BTreeMap::new(),
            entries: Vec::new(),
        };
        self.import_prepared(parsed, prepared, skipped_entries, registry_code)
            .await
    }

    /// 从磁盘上的一组产物导入多 registry 集合包。
    ///
    /// 集合清单由多 registry 异步导出任务生成，每个条目声明 registry 编码、zip 文件名、
    /// 字节数与 SHA-256。本方法先校验清单结构，再把上传的 zip 与条目逐一配对，校验字节数
    /// 与摘要后复用单包导入流程，最后汇总各 registry 的导入结果。
    ///
    /// bundles 的元素是「上传时的原始文件名」与「已落盘的临时路径」。
    pub async fn import_set_from_paths(
        &self,
        manifest_path: PathBuf,
        bundles: Vec<(String, PathBuf)>,
    ) -> Result<CargoRepositoryImportSetResponse, AppError> {
        let manifest = {
            let path = manifest_path.clone();
            tokio::task::spawn_blocking(move || read_export_set_manifest(&path))
                .await
                .map_err(join_error)??
        };
        if bundles.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryMultivolumeVolumeMissing,
                "集合包导入缺少仓库 zip 文件",
            ));
        }
        let pairs = pair_set_bundles(&manifest, bundles)?;
        let mut repositories = Vec::with_capacity(pairs.len());
        for (entry, path) in pairs {
            let response = self
                .import_bundle_from_path(path, &entry.registry_code)
                .await?;
            repositories.push(CargoRepositoryImportSetEntryResult {
                registry_code: entry.registry_code,
                file_name: entry.file_name,
                imported: response.imported,
                skipped: response.skipped,
                conflicts: response.conflicts,
                skipped_entries: response.skipped_entries,
            });
        }
        let imported = repositories.iter().map(|item| item.imported).sum();
        let skipped = repositories.iter().map(|item| item.skipped).sum();
        let conflicts = repositories.iter().map(|item| item.conflicts).sum();
        Ok(CargoRepositoryImportSetResponse {
            repositories,
            imported,
            skipped,
            conflicts,
        })
    }

    async fn import_prepared(
        &self,
        parsed: ParsedBundle,
        prepared: Vec<PreparedCrate>,
        mut skipped_entries: Vec<CargoImportSkippedEntry>,
        registry_code: &str,
    ) -> Result<ArtifactImportResponse, AppError> {
        let registry = resolve_registry(registry_code, &parsed.manifest)?;
        let mut artifacts = self.preload_artifacts(&parsed).await?;
        let mut versions = self.preload_versions(&registry, &parsed).await?;

        let batch_size = self.config.batch_size.max(1) as usize;
        let total = i64::try_from(prepared.len()).unwrap_or(i64::MAX);
        // 里程碑每 5% 上报一次；末尾单独上报 100%，避免大包把进度堵在 20%。
        let step = (total / 20).max(1);
        let mut next_report = step;
        let mut processed = 0_i64;
        let mut imported = 0_i64;
        let mut skipped = 0_i64;
        let mut conflicts = 0_i64;
        let mut pending: Vec<PreparedCrate> = Vec::new();
        let mut imported_paths: BTreeSet<String> = BTreeSet::new();
        let mut kept_files: Vec<String> = Vec::new();

        for mut item in prepared {
            processed += 1;
            imported_paths.insert(item.declared.path.clone());
            if let Some(existing_sha) = versions.get(&item.version_key) {
                if existing_sha.eq_ignore_ascii_case(&item.sha256) {
                    skipped += 1;
                } else {
                    // 默认保留本地版本，只在响应里报告冲突，不覆盖也不中断整包导入。
                    conflicts += 1;
                    skipped_entries.push(CargoImportSkippedEntry {
                        path: item.declared.path.clone(),
                        crate_name: item.declared.name.clone(),
                        crate_version: item.declared.version.clone(),
                        reason: SKIP_CONTENT_CONFLICT.to_owned(),
                    });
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
                if processed >= next_report {
                    self.report_progress(processed, total);
                    next_report = processed.saturating_add(step);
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
        self.report_progress(processed, total);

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
            skipped_entries,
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

/// 多卷导入时从卷清单中读到的最小信息集。
#[derive(Debug, Clone)]
struct ScannedMultiVolume {
    /// 清单声明的仓库编码。
    repository_code: String,
    /// 清单生成时间。
    created_at: DateTime<FixedOffset>,
    /// 卷条目，按卷序排列。
    volumes: Vec<CargoRepositoryVolumeMetadata>,
}

/// 读取并校验多 registry 集合清单。
fn read_export_set_manifest(path: &Path) -> Result<CargoRepositoryExportSetManifest, AppError> {
    let bytes = std::fs::read(path).map_err(io_error)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryV2FormatInvalid,
            "集合清单超过允许的大小",
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoRepositoryV2FormatInvalid,
            "集合清单内容无法解析",
        )
    })?;
    if value.get("format").and_then(|item| item.as_str()) != Some(EXPORT_SET_FORMAT) {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryV2FormatInvalid,
            format!("集合清单格式必须为 {EXPORT_SET_FORMAT}"),
        ));
    }
    let manifest: CargoRepositoryExportSetManifest =
        serde_json::from_value(value).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoRepositoryV2FormatInvalid,
                "集合清单字段不完整",
            )
        })?;
    if manifest.version != EXPORT_SET_VERSION {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryV2FormatInvalid,
            format!("集合清单版本必须为 {EXPORT_SET_VERSION}"),
        ));
    }
    if manifest.repositories.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryV2FormatInvalid,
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
                ErrorCode::CargoRepositoryV2FormatInvalid,
                format!("集合清单第 {index} 个仓库条目不合法"),
            ));
        }
    }
    Ok(manifest)
}

/// 把上传的 zip 与集合清单条目配对：优先按原始文件名匹配，匹配不到时按清单顺序取，
/// 逐个校验字节数与 SHA-256。
fn pair_set_bundles(
    manifest: &CargoRepositoryExportSetManifest,
    bundles: Vec<(String, PathBuf)>,
) -> Result<Vec<(CargoRepositoryExportSetEntry, PathBuf)>, AppError> {
    if manifest.repositories.len() != bundles.len() {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeInvalid,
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
                    ErrorCode::CargoRepositoryMultivolumeVolumeMissing,
                    format!("集合包缺少 {} 的 zip 文件", entry.registry_code),
                )
            })?;
        let path = remaining[position]
            .take()
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryMultivolumeVolumeMissing))?
            .1;
        let (size_bytes, sha256) = file_digest(&path)?;
        if size_bytes != entry.size_bytes || !sha256.eq_ignore_ascii_case(&entry.sha256) {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipSha256Mismatch,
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
fn read_multi_volume_manifest(path: &Path) -> Result<ScannedMultiVolume, AppError> {
    let bytes = std::fs::read(path).map_err(io_error)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(AppError::new(ErrorCode::CargoRepositoryMultivolumeInvalid));
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeInvalid,
            "多卷清单内容无法解析",
        )
    })?;
    let format = value.get("format").and_then(|item| item.as_str());
    if format != Some(MULTIVOLUME_FORMAT) {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeFormatInvalid,
            format!("多卷清单格式必须为 {MULTIVOLUME_FORMAT}"),
        ));
    }
    let manifest: CargoRepositoryMultiVolumeManifest =
        serde_json::from_value(value).map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoRepositoryMultivolumeInvalid,
                "多卷清单字段不完整",
            )
        })?;
    if manifest.version != MULTIVOLUME_VERSION {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeFormatInvalid,
            format!("多卷清单版本必须为 {MULTIVOLUME_VERSION}"),
        ));
    }
    if manifest.volumes.is_empty() {
        return Err(AppError::new(
            ErrorCode::CargoRepositoryMultivolumeVolumeMissing,
        ));
    }
    if manifest.total_volumes != i32::try_from(manifest.volumes.len()).unwrap_or(i32::MAX) {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeInvalid,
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
                ErrorCode::CargoRepositoryMultivolumeInvalid,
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
fn verify_volume_file(
    path: &Path,
    expected: &CargoRepositoryVolumeMetadata,
    index: i32,
) -> Result<(), AppError> {
    let (size_bytes, sha256) = file_digest(path)?;
    if size_bytes != expected.size_bytes || !sha256.eq_ignore_ascii_case(&expected.sha256) {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryMultivolumeVolumeMismatch,
            format!("第 {index} 卷与清单记录的字节数或摘要不一致"),
        ));
    }
    Ok(())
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

/// 记录一条被跳过的条目；能关联到清单声明时带上 crate 名称与版本。
fn push_skipped(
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
fn extract_crates<R: Read + Seek>(
    storage: &LocalStorage,
    reader: R,
    parsed: &ParsedBundle,
    registry: &str,
    skipped: &mut Vec<CargoImportSkippedEntry>,
    strict: bool,
) -> Result<Vec<PreparedCrate>, AppError> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    let mut prepared = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &parsed.entries {
        if entry.path == MANIFEST_ENTRY || entry.path == CHECKSUMS_ENTRY {
            let error = AppError::with_message(
                ErrorCode::CargoRepositoryZipDuplicateEntry,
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
                ErrorCode::CargoRepositoryZipUnexpectedEntry,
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
                return Err(AppError::new(
                    ErrorCode::CargoRepositoryZipCompressionInvalid,
                ));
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
                ErrorCode::CargoRepositoryZipDuplicateEntry,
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
                    ErrorCode::CargoRepositoryZipChecksumsMismatch,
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
                    ErrorCode::CargoRepositoryZipChecksumsMismatch,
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
        let stored = match storage.save_verified(
            Path::new(&relative_path),
            &mut file,
            Some(declared.size_bytes as u64),
            Some(&declared.sha256),
        ) {
            Ok(value) => value,
            Err(error) => {
                let error = map_verify_error(error);
                if strict {
                    return Err(error);
                }
                tracing::warn!(path = %entry.path, error = %error.message(), "Cargo 导入跳过摘要或大小校验失败的条目");
                push_skipped(skipped, &entry.path, Some(declared), SKIP_CHECKSUM_MISMATCH);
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
            let error = AppError::new(ErrorCode::CargoRepositoryZipMetadataMismatch);
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &entry.path, Some(declared), SKIP_METADATA_MISMATCH);
            continue;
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

/// 校验散装 .crate 文件并落盘，产出与 zip 导入等价的 `PreparedCrate` 列表。
///
/// 校验规则与 `bundle::pack_bundle_inner` 保持一致：必须是 `.crate`、包内元数据可解析、
/// 文件名等于 `{name}-{version}.crate`、同批不允许重复版本。异常条目在非严格模式下
/// 记入 `skipped` 并继续，严格模式下直接返回错误。
fn prepare_crates_from_paths(
    storage: &LocalStorage,
    registry: &str,
    files: Vec<(String, PathBuf)>,
    skipped: &mut Vec<CargoImportSkippedEntry>,
    strict: bool,
) -> Result<Vec<PreparedCrate>, AppError> {
    let mut prepared = Vec::new();
    let mut identities: BTreeSet<String> = BTreeSet::new();
    for (original_name, uploaded_path) in files {
        let file_name = safe_filename(Some(original_name.as_str()));
        if !file_name.to_ascii_lowercase().ends_with(".crate") {
            let error = AppError::new(ErrorCode::CrateFileSuffixInvalid);
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_NOT_CRATE_FILE);
            remove_uploaded_file(&uploaded_path);
            continue;
        }
        let (size_bytes, sha256) = file_digest(&uploaded_path)?;
        let metadata = match read_metadata(&uploaded_path) {
            Ok(value) => value,
            Err(error) => {
                if strict {
                    return Err(error);
                }
                tracing::warn!(file = %original_name, error = %error.message(), "Cargo 散装导入跳过元数据不可读的文件");
                push_skipped(skipped, &original_name, None, SKIP_METADATA_UNREADABLE);
                remove_uploaded_file(&uploaded_path);
                continue;
            }
        };
        let expected_base = format!("{}-{}", metadata.name, metadata.version);
        let actual_base = file_name
            .strip_suffix(".crate")
            .or_else(|| file_name.strip_suffix(".CRATE"))
            .unwrap_or(file_name.as_str());
        if !actual_base.eq_ignore_ascii_case(&expected_base) {
            let error = AppError::with_message(
                ErrorCode::CargoRepositoryPackFileInvalid,
                format!("{original_name}: 文件名应为 {expected_base}.crate"),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_FILE_NAME_MISMATCH);
            remove_uploaded_file(&uploaded_path);
            continue;
        }
        let identity = format!("{}\u{0}{}", metadata.name, metadata.version);
        if !identities.insert(identity) {
            let error = AppError::with_message(
                ErrorCode::CargoRepositoryZipDuplicateEntry,
                format!(
                    "{original_name}: 与已有条目重复（{} {}）",
                    metadata.name, metadata.version
                ),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_DUPLICATE_ENTRY);
            remove_uploaded_file(&uploaded_path);
            continue;
        }
        let declared = CargoRepositoryBundleCrate {
            path: expected_bundle_path(&metadata.name, &metadata.version, &file_name),
            name: metadata.name.clone(),
            version: metadata.version.clone(),
            file_name: file_name.clone(),
            size_bytes,
            sha256: sha256.to_ascii_lowercase(),
            // 散装 .crate 文件不携带 yank 状态与发布时间。
            yanked: false,
            published_at: None,
        };
        let relative_path = format!(
            "cargo/{registry}/imports/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        let stored = storage.save_file(Path::new(&relative_path), &uploaded_path)?;
        remove_uploaded_file(&uploaded_path);
        prepared.push(PreparedCrate {
            version_key: version_key(registry, &declared.name, &declared.version),
            declared,
            metadata,
            relative_path: relative_path.clone(),
            storage_path: relative_path,
            file_name,
            sha256: stored.sha256.to_ascii_lowercase(),
            size_bytes: stored.size as i64,
            new_artifact: true,
        });
    }
    Ok(prepared)
}

/// 删除 multipart 暂存的散装上传文件；失败只记日志，不影响导入结果。
fn remove_uploaded_file(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), error = %error, "清理散装导入临时文件失败");
    }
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
            license: Set(item.metadata.license.clone()),
            license_file: Set(item.metadata.license_file.clone()),
            readme: Set(item.metadata.readme.clone()),
            documentation: Set(item.metadata.documentation.clone()),
            homepage: Set(item.metadata.homepage.clone()),
            repository: Set(item.metadata.repository.clone()),
            keywords_json: Set(item.metadata.keywords_json.clone()),
            categories_json: Set(item.metadata.categories_json.clone()),
            publisher: Set(None),
            downloads: Set(0),
            last_downloaded_at: Set(None),
            yanked: Set(item.declared.yanked),
            published_at: Set(item.declared.published_at),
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
            if !artifacts.is_empty() {
                ArtifactEntity::insert_many(artifacts)
                    .exec_without_returning(txn)
                    .await
                    .map_err(map_db_error)?;
            }
            if !versions.is_empty() {
                VersionEntity::insert_many(versions)
                    .exec_without_returning(txn)
                    .await
                    .map_err(map_db_error)?;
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
    resolve_registry_code(registry_code, &manifest.repository_code)
}

/// 按入参优先、清单兜底的顺序解析目标 registry。
fn resolve_registry_code(registry_code: &str, manifest_code: &str) -> Result<String, AppError> {
    if registry_code.trim().is_empty() {
        normalize_registry_code(manifest_code)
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
                yanked: false,
                published_at: None,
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
                yanked: false,
                published_at: None,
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
