//! Cargo 仓库包（v2 ZIP）导入与完整性分析。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipArchive};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{CargoImportConfig, ImportCapacityConfig};
use cratestack_infra::entity::artifact::{
    self, Column as ArtifactColumn, Entity as ArtifactEntity,
};
use cratestack_infra::entity::crate_version::{
    self, Column as VersionColumn, Entity as VersionEntity,
};
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::transaction_write;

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

mod archive;
mod persist;

use archive::*;
use persist::*;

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
/// 跳过原因：读取 crate 条目时发生 IO/解压错误，SHA-256 校验未完成。
const SKIP_ENTRY_READ: &str = "读取 crate 条目失败，SHA-256 校验未完成";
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

/// 仓库级导入结果。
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
        cratestack_infra::storage::ensure_import_capacity(
            &self.storage.root(),
            expected_bytes,
            config,
        )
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
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        if volume_paths.len() != manifest.volumes.len() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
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
        let mut failure: Option<AppError> = None;
        'volumes: for (position, path) in volume_paths.into_iter().enumerate() {
            let index = i32::try_from(position)
                .unwrap_or(i32::MAX)
                .saturating_add(1);
            let Some(expected) = manifest.volumes.get(position).cloned() else {
                failure = Some(AppError::new(ErrorCode::CargoExportFileNameInvalid));
                break 'volumes;
            };
            let storage = self.storage.clone();
            let registry_clone = registry.clone();
            let task = tokio::task::spawn_blocking(move || {
                verify_volume_file(&path, &expected, index)?;
                let parsed = open_bundle(&path)?;
                if parsed.manifest.format != CARGO_REPOSITORY_V2_FORMAT {
                    return Err(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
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
            .await;
            let (parsed, extracted, skipped) = match task {
                Ok(Ok(value)) => value,
                Ok(Err(error)) => {
                    failure = Some(error);
                    break 'volumes;
                }
                Err(error) => {
                    failure = Some(join_error(error));
                    break 'volumes;
                }
            };
            prepared.extend(extracted);
            skipped_entries.extend(skipped);
            for entry in parsed.manifest.crates {
                if crates_by_path.contains_key(&entry.path) {
                    failure = Some(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("多个卷的清单包含重复条目: {}", entry.path),
                    ));
                    break 'volumes;
                }
                crates_by_path.insert(entry.path.clone(), entry);
            }
            for (path, sha256) in parsed.checksums {
                if checksums.insert(path.clone(), sha256).is_some() {
                    failure = Some(AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("多个卷的校验和文件包含重复条目: {path}"),
                    ));
                    break 'volumes;
                }
            }
        }
        if let Some(error) = failure {
            cleanup_owned_files(&self.storage, &prepared);
            return Err(error);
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
        self.import_crates_from_paths_inner(registry_code, files, false)
            .await
    }

    /// 导入收件箱中的一组散装 .crate 文件。
    ///
    /// 与 `import_crates_from_paths` 共用校验、去重、冲突归类与入库逻辑，但保留
    /// 调用方传入的源文件：本地扫描在导入结束后还要把收件箱文件归档到
    /// `processed` 或 `failed`，不能提前删除。跳过与冲突时只清理本次复制出的存储副本。
    pub async fn import_crates_from_inbox_paths(
        &self,
        registry_code: &str,
        files: Vec<(String, PathBuf)>,
    ) -> Result<ArtifactImportResponse, AppError> {
        self.import_crates_from_paths_inner(registry_code, files, true)
            .await
    }

    async fn import_crates_from_paths_inner(
        &self,
        registry_code: &str,
        files: Vec<(String, PathBuf)>,
        preserve_sources: bool,
    ) -> Result<ArtifactImportResponse, AppError> {
        if files.is_empty() {
            return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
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
        let source_paths = files
            .iter()
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>();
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
            created_at: cratestack_common::time::now().fixed_offset(),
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
        let response = self
            .import_prepared(parsed, prepared, skipped_entries, registry_code)
            .await?;
        if !preserve_sources {
            let _ = tokio::task::spawn_blocking(move || {
                for path in source_paths {
                    remove_uploaded_file(&path);
                }
            })
            .await;
        }
        Ok(response)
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
                ErrorCode::CargoRepositoryZipMissingEntry,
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
        let imported_paths: BTreeSet<String> = prepared
            .iter()
            .map(|item| item.declared.path.clone())
            .collect();
        let missing = missing_manifest_crates(&parsed.manifest, &imported_paths);
        if !missing.is_empty() && !self.config.allow_partial {
            // 严格模式在写入任何批次前拒绝缺条目导入，并清理准备阶段落盘的新文件，
            // 避免先提交部分版本、随后才因缺失条目报错。
            cleanup_owned_files(&self.storage, &prepared);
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
        let mut artifacts = self.preload_artifacts(&parsed).await?;
        let mut versions = self.preload_versions(&registry, &parsed).await?;

        let batch_size = usize::try_from(self.config.batch_size.max(1))
            .map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let total = i64::try_from(prepared.len()).unwrap_or(i64::MAX);
        // 里程碑每 5% 上报一次；末尾单独上报 100%，避免大包把进度堵在 20%。
        let step = (total / 20).max(1);
        let mut next_report = step;
        let mut processed = 0_i64;
        let mut imported = 0_i64;
        // 准备阶段（文件名不符、元数据不可读、非 .crate 等）跳过的条目同样计入 skipped；
        // skipped_entries 会在后续循环中继续追加内容冲突，因此必须在循环前取初始值。
        let mut skipped = i64::try_from(skipped_entries.len()).unwrap_or(i64::MAX);
        let mut conflicts = 0_i64;
        let mut pending: Vec<PreparedCrate> = Vec::new();

        for mut item in prepared {
            processed += 1;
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
            if pending.len() >= batch_size {
                let batch = std::mem::take(&mut pending);
                let (batch_imported, batch_skipped, batch_conflicts) = self
                    .commit_batch(batch, &mut versions, &mut artifacts, &mut skipped_entries)
                    .await?;
                imported += batch_imported;
                skipped += batch_skipped;
                conflicts += batch_conflicts;
                if processed >= next_report {
                    self.report_progress(processed, total);
                    next_report = processed.saturating_add(step);
                }
            }
        }
        if !pending.is_empty() {
            let batch = std::mem::take(&mut pending);
            let (batch_imported, batch_skipped, batch_conflicts) = self
                .commit_batch(batch, &mut versions, &mut artifacts, &mut skipped_entries)
                .await?;
            imported += batch_imported;
            skipped += batch_skipped;
            conflicts += batch_conflicts;
        }
        self.report_progress(processed, total);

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

    /// 提交一批待入库条目；若撞到并发导入造成的唯一键冲突，按数据库现状重新归类后重试。
    ///
    /// 返回本批最终新增、同内容跳过与内容冲突的数量。唯一冲突时整个事务已回滚，
    /// 已归类为跳过或冲突的条目只清理本次新写入的文件，不触碰既有存储文件。
    async fn commit_batch(
        &self,
        batch: Vec<PreparedCrate>,
        versions: &mut HashMap<String, String>,
        artifacts: &mut HashMap<String, ArtifactRef>,
        skipped_entries: &mut Vec<CargoImportSkippedEntry>,
    ) -> Result<(i64, i64, i64), AppError> {
        const MAX_UNIQUE_CONFLICT_RETRIES: usize = 3;
        let mut batch = batch;
        let mut imported = 0_i64;
        let mut skipped = 0_i64;
        let mut conflicts = 0_i64;
        for attempt in 0..MAX_UNIQUE_CONFLICT_RETRIES {
            match insert_batch(&self.db, &batch).await? {
                InsertBatchOutcome::Inserted => {
                    imported += i64::try_from(batch.len()).unwrap_or(i64::MAX);
                    return Ok((imported, skipped, conflicts));
                }
                InsertBatchOutcome::UniqueConflict => {
                    let (remaining, batch_skipped, batch_conflicts) = self
                        .resolve_unique_conflicts(batch, versions, artifacts, skipped_entries)
                        .await?;
                    skipped += batch_skipped;
                    conflicts += batch_conflicts;
                    if remaining.is_empty() {
                        return Ok((imported, skipped, conflicts));
                    }
                    if attempt + 1 == MAX_UNIQUE_CONFLICT_RETRIES {
                        cleanup_owned_files(&self.storage, &remaining);
                        return Err(AppError::with_message(
                            ErrorCode::InternalError,
                            "Cargo 导入在并发唯一键冲突后重试仍未完成",
                        ));
                    }
                    batch = remaining;
                }
            }
        }
        Err(AppError::with_message(
            ErrorCode::InternalError,
            "Cargo 导入批次重试状态异常",
        ))
    }

    /// 唯一键冲突回滚后，按数据库最新状态重新归类整批条目。
    async fn resolve_unique_conflicts(
        &self,
        batch: Vec<PreparedCrate>,
        versions: &mut HashMap<String, String>,
        artifacts: &mut HashMap<String, ArtifactRef>,
        skipped_entries: &mut Vec<CargoImportSkippedEntry>,
    ) -> Result<(Vec<PreparedCrate>, i64, i64), AppError> {
        let mut remaining = Vec::with_capacity(batch.len());
        let mut skipped = 0_i64;
        let mut conflicts = 0_i64;
        for mut item in batch {
            if let Some(existing_sha) = self.find_existing_version_sha(&item).await? {
                if item.new_artifact {
                    remove_quietly(&self.storage, &item.relative_path);
                }
                if let Some(existing) = self.find_artifact_by_sha(&item.sha256).await? {
                    artifacts.insert(item.sha256.clone(), existing);
                } else {
                    artifacts.remove(&item.sha256);
                }
                versions.insert(item.version_key.clone(), existing_sha.clone());
                if existing_sha.eq_ignore_ascii_case(&item.sha256) {
                    skipped += 1;
                } else {
                    conflicts += 1;
                    skipped_entries.push(CargoImportSkippedEntry {
                        path: item.declared.path.clone(),
                        crate_name: item.declared.name.clone(),
                        crate_version: item.declared.version.clone(),
                        reason: SKIP_CONTENT_CONFLICT.to_owned(),
                    });
                }
                continue;
            }
            if let Some(existing) = self.find_artifact_by_sha(&item.sha256).await? {
                if item.new_artifact {
                    remove_quietly(&self.storage, &item.relative_path);
                }
                item.storage_path = existing.storage_path.clone();
                item.file_name = existing.file_name.clone();
                item.new_artifact = false;
                artifacts.insert(item.sha256.clone(), existing);
            } else if item.new_artifact {
                artifacts.insert(
                    item.sha256.clone(),
                    ArtifactRef {
                        storage_path: item.storage_path.clone(),
                        file_name: item.file_name.clone(),
                    },
                );
            } else {
                return Err(AppError::with_message(
                    ErrorCode::InternalError,
                    "并发导入后既有 crate 制品缺失，无法复用",
                ));
            }
            remaining.push(item);
        }
        Ok((remaining, skipped, conflicts))
    }

    /// 按版本唯一键读取数据库当前摘要。
    async fn find_existing_version_sha(
        &self,
        item: &PreparedCrate,
    ) -> Result<Option<String>, AppError> {
        let registry = version_registry(&item.version_key);
        let normalized = CargoIndexPath::normalize_crate_name(&item.metadata.name);
        let rows = VersionEntity::find()
            .filter(VersionColumn::RegistryCode.eq(registry.as_str()))
            .filter(VersionColumn::CrateName.eq(normalized.as_str()))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(rows
            .into_iter()
            .find(|row| {
                version_key(&registry, &row.crate_name, &row.crate_version) == item.version_key
            })
            .map(|row| row.sha256))
    }

    /// 按摘要读取数据库当前制品存储位置。
    async fn find_artifact_by_sha(&self, sha256: &str) -> Result<Option<ArtifactRef>, AppError> {
        let row = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
            .filter(ArtifactColumn::Sha256.eq(sha256))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(row.map(|row| ArtifactRef {
            storage_path: row.storage_path,
            file_name: row.file_name,
        }))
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

        let count_i64 = |value: usize| {
            i64::try_from(value).map_err(|_| AppError::new(ErrorCode::InternalError))
        };
        Ok(CargoImportCompletenessReport {
            registry_code: registry.to_owned(),
            checked_versions: count_i64(checked.len())?,
            metadata_only_skipped: count_i64(metadata_only_entries.len())?,
            missing_dependency_count: count_i64(missing_dependencies.len())?,
            unresolved_dependency_count: count_i64(unresolved_dependencies.len())?,
            metadata_only_entries,
            missing_dependencies,
            unresolved_dependencies,
        })
    }
}

/// 计算 manifest 中未被本次导入覆盖的 crate 条目。
fn missing_manifest_crates(
    manifest: &CargoRepositoryBundleManifest,
    imported_paths: &BTreeSet<String>,
) -> Vec<CargoRepositoryBundleCrate> {
    manifest
        .crates
        .iter()
        .filter(|item| !imported_paths.contains(&item.path))
        .cloned()
        .collect()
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
            created_at: cratestack_common::time::now().fixed_offset(),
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
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn manifest_crate_requires_digest() {
        let manifest = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: "hosted".to_owned(),
            created_at: cratestack_common::time::now().fixed_offset(),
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
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn version_key_normalizes_name_and_semver() {
        let key = version_key("hosted", "Demo-Crate", "1.0.0+build.1");
        assert_eq!(key, "hosted\u{0}demo-crate\u{0}1.0.0");
        assert_eq!(version_registry(&key), "hosted");
    }

    #[test]
    fn missing_manifest_crates_reports_uncovered_entries() {
        let manifest = CargoRepositoryBundleManifest {
            format: CARGO_REPOSITORY_V2_FORMAT.to_owned(),
            repository_code: "hosted".to_owned(),
            created_at: cratestack_common::time::now().fixed_offset(),
            crates: vec![
                CargoRepositoryBundleCrate {
                    path: "crates/demo/1.0.0/demo-1.0.0.crate".to_owned(),
                    name: "demo".to_owned(),
                    version: "1.0.0".to_owned(),
                    file_name: "demo-1.0.0.crate".to_owned(),
                    size_bytes: 10,
                    sha256: "a".repeat(64),
                    yanked: false,
                    published_at: None,
                },
                CargoRepositoryBundleCrate {
                    path: "crates/demo/2.0.0/demo-2.0.0.crate".to_owned(),
                    name: "demo".to_owned(),
                    version: "2.0.0".to_owned(),
                    file_name: "demo-2.0.0.crate".to_owned(),
                    size_bytes: 10,
                    sha256: "b".repeat(64),
                    yanked: false,
                    published_at: None,
                },
            ],
        };
        let imported = BTreeSet::from(["crates/demo/1.0.0/demo-1.0.0.crate".to_owned()]);
        let missing = missing_manifest_crates(&manifest, &imported);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].path, "crates/demo/2.0.0/demo-2.0.0.crate");
    }
}
