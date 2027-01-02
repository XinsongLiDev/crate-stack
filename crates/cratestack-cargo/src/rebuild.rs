//! Cargo sparse index 重建与磁盘清单对齐。
//!
//! `CargoRegistryServiceImpl.rebuildIndex`、`CargoCrateDiskCatalogService`
//! 与 `CargoIndexService.rebuildPhysicalIndex`：先扫描 registry 相关的 `.crate` 文件
//! 补登记版本与制品，再校验并修剪不可用版本，最后用 staging 目录原子替换物理索引。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use cratestack_common::{AppError, ErrorCode, normalize_relative_slash_path};
use cratestack_infra::entity::artifact::{
    self, Column as ArtifactColumn, Entity as ArtifactEntity,
};
use cratestack_infra::entity::crate_version::{
    self, Column as VersionColumn, Entity as VersionEntity,
};
use cratestack_infra::{LocalStorage, storage_relative_slash_path};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};

use crate::index::CargoIndexPath;
use crate::line::to_index_line;
use crate::manifest::{self, CrateMetadata};
use crate::registry::normalize_registry_code;
use crate::version::{compare_for_registry_output, uniqueness_key};

/// 默认 registry 编码。
pub const DEFAULT_REGISTRY_CODE: &str = "hosted";
/// artifact 类型：Cargo crate。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// crate 文件内容类型。
pub const CRATE_CONTENT_TYPE: &str = "application/gzip";
/// 重建批量写入的单批行数。
const REBUILD_WRITE_CHUNK: usize = 200;
/// 版本来源：代理缓存。
pub const SOURCE_PROXY_CACHE: i32 = 4;

/// 重建过程统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoIndexRebuildStats {
    /// 扫描到的 crate 文件数。
    pub scanned_file_count: i64,
    /// 从磁盘补登记的版本数。
    pub registered_version_count: i64,
    /// 按磁盘文件刷新的版本数。
    pub refreshed_version_count: i64,
    /// 跳过的文件数。
    pub skipped_file_count: i64,
    /// 解析失败的文件数。
    pub failed_file_count: i64,
    /// 校验过的版本数。
    pub validated_version_count: i64,
    /// 不可用的版本数。
    pub invalid_version_count: i64,
    /// 被修剪的版本数。
    pub pruned_version_count: i64,
}

/// 索引重建结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct CargoIndexRebuildResponse {
    /// registry 编码。
    pub registry_code: String,
    /// 生成索引文件的 crate 数。
    pub crate_count: i64,
    /// 写入索引的版本数。
    pub version_count: i64,
    /// 物理索引相对路径。
    pub index_root: String,
    /// 扫描到的文件数。
    pub scanned_file_count: i64,
    /// 补登记的版本数。
    pub registered_version_count: i64,
    /// 刷新的版本数。
    pub refreshed_version_count: i64,
    /// 跳过的文件数。
    pub skipped_file_count: i64,
    /// 失败的文件数。
    pub failed_file_count: i64,
    /// 校验的版本数。
    pub validated_version_count: i64,
    /// 不可用的版本数。
    pub invalid_version_count: i64,
    /// 修剪的版本数。
    pub pruned_version_count: i64,
}

/// 重建期间复用的制品索引：sha256 小写值到制品行。
#[derive(Debug, Default)]
struct ArtifactIndex {
    by_sha256: HashMap<String, artifact::Model>,
}

impl ArtifactIndex {
    /// 按摘要取制品；摘要比较忽略大小写。
    fn get(&self, sha256: &str) -> Option<&artifact::Model> {
        self.by_sha256.get(&sha256.to_ascii_lowercase())
    }

    /// 写入或覆盖制品行。
    fn put(&mut self, record: &artifact::Model) {
        self.by_sha256
            .insert(record.sha256.to_ascii_lowercase(), record.clone());
    }
}

/// 重建期间复用的版本索引：按 (crate, 版本) 与 semver 键查找，避免逐文件查库。
#[derive(Debug, Default)]
struct VersionIndex {
    exact: HashMap<(String, String), crate_version::Model>,
    semantic: HashMap<(String, String), crate_version::Model>,
}

impl VersionIndex {
    fn put(&mut self, record: &crate_version::Model) {
        self.exact.insert(
            (record.crate_name.clone(), record.crate_version.clone()),
            record.clone(),
        );
        if let Some(key) = record.semver_key.as_ref() {
            self.semantic
                .insert((record.crate_name.clone(), key.clone()), record.clone());
        }
    }

    fn get(&self, crate_name: &str, crate_version: &str) -> Option<&crate_version::Model> {
        if let Some(record) = self
            .exact
            .get(&(crate_name.to_owned(), crate_version.to_owned()))
        {
            return Some(record);
        }
        let key = uniqueness_key(crate_version).ok()?;
        self.semantic.get(&(crate_name.to_owned(), key))
    }
}

/// 磁盘上的 crate 文件信息。
#[derive(Debug, Clone)]
struct DiskCrate {
    metadata: CrateMetadata,
    file_name: String,
    size_bytes: i64,
    sha256: String,
}

/// 重建期间累积的制品与版本写入，按唯一键去重后分批 upsert。
#[derive(Debug, Default)]
struct PendingWrites {
    /// 待写入制品，以 sha256 小写值为键，避免同一批次内重复冲突。
    artifacts: HashMap<String, artifact::ActiveModel>,
    /// 待写入版本，按 registry 内 crate 名与 SemVer 唯一键去重。
    versions: Vec<crate_version::ActiveModel>,
    /// 已登记待写入的版本唯一键。
    version_keys: std::collections::HashSet<(String, String)>,
}

/// 单次重建的内存状态：统计、预取索引、磁盘缓存与待写入批次。
#[derive(Debug, Default)]
struct RebuildState {
    stats: CargoIndexRebuildStats,
    artifacts: ArtifactIndex,
    versions: VersionIndex,
    disk_cache: HashMap<String, DiskCrate>,
    file_digests: HashMap<String, (String, i64)>,
    writes: PendingWrites,
}

/// 索引重建服务。
#[derive(Debug, Clone)]
pub struct CargoIndexRebuildService {
    db: DatabaseConnection,
    storage: LocalStorage,
}

impl CargoIndexRebuildService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self { db, storage }
    }

    /// 重建指定 registry 的 sparse index。
    pub async fn rebuild(
        &self,
        registry_code: &str,
    ) -> Result<CargoIndexRebuildResponse, AppError> {
        self.rebuild_inner(registry_code, None).await
    }

    /// 使用本地扫描已确认的逐文件摘要重建索引，避免再次读取全部 crate 文件计算 SHA-256。
    pub(crate) async fn rebuild_with_file_digests(
        &self,
        registry_code: &str,
        file_digests: &HashMap<String, (String, i64)>,
    ) -> Result<CargoIndexRebuildResponse, AppError> {
        self.rebuild_inner(registry_code, Some(file_digests)).await
    }

    async fn rebuild_inner(
        &self,
        registry_code: &str,
        file_digests: Option<&HashMap<String, (String, i64)>>,
    ) -> Result<CargoIndexRebuildResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        // 整表预取制品索引：重建逐文件/逐版本处理，命中内存索引可省掉每行一次查询。
        let mut state = RebuildState {
            artifacts: self.load_artifact_index().await?,
            versions: self.load_version_index(&registry).await?,
            file_digests: file_digests.cloned().unwrap_or_default(),
            ..Default::default()
        };

        let storage = self.storage.clone();
        let scan_registry = registry.clone();
        let files =
            tokio::task::spawn_blocking(move || collect_crate_files(&storage, &scan_registry))
                .await
                .map_err(join_error)??;

        for relative in files {
            state.stats.scanned_file_count += 1;
            if let Err(error) = self.ingest_file(&registry, &relative, &mut state).await {
                tracing::warn!(
                    registry = %registry,
                    path = %relative,
                    error = %error,
                    "扫描 crate 文件失败"
                );
                state.stats.failed_file_count += 1;
            }
        }

        // 先把扫描到的制品与版本批量落库，再读取版本表做校验与修剪。
        self.flush_writes(&mut state.writes).await?;

        let valid = self.validate_and_prune(&registry, &mut state).await?;
        // 校验阶段可能再次刷新制品记录，落库后再生成物理索引。
        self.flush_writes(&mut state.writes).await?;
        let stats = state.stats;

        let mut groups: BTreeMap<String, Vec<crate_version::Model>> = BTreeMap::new();
        for version in valid {
            groups
                .entry(version.crate_name.clone())
                .or_default()
                .push(version);
        }
        let crate_count =
            i64::try_from(groups.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let version_count = groups.values().try_fold(0_i64, |total, rows| {
            let count =
                i64::try_from(rows.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
            total
                .checked_add(count)
                .ok_or_else(|| AppError::new(ErrorCode::InternalError))
        })?;

        let storage = self.storage.clone();
        let index_registry = registry.clone();
        let index_root = tokio::task::spawn_blocking(move || {
            write_physical_index(&storage, &index_registry, &groups)
        })
        .await
        .map_err(join_error)??;

        Ok(CargoIndexRebuildResponse {
            registry_code: registry,
            crate_count,
            version_count,
            index_root,
            scanned_file_count: stats.scanned_file_count,
            registered_version_count: stats.registered_version_count,
            refreshed_version_count: stats.refreshed_version_count,
            skipped_file_count: stats.skipped_file_count,
            failed_file_count: stats.failed_file_count,
            validated_version_count: stats.validated_version_count,
            invalid_version_count: stats.invalid_version_count,
            pruned_version_count: stats.pruned_version_count,
        })
    }

    /// 扫描单个文件并补登记制品与版本。
    async fn ingest_file(
        &self,
        registry: &str,
        relative: &str,
        state: &mut RebuildState,
    ) -> Result<(), AppError> {
        if infer_registry_code(relative, DEFAULT_REGISTRY_CODE) != registry {
            state.stats.skipped_file_count += 1;
            return Ok(());
        }
        let storage = self.storage.clone();
        let relative_owned = relative.to_owned();
        let normalized = normalize_relative_slash_path(relative).ok();
        let precomputed = normalized
            .as_deref()
            .and_then(|value| state.file_digests.get(value))
            .cloned();
        let disk = tokio::task::spawn_blocking(move || {
            read_disk_crate(&storage, &relative_owned, precomputed.as_ref())
        })
        .await
        .map_err(join_error)??;
        let crate_name = CargoIndexPath::parse_crate_name(&disk.metadata.name)?;
        if let Ok(normalized) = normalize_relative_slash_path(relative) {
            state.disk_cache.insert(normalized, disk.clone());
        }
        let artifact = self.upsert_artifact(
            &crate_name,
            relative,
            &disk,
            &mut state.artifacts,
            &mut state.writes,
        )?;
        self.upsert_version(registry, &crate_name, &disk, &artifact, state)
    }

    /// 预取全部 Cargo crate 制品，按 sha256 建索引。
    ///
    /// 重建会对每个文件与每个版本反复按 sha256 查制品，一次整表取回后走内存即可。
    async fn load_artifact_index(&self) -> Result<ArtifactIndex, AppError> {
        let rows = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut index = ArtifactIndex::default();
        for row in rows {
            index.by_sha256.insert(row.sha256.to_ascii_lowercase(), row);
        }
        Ok(index)
    }

    /// 预取指定 registry 的版本记录并按 crate 名与版本建索引。
    async fn load_version_index(&self, registry: &str) -> Result<VersionIndex, AppError> {
        let rows = VersionEntity::find()
            .filter(VersionColumn::RegistryCode.eq(registry))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut index = VersionIndex::default();
        for row in rows {
            index.put(&row);
        }
        Ok(index)
    }

    /// 按 (kind, sha256) 写入或更新制品记录，命中内存索引时不查库。
    /// 按 (kind, sha256) 写入或更新制品记录，命中内存索引时不查库。
    fn upsert_artifact(
        &self,
        crate_name: &str,
        relative: &str,
        disk: &DiskCrate,
        artifacts: &mut ArtifactIndex,
        writes: &mut PendingWrites,
    ) -> Result<artifact::Model, AppError> {
        let source = infer_artifact_source(relative);
        let existing = artifacts.get(&disk.sha256).cloned();
        let now = cratestack_common::time::now().fixed_offset();
        let storage_path = match existing.as_ref() {
            Some(record) if artifact_storage_usable(&self.storage, &record.storage_path) => {
                record.storage_path.clone()
            }
            _ => relative.to_owned(),
        };
        let record = match existing {
            None => {
                let record = artifact::Model {
                    id: 0,
                    kind: ARTIFACT_KIND_CARGO_CRATE,
                    source,
                    package_name: Some(crate_name.to_owned()),
                    package_version: Some(disk.metadata.version.clone()),
                    file_name: disk.file_name.clone(),
                    storage_path: storage_path.clone(),
                    size_bytes: disk.size_bytes,
                    sha256: disk.sha256.clone(),
                    content_type: Some(CRATE_CONTENT_TYPE.to_owned()),
                    created_at: now,
                    updated_at: now,
                };
                writes.artifacts.insert(
                    disk.sha256.to_ascii_lowercase(),
                    artifact_active_model(&record, false),
                );
                record
            }
            Some(record) => {
                let changed = record.package_name.as_deref() != Some(crate_name)
                    || record.package_version.as_deref() != Some(disk.metadata.version.as_str())
                    || record.file_name != disk.file_name
                    || record.storage_path != storage_path
                    || record.size_bytes != disk.size_bytes
                    || record.content_type.as_deref() != Some(CRATE_CONTENT_TYPE)
                    || record.source != source;
                if !changed {
                    record
                } else {
                    let updated = artifact::Model {
                        id: record.id,
                        kind: ARTIFACT_KIND_CARGO_CRATE,
                        source,
                        package_name: Some(crate_name.to_owned()),
                        package_version: Some(disk.metadata.version.clone()),
                        file_name: disk.file_name.clone(),
                        storage_path: storage_path.clone(),
                        size_bytes: disk.size_bytes,
                        sha256: disk.sha256.clone(),
                        content_type: Some(CRATE_CONTENT_TYPE.to_owned()),
                        created_at: record.created_at,
                        updated_at: now,
                    };
                    writes.artifacts.insert(
                        disk.sha256.to_ascii_lowercase(),
                        artifact_active_model(&updated, updated.id > 0),
                    );
                    updated
                }
            }
        };
        artifacts.put(&record);
        Ok(record)
    }

    /// 按磁盘文件写入或刷新版本记录。
    fn upsert_version(
        &self,
        registry: &str,
        crate_name: &str,
        disk: &DiskCrate,
        artifact: &artifact::Model,
        state: &mut RebuildState,
    ) -> Result<(), AppError> {
        let pending_key = (
            crate_name.to_owned(),
            uniqueness_key(&disk.metadata.version)?,
        );
        let existing = state
            .versions
            .get(crate_name, &disk.metadata.version)
            .cloned();
        let known_record_sha = existing.as_ref().and_then(|record| {
            let key = normalize_relative_slash_path(&record.storage_path).ok()?;
            state
                .file_digests
                .get(&key)
                .map(|(sha256, _)| sha256.clone())
        });
        let RebuildState { stats, writes, .. } = state;
        if writes.version_keys.contains(&pending_key) {
            stats.skipped_file_count += 1;
            return Ok(());
        }
        if let Some(record) = existing.as_ref()
            && !record.sha256.eq_ignore_ascii_case(&artifact.sha256)
        {
            let usable = match known_record_sha.as_deref() {
                Some(sha256) => sha256.eq_ignore_ascii_case(&record.sha256),
                None => version_storage_usable(&self.storage, &record.storage_path, &record.sha256),
            };
            if usable {
                stats.skipped_file_count += 1;
                return Ok(());
            }
        }
        let source = to_crate_version_source(artifact.source);
        let now = cratestack_common::time::now().fixed_offset();
        match existing {
            None => {
                let active =
                    version_active_model(registry, crate_name, disk, artifact, source, now, None)?;
                writes.versions.push(active);
                writes.version_keys.insert(pending_key);
                stats.registered_version_count += 1;
            }
            Some(record) => {
                let mut active =
                    version_active_model(registry, crate_name, disk, artifact, source, now, None)?;
                preserve_usage(&mut active, &record);
                if refresh_differs(&record, &active) {
                    writes.versions.push(active);
                    writes.version_keys.insert(pending_key);
                    stats.refreshed_version_count += 1;
                } else {
                    stats.skipped_file_count += 1;
                }
            }
        }
        Ok(())
    }

    /// 将累积的制品与版本写入按唯一键分批 upsert。
    async fn flush_writes(&self, writes: &mut PendingWrites) -> Result<(), AppError> {
        flush_pending_writes(&self.db, writes).await
    }
    /// 校验并修剪不可用版本，返回可用版本。
    async fn validate_and_prune(
        &self,
        registry: &str,
        state: &mut RebuildState,
    ) -> Result<Vec<crate_version::Model>, AppError> {
        let rows = VersionEntity::find()
            .filter(VersionColumn::RegistryCode.eq(registry))
            .filter(VersionColumn::Source.ne(SOURCE_PROXY_CACHE))
            .order_by_asc(VersionColumn::CrateName)
            .order_by_asc(VersionColumn::CrateVersion)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        let mut valid = Vec::new();
        for row in rows {
            state.stats.validated_version_count += 1;
            // 只有确认文件不可用（Ok(false)）才修剪版本；IO、路径或数据库暂态错误
            // 必须中止本次重建，避免把临时读取失败误当成数据损坏并删除版本记录。
            let usable = self
                .validate_version(registry, &row, state)
                .await
                .map_err(|error| {
                    tracing::warn!(version = %row.id, %error, "校验 crate 版本失败，中止索引重建");
                    error
                })?;
            if usable {
                valid.push(row);
            } else {
                state.stats.invalid_version_count += 1;
                self.prune(&row).await?;
                state.stats.pruned_version_count += 1;
            }
        }
        Ok(valid)
    }

    /// 校验单个版本，可用返回 true。
    async fn validate_version(
        &self,
        registry: &str,
        row: &crate_version::Model,
        state: &mut RebuildState,
    ) -> Result<bool, AppError> {
        let relative = row.storage_path.trim().to_owned();
        if relative.is_empty() {
            return Ok(false);
        }
        let normalized = normalize_relative_slash_path(&relative).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("crate 存储路径不合法: {error}"),
            )
            .with_source(error)
        })?;
        let disk = if let Some(cached) = state.disk_cache.get(&normalized).cloned() {
            cached
        } else {
            let precomputed = state.file_digests.get(&normalized).cloned();
            if precomputed.is_none() {
                let storage = self.storage.clone();
                let expected = normalized.clone();
                let exists = tokio::task::spawn_blocking(move || -> Result<bool, AppError> {
                    let path = storage.resolve(Path::new(&expected))?;
                    Ok(path.is_file())
                })
                .await
                .map_err(join_error)??;
                if !exists {
                    return Ok(false);
                }
            }
            let storage = self.storage.clone();
            let relative_owned = row.storage_path.trim().to_owned();
            tokio::task::spawn_blocking(move || {
                read_disk_crate(&storage, &relative_owned, precomputed.as_ref())
            })
            .await
            .map_err(join_error)??
        };
        let crate_name = CargoIndexPath::parse_crate_name(&disk.metadata.name)?;
        if crate_name != row.crate_name || disk.metadata.version != row.crate_version {
            return Ok(false);
        }
        let artifact = self.upsert_artifact(
            &crate_name,
            &row.storage_path,
            &disk,
            &mut state.artifacts,
            &mut state.writes,
        )?;
        // `row` 已经是 crate_version 记录，其 source 值就是版本来源枚举，
        // 不能再按 artifact -> version 的映射二次转换，否则 CLI 上传(3)
        // 会被误映射为代理缓存(4)，导致重建后版本从稀疏索引与下载接口消失。
        let source = row.source;
        let now = cratestack_common::time::now().fixed_offset();
        let mut active =
            version_active_model(registry, &crate_name, &disk, &artifact, source, now, None)?;
        preserve_usage(&mut active, row);
        if refresh_differs(row, &active) {
            state.writes.versions.push(active);
        }
        Ok(true)
    }

    /// 删除不可用版本记录。
    async fn prune(&self, row: &crate_version::Model) -> Result<(), AppError> {
        VersionEntity::delete_by_id(row.id)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }
}

/// 把制品记录转换为 ActiveModel；新制品不显式写入主键。
fn artifact_active_model(record: &artifact::Model, with_id: bool) -> artifact::ActiveModel {
    artifact::ActiveModel {
        id: if with_id {
            Set(record.id)
        } else {
            sea_orm::ActiveValue::NotSet
        },
        kind: Set(record.kind),
        source: Set(record.source),
        package_name: Set(record.package_name.clone()),
        package_version: Set(record.package_version.clone()),
        file_name: Set(record.file_name.clone()),
        storage_path: Set(record.storage_path.clone()),
        size_bytes: Set(record.size_bytes),
        sha256: Set(record.sha256.clone()),
        content_type: Set(record.content_type.clone()),
        created_at: Set(record.created_at),
        updated_at: Set(record.updated_at),
    }
}

/// 将累积写入按唯一键分批 upsert。
///
/// 版本只更新磁盘派生字段，保留发布者、下载统计、上游发布时间与 yanked 等使用侧状态。
async fn flush_pending_writes(
    db: &DatabaseConnection,
    writes: &mut PendingWrites,
) -> Result<(), AppError> {
    if !writes.artifacts.is_empty() {
        let actives: Vec<artifact::ActiveModel> =
            writes.artifacts.drain().map(|(_, row)| row).collect();
        for chunk in actives.chunks(REBUILD_WRITE_CHUNK) {
            ArtifactEntity::insert_many(chunk.to_vec())
                .on_conflict(
                    OnConflict::columns([ArtifactColumn::Kind, ArtifactColumn::Sha256])
                        .update_columns([
                            ArtifactColumn::Source,
                            ArtifactColumn::PackageName,
                            ArtifactColumn::PackageVersion,
                            ArtifactColumn::FileName,
                            ArtifactColumn::StoragePath,
                            ArtifactColumn::SizeBytes,
                            ArtifactColumn::ContentType,
                            ArtifactColumn::UpdatedAt,
                        ])
                        .to_owned(),
                )
                .exec_without_returning(db)
                .await
                .map_err(map_db_error)?;
        }
    }
    if !writes.versions.is_empty() {
        let actives = std::mem::take(&mut writes.versions);
        for chunk in actives.chunks(REBUILD_WRITE_CHUNK) {
            VersionEntity::insert_many(chunk.to_vec())
                .on_conflict(
                    OnConflict::columns([
                        VersionColumn::RegistryCode,
                        VersionColumn::CrateName,
                        VersionColumn::SemverKey,
                    ])
                    .update_columns([
                        VersionColumn::CrateDisplayName,
                        VersionColumn::CrateVersion,
                        VersionColumn::SemverKey,
                        VersionColumn::DependenciesJson,
                        VersionColumn::FeaturesJson,
                        VersionColumn::Features2Json,
                        VersionColumn::Links,
                        VersionColumn::RustVersion,
                        VersionColumn::Description,
                        VersionColumn::License,
                        VersionColumn::LicenseFile,
                        VersionColumn::Readme,
                        VersionColumn::Documentation,
                        VersionColumn::Homepage,
                        VersionColumn::Repository,
                        VersionColumn::KeywordsJson,
                        VersionColumn::CategoriesJson,
                        VersionColumn::SizeBytes,
                        VersionColumn::Sha256,
                        VersionColumn::FileName,
                        VersionColumn::StoragePath,
                        VersionColumn::Source,
                        VersionColumn::UpdatedAt,
                    ])
                    .to_owned(),
                )
                .exec_without_returning(db)
                .await
                .map_err(map_db_error)?;
        }
    }
    writes.version_keys.clear();
    Ok(())
}

/// 构造版本 ActiveModel。
fn version_active_model(
    registry: &str,
    crate_name: &str,
    disk: &DiskCrate,
    artifact: &artifact::Model,
    source: i32,
    now: chrono::DateTime<chrono::FixedOffset>,
    id: Option<i64>,
) -> Result<crate_version::ActiveModel, AppError> {
    let display_name = CargoIndexPath::normalize_crate_display_name(&disk.metadata.name)?;
    let semver_key = uniqueness_key(&disk.metadata.version)?;
    Ok(crate_version::ActiveModel {
        id: match id {
            Some(value) => Set(value),
            None => sea_orm::ActiveValue::NotSet,
        },
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(display_name)),
        crate_version: Set(disk.metadata.version.clone()),
        semver_key: Set(Some(semver_key)),
        dependencies_json: Set(default_string(&disk.metadata.dependencies_json, "[]")),
        features_json: Set(default_string(&disk.metadata.features_json, "{}")),
        features2_json: Set(disk.metadata.features2_json.clone()),
        links: Set(disk.metadata.links.clone()),
        rust_version: Set(disk.metadata.rust_version.clone()),
        description: Set(normalize_optional(disk.metadata.description.as_deref())),
        license: Set(normalize_optional(disk.metadata.license.as_deref())),
        license_file: Set(normalize_optional(disk.metadata.license_file.as_deref())),
        readme: Set(normalize_optional(disk.metadata.readme.as_deref())),
        documentation: Set(normalize_optional(disk.metadata.documentation.as_deref())),
        homepage: Set(normalize_optional(disk.metadata.homepage.as_deref())),
        repository: Set(normalize_optional(disk.metadata.repository.as_deref())),
        keywords_json: Set(disk.metadata.keywords_json.clone()),
        categories_json: Set(disk.metadata.categories_json.clone()),
        publisher: Set(None),
        downloads: Set(0),
        last_downloaded_at: Set(None),
        published_at: Set(None),
        yanked: Set(false),
        size_bytes: Set(disk.size_bytes),
        sha256: Set(artifact.sha256.clone()),
        file_name: Set(disk.file_name.clone()),
        storage_path: Set(artifact.storage_path.clone()),
        source: Set(source),
        created_at: Set(now),
        updated_at: Set(now),
    })
}

/// 刷新磁盘元数据时保留使用侧字段，避免重建把下载统计与发布者清零。
fn preserve_usage(active: &mut crate_version::ActiveModel, existing: &crate_version::Model) {
    active.publisher = Set(existing.publisher.clone());
    active.downloads = Set(existing.downloads);
    active.last_downloaded_at = Set(existing.last_downloaded_at);
    active.published_at = Set(existing.published_at);
    // yanked 是用户侧状态，磁盘文件没有该信息，重建时不得复活已撤回版本。
    active.yanked = Set(existing.yanked);
}

/// 判断刷新后的字段是否有变化。
fn refresh_differs(existing: &crate_version::Model, active: &crate_version::ActiveModel) -> bool {
    fn changed_text(value: &sea_orm::ActiveValue<String>, current: &str) -> bool {
        matches!(value, Set(next) if next != current)
    }
    fn changed_optional(
        value: &sea_orm::ActiveValue<Option<String>>,
        current: &Option<String>,
    ) -> bool {
        matches!(value, Set(next) if next != current)
    }
    changed_text(&active.crate_name, &existing.crate_name)
        || changed_optional(&active.crate_display_name, &existing.crate_display_name)
        || changed_text(&active.crate_version, &existing.crate_version)
        || changed_optional(&active.semver_key, &existing.semver_key)
        || changed_text(&active.dependencies_json, &existing.dependencies_json)
        || changed_text(&active.features_json, &existing.features_json)
        || changed_optional(&active.features2_json, &existing.features2_json)
        || changed_optional(&active.links, &existing.links)
        || changed_optional(&active.rust_version, &existing.rust_version)
        || changed_optional(&active.description, &existing.description)
        || changed_optional(&active.license, &existing.license)
        || changed_optional(&active.license_file, &existing.license_file)
        || changed_optional(&active.readme, &existing.readme)
        || changed_optional(&active.documentation, &existing.documentation)
        || changed_optional(&active.homepage, &existing.homepage)
        || changed_optional(&active.repository, &existing.repository)
        || changed_optional(&active.keywords_json, &existing.keywords_json)
        || changed_optional(&active.categories_json, &existing.categories_json)
        || matches!(&active.size_bytes, Set(next) if *next != existing.size_bytes)
        || changed_text(&active.sha256, &existing.sha256)
        || changed_text(&active.file_name, &existing.file_name)
        || changed_text(&active.storage_path, &existing.storage_path)
        || matches!(&active.yanked, Set(next) if *next != existing.yanked)
        || matches!(&active.source, Set(next) if *next != existing.source)
}

/// 收集 registry 相关目录下的 crate 文件相对路径。
fn collect_crate_files(storage: &LocalStorage, registry: &str) -> Result<Vec<String>, AppError> {
    let root = absolute_root(storage)?;
    let mut visited = BTreeSet::new();
    for relative_root in scan_roots(registry) {
        let path = storage.resolve(&relative_root)?;
        let mut files = Vec::new();
        collect_recursive(&path, &mut files);
        for file in files {
            if let Some(relative) = storage_relative_slash_path(&file, &root) {
                visited.insert(relative);
            }
        }
    }
    Ok(visited.into_iter().collect())
}

/// 递归收集目录下的 crate 文件。
fn collect_recursive(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_recursive(&path, out);
        } else if path.is_file()
            && path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("crate"))
        {
            out.push(path);
        }
    }
}

/// 扫描根目录列表。
fn scan_roots(registry: &str) -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("cargo").join(registry).join("uploads"),
        PathBuf::from("cargo").join("hosted").join(registry),
        PathBuf::from("cargo").join("mirror").join(registry),
        PathBuf::from("cargo")
            .join("proxy-cache")
            .join(registry)
            .join("crates"),
    ];
    if registry == DEFAULT_REGISTRY_CODE {
        roots.push(PathBuf::from("cargo").join("hosted").join("imports"));
    } else {
        roots.push(PathBuf::from("cargo").join(registry).join("imports"));
    }
    roots
}

/// 读取磁盘 crate 文件的元数据、大小与摘要。
fn read_disk_crate(
    storage: &LocalStorage,
    relative: &str,
    precomputed: Option<&(String, i64)>,
) -> Result<DiskCrate, AppError> {
    let normalized = normalize_relative_slash_path(relative).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("crate 存储路径不合法: {error}"),
        )
        .with_source(error)
    })?;
    let path = storage.resolve(Path::new(&normalized))?;
    let metadata = manifest::read_metadata(&path)?;
    let (sha256, size_bytes) = match precomputed {
        Some((sha256, size_bytes)) => (sha256.clone(), *size_bytes),
        None => {
            let size_bytes = i64::try_from(std::fs::metadata(&path).map_err(io_error)?.len())
                .map_err(|_| AppError::new(ErrorCode::InternalError))?;
            (sha256_file(&path)?, size_bytes)
        }
    };
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    Ok(DiskCrate {
        metadata,
        file_name,
        size_bytes,
        sha256,
    })
}

/// 计算文件 SHA-256。
fn sha256_file(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

/// 写入物理索引并原子替换正式目录。
fn write_physical_index(
    storage: &LocalStorage,
    registry: &str,
    groups: &BTreeMap<String, Vec<crate_version::Model>>,
) -> Result<String, AppError> {
    let index_root = format!("cargo/index/{registry}");
    let staging_root = format!("cargo/index/{registry}.staging-{}", uuid::Uuid::new_v4());
    let staging_path = storage.resolve(Path::new(&staging_root))?;
    if staging_path.exists() {
        std::fs::remove_dir_all(&staging_path).map_err(io_error)?;
    }
    std::fs::create_dir_all(&staging_path).map_err(io_error)?;

    let written = (|| -> Result<(), AppError> {
        for (crate_name, versions) in groups {
            let mut rows = versions.clone();
            rows.sort_by(|left, right| {
                compare_for_registry_output(
                    left.yanked,
                    &left.crate_version,
                    right.yanked,
                    &right.crate_version,
                )
            });
            let mut body = String::new();
            for row in &rows {
                let line = to_index_line(row)?;
                let encoded = serde_json::to_string(&line).map_err(|error| {
                    AppError::with_message(
                        ErrorCode::CargoExportJsonInvalid,
                        "Cargo index 无法序列化",
                    )
                    .with_source(error)
                })?;
                body.push_str(&encoded);
                body.push('\n');
            }
            let relative =
                Path::new(&staging_root).join(CargoIndexPath::to_index_path(crate_name)?);
            storage.save(&relative, &mut Cursor::new(body.into_bytes()))?;
        }
        Ok(())
    })();

    if let Err(error) = written {
        if let Err(cleanup_error) = std::fs::remove_dir_all(&staging_path) {
            tracing::warn!(
                path = %staging_path.display(),
                error = %cleanup_error,
                "清理 Cargo 索引 staging 目录失败"
            );
        }
        return Err(error);
    }

    let final_path = storage.resolve(Path::new(&index_root))?;
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    let backup_path = final_path.with_file_name(format!(
        "{}.backup-{}",
        final_path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(registry),
        uuid::Uuid::new_v4()
    ));
    let had_previous = final_path.exists();
    if had_previous {
        move_directory(&final_path, &backup_path)?;
    }
    if let Err(error) = move_directory(&staging_path, &final_path) {
        if had_previous
            && !final_path.exists()
            && backup_path.exists()
            && let Err(rollback_error) = move_directory(&backup_path, &final_path)
        {
            tracing::error!(
                original_error = %error,
                rollback_error = %rollback_error,
                backup = %backup_path.display(),
                target = %final_path.display(),
                "Cargo 索引替换失败且回滚失败，需要人工恢复备份目录"
            );
        }
        if let Err(cleanup_error) = std::fs::remove_dir_all(&staging_path) {
            tracing::warn!(
                path = %staging_path.display(),
                error = %cleanup_error,
                "Cargo 索引替换失败后清理 staging 目录失败"
            );
        }
        return Err(error);
    }
    if had_previous && let Err(cleanup_error) = std::fs::remove_dir_all(&backup_path) {
        tracing::warn!(
            path = %backup_path.display(),
            error = %cleanup_error,
            "清理 Cargo 索引备份目录失败"
        );
    }
    Ok(index_root)
}

/// 移动目录，跨设备时退回复制后删除。
fn move_directory(source: &Path, target: &Path) -> Result<(), AppError> {
    match std::fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_directory(source, target)?;
            std::fs::remove_dir_all(source).map_err(io_error)
        }
        Err(error) => Err(io_error(error)),
    }
}

/// 递归复制目录。
fn copy_directory(source: &Path, target: &Path) -> Result<(), AppError> {
    std::fs::create_dir_all(target).map_err(io_error)?;
    let entries = std::fs::read_dir(source).map_err(io_error)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let destination = target.join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path, &destination)?;
        } else {
            std::fs::copy(&path, &destination).map_err(io_error)?;
        }
    }
    Ok(())
}

/// 存储根目录的绝对路径。
fn absolute_root(storage: &LocalStorage) -> Result<PathBuf, AppError> {
    std::path::absolute(storage.root()).map_err(io_error)
}

/// 判断制品记录的存储路径是否可用。
fn artifact_storage_usable(storage: &LocalStorage, relative: &str) -> bool {
    if relative.trim().is_empty() {
        return false;
    }
    let Ok(normalized) = normalize_relative_slash_path(relative) else {
        return false;
    };
    match storage.resolve(Path::new(&normalized)) {
        Ok(path) => path.is_file(),
        Err(_) => false,
    }
}

/// 判断版本记录的存储路径与摘要是否匹配。
fn version_storage_usable(storage: &LocalStorage, relative: &str, sha256: &str) -> bool {
    if relative.trim().is_empty() || sha256.is_empty() {
        return false;
    }
    let Ok(normalized) = normalize_relative_slash_path(relative) else {
        return false;
    };
    let Ok(path) = storage.resolve(Path::new(&normalized)) else {
        return false;
    };
    if !path.is_file() {
        return false;
    }
    sha256_file(&path).is_ok_and(|actual| actual.eq_ignore_ascii_case(sha256))
}

/// 从相对路径推断 registry 编码。
pub fn infer_registry_code(relative_path: &str, default_registry: &str) -> String {
    let default = normalize_registry(default_registry);
    let normalized = relative_path.trim().replace('\\', "/");
    if normalized.is_empty() || !normalized.starts_with("cargo/") {
        return default;
    }
    let segments: Vec<&str> = normalized.split('/').collect();
    if segments.len() < 2 {
        return default;
    }
    match segments[1] {
        "hosted" => {
            if segments.len() >= 3 {
                let second = segments[2];
                if second != "imports" && second != "uploads" {
                    return normalize_registry(second);
                }
            }
            default
        }
        "mirror" | "proxy-cache" => {
            if segments.len() >= 3 {
                normalize_registry(segments[2])
            } else {
                default
            }
        }
        other => normalize_registry(other),
    }
}

/// 推断制品来源 code。
pub fn infer_artifact_source(relative_path: &str) -> i32 {
    let normalized = relative_path.replace('\\', "/");
    if normalized.starts_with("cargo/proxy-cache/") {
        return 3;
    }
    if normalized.starts_with("cargo/mirror/") {
        return 4;
    }
    if normalized.starts_with("cargo/hosted/imports/") {
        return 2;
    }
    if normalized.starts_with("cargo/hosted/") {
        return 5;
    }
    2
}

/// 制品来源 code 转版本来源 code。
pub fn to_crate_version_source(artifact_source: i32) -> i32 {
    match artifact_source {
        5 => 1,
        1 => 2,
        2 => 3,
        3 => 4,
        4 => 5,
        6 => 6,
        _ => 3,
    }
}

fn normalize_registry(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_REGISTRY_CODE.to_owned()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

fn default_string(value: &str, default: &str) -> String {
    if value.trim().is_empty() {
        default.to_owned()
    } else {
        value.to_owned()
    }
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "索引重建任务失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "索引重建文件操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "索引重建数据库操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn test_crate_archive(name: &str, version: &str) -> Vec<u8> {
        let manifest = format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n");
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let mut header = tar::Header::new_gnu();
            header.set_size(manifest.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    format!("{name}-{version}/Cargo.toml"),
                    manifest.as_bytes(),
                )
                .expect("写入 tar 失败");
            builder.finish().expect("结束 tar 失败");
        }
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tar_bytes).expect("写入 gzip 失败");
        encoder.finish().expect("结束 gzip 失败")
    }

    #[test]
    fn read_disk_crate_reuses_precomputed_digest_and_size() {
        let root = std::env::temp_dir().join(format!(
            "cratestack-rebuild-digest-{}",
            uuid::Uuid::new_v4()
        ));
        let relative = "cargo/hosted/hosted/demo/0.1.0/demo-0.1.0.crate";
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("crate 目录存在")).expect("创建目录失败");
        std::fs::write(&path, test_crate_archive("demo", "0.1.0")).expect("写入 crate 失败");
        let storage = LocalStorage::new(&root, false);
        let precomputed = ("f".repeat(64), 1234_i64);

        let reused = read_disk_crate(&storage, relative, Some(&precomputed)).expect("读取失败");
        assert_eq!(reused.metadata.name, "demo");
        assert_eq!(reused.metadata.version, "0.1.0");
        assert_eq!(reused.sha256, precomputed.0);
        assert_eq!(reused.size_bytes, precomputed.1);

        let computed = read_disk_crate(&storage, relative, None).expect("读取失败");
        assert_ne!(computed.sha256, precomputed.0);
        assert_eq!(
            computed.size_bytes,
            i64::try_from(std::fs::metadata(&path).expect("元数据").len()).expect("大小")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn version_model(yanked: bool) -> crate_version::Model {
        crate_version::Model {
            id: 1,
            registry_code: DEFAULT_REGISTRY_CODE.to_owned(),
            crate_name: "serde".to_owned(),
            crate_display_name: Some("serde".to_owned()),
            crate_version: "1.0.0".to_owned(),
            semver_key: Some("1.0.0".to_owned()),
            dependencies_json: "[]".to_owned(),
            features_json: "{}".to_owned(),
            features2_json: None,
            links: None,
            rust_version: None,
            description: None,
            license: None,
            license_file: None,
            readme: None,
            documentation: None,
            homepage: None,
            repository: None,
            keywords_json: None,
            categories_json: None,
            publisher: None,
            downloads: 0,
            last_downloaded_at: None,
            published_at: None,
            yanked,
            size_bytes: 10,
            sha256: "0".repeat(64),
            file_name: "serde-1.0.0.crate".to_owned(),
            storage_path: "cargo/hosted/serde-1.0.0.crate".to_owned(),
            source: 1,
            created_at: cratestack_common::time::now().fixed_offset(),
            updated_at: cratestack_common::time::now().fixed_offset(),
        }
    }

    #[test]
    fn preserve_usage_keeps_yanked_state() {
        let existing = version_model(true);
        let mut active = crate_version::ActiveModel::from(existing.clone());
        active.yanked = Set(false);
        preserve_usage(&mut active, &existing);
        assert!(matches!(active.yanked, Set(true)));
    }

    #[test]
    fn refresh_differs_detects_yanked_change() {
        let existing = version_model(false);
        let mut active = crate_version::ActiveModel::from(existing.clone());
        active.yanked = Set(true);
        assert!(refresh_differs(&existing, &active));
        active.yanked = Set(false);
        assert!(!refresh_differs(&existing, &active));
    }

    #[test]
    fn infers_registry_from_storage_path() {
        assert_eq!(
            infer_registry_code("cargo/hosted/hosted/serde/1.0.0/a.crate", "hosted"),
            "hosted"
        );
        assert_eq!(
            infer_registry_code("cargo/hosted/imports/a.crate", "hosted"),
            "hosted"
        );
        assert_eq!(
            infer_registry_code("cargo/mirror/acme/a.crate", "hosted"),
            "acme"
        );
        assert_eq!(
            infer_registry_code("cargo/proxy-cache/acme/crates/a.crate", "hosted"),
            "acme"
        );
        assert_eq!(infer_registry_code("other/a.crate", "hosted"), "hosted");
    }

    #[test]
    fn infers_artifact_source_from_path() {
        assert_eq!(
            infer_artifact_source("cargo/proxy-cache/hosted/crates/a.crate"),
            3
        );
        assert_eq!(infer_artifact_source("cargo/mirror/hosted/a.crate"), 4);
        assert_eq!(infer_artifact_source("cargo/hosted/imports/a.crate"), 2);
        assert_eq!(infer_artifact_source("cargo/hosted/hosted/a.crate"), 5);
        assert_eq!(infer_artifact_source("cargo/acme/uploads/a.crate"), 2);
    }

    #[test]
    fn maps_artifact_source_to_version_source() {
        assert_eq!(to_crate_version_source(5), 1);
        assert_eq!(to_crate_version_source(1), 2);
        assert_eq!(to_crate_version_source(2), 3);
        assert_eq!(to_crate_version_source(3), 4);
        assert_eq!(to_crate_version_source(4), 5);
        assert_eq!(to_crate_version_source(6), 6);
    }

    #[test]
    fn normalizes_optional_text() {
        assert_eq!(normalize_optional(Some("  x  ")), Some("x".to_owned()));
        assert_eq!(normalize_optional(Some("   ")), None);
        assert_eq!(normalize_optional(None), None);
    }
}
