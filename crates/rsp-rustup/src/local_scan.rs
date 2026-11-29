//! rustup 本地扫描：收件箱导入、元数据重建、存储对账、快照统计与 channel 指针恢复。
//!
//! 对齐 Java 版 LocalScanImportService、LocalScanStorageIndexer 的 rustup 分支。
//! 收件箱遍历、静默期判断与归档由 Cargo 扫描驱动统一负责，本模块通过
//! RustupScanDelegate 注入 rustup 域的导入、重建与对账步骤。

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::LocalStorage;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::rustup_channel_pointer::{Column as PointerColumn, Entity as PointerEntity};
use rsp_infra::entity::rustup_package_file::{self, Column as FileColumn, Entity as FileEntity};
use rsp_infra::entity::rustup_snapshot::{
    self, Column as SnapshotColumn, Entity as SnapshotEntity,
};
use rsp_infra::entity::rustup_target_matrix::{
    self, Column as MatrixColumn, Entity as MatrixEntity,
};
use rsp_platform::environment::EnvironmentService;
use rsp_platform::local_scan::{
    RustupImportOutcome, RustupScanDelegate, RustupScanFileType, RustupScanSink,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set,
};

use crate::bundle::importer::RustupRepositoryV2Importer;
use crate::channel_service::POINTER_STATUS_PROMOTED;
use crate::channel_service::{PromoteRustupChannelRequest, RustupChannelService};
use crate::digest::{normalize_sha256, sha256_file};
use crate::manifest::parse_manifest;
use crate::path::{DIST_CACHE_ROOT, ROLLING_CHANNELS, dist_cache_path, parse_identity};
use crate::registry::{
    ARTIFACT_KIND_RUSTUP_FILE, ARTIFACT_SOURCE_PROXY_CACHE, RUSTUP_CONTENT_TYPE,
};

/// rustup 单文件上传落盘目录。
pub const RUSTUP_UPLOADS_ROOT: &str = "rustup/uploads";
/// rustup 正式存储参与对账的根目录。
pub const RUSTUP_STORAGE_ROOTS: [&str; 2] = [DIST_CACHE_ROOT, RUSTUP_UPLOADS_ROOT];
/// 制品来源：命令行上传。
const ARTIFACT_SOURCE_CLI_UPLOAD: i32 = 2;
/// 制品来源：本地扫描。
const ARTIFACT_SOURCE_LOCAL_SCAN: i32 = 6;
/// 包文件状态：待下载。
const PACKAGE_FILE_STATUS_PENDING: i32 = 1;
/// 包文件状态：已下载。
const PACKAGE_FILE_STATUS_DOWNLOADED: i32 = 3;
/// 包文件状态：失败。
const PACKAGE_FILE_STATUS_FAILED: i32 = 4;
/// 快照状态：待下载。
const SNAPSHOT_STATUS_PENDING: i32 = 1;
/// 快照状态：同步中。
const SNAPSHOT_STATUS_RUNNING: i32 = 2;
/// 快照状态：成功。
const SNAPSHOT_STATUS_SUCCESS: i32 = 3;
/// 快照状态：失败。
const SNAPSHOT_STATUS_FAILED: i32 = 4;
/// 快照同步模式：仅元数据。
const SNAPSHOT_MODE_METADATA: i32 = 1;
/// 本地文件缺失时的包文件提示。
const MISSING_FILE_MESSAGE: &str = "本地文件缺失，等待重新下载";
/// SHA-256 不一致时的包文件提示。
const SHA_MISMATCH_MESSAGE: &str = "本地文件 SHA-256 与 manifest 期望值不一致";
/// 滚动 channel 自动提升的操作说明。
const PROMOTE_DESCRIPTION: &str = "本地扫描自动恢复 channel 指针";

/// rustup 本地扫描服务。
#[derive(Debug, Clone)]
pub struct RustupLocalScanService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
}

impl RustupLocalScanService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        Self {
            db,
            storage,
            config,
        }
    }

    /// 数据库连接。
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 本地存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    /// 导入收件箱中的 rustup 单文件。
    async fn import_single_file(
        &self,
        file: &Path,
        file_name: &str,
    ) -> Result<RustupImportOutcome, AppError> {
        let environment = EnvironmentService::new(self.config.clone())
            .current_environment()
            .await;
        if !environment.direct_upload_allowed {
            return Ok(RustupImportOutcome::skipped(
                1,
                "当前部署模式禁止 rustup 单文件导入，请使用 rustup 离线包",
            ));
        }
        if !file.is_file() {
            return Err(AppError::new(ErrorCode::UploadFileEmpty));
        }
        let relative = format!(
            "{RUSTUP_UPLOADS_ROOT}/{}-{}",
            uuid::Uuid::new_v4(),
            file_name
        );
        let storage = self.storage.clone();
        let source = file.to_path_buf();
        let relative_for_save = relative.clone();
        let stored = tokio::task::spawn_blocking(move || {
            storage.save_file(Path::new(&relative_for_save), &source)
        })
        .await
        .map_err(join_error)??;
        let existing = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
            .filter(ArtifactColumn::Sha256.eq(stored.sha256.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if existing.is_some() {
            let storage = self.storage.clone();
            let cleanup = relative.clone();
            let _ = tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup))).await;
            return Ok(RustupImportOutcome::imported(
                1,
                format!("rustup 文件已导入: {file_name}"),
            ));
        }
        let registry = crate::registry::RustupArtifactRegistryService::new(
            self.db.clone(),
            self.storage.clone(),
        );
        if let Err(error) = registry
            .register_artifact(ARTIFACT_SOURCE_CLI_UPLOAD, None, None, file_name, &stored)
            .await
        {
            let storage = self.storage.clone();
            let cleanup = relative.clone();
            let _ = tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup))).await;
            return Err(error);
        }
        Ok(RustupImportOutcome::imported(
            1,
            format!("rustup 文件已导入: {file_name}"),
        ))
    }

    /// 导入 rustup v2 仓库离线包。
    async fn import_repository_bundle(&self, file: &Path) -> Result<RustupImportOutcome, AppError> {
        let importer = RustupRepositoryV2Importer::new(self.db.clone(), self.storage.clone());
        let responses = importer.import_bundle(file.to_path_buf(), None).await?;
        let imported: i64 = responses.iter().map(|item| item.imported_files).sum();
        let skipped: i64 = responses.iter().map(|item| item.skipped_files).sum();
        Ok(RustupImportOutcome {
            imported: imported.max(1),
            skipped,
            message: "rustup v2 仓库包已导入".to_owned(),
        })
    }
}
impl RustupScanDelegate for RustupLocalScanService {
    fn import_inbox_file<'a>(
        &'a self,
        file: &'a Path,
        file_type: RustupScanFileType,
    ) -> Pin<Box<dyn Future<Output = Result<RustupImportOutcome, AppError>> + Send + 'a>> {
        Box::pin(async move {
            match file_type {
                RustupScanFileType::RustupFile => {
                    let file_name = file
                        .file_name()
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.import_single_file(file, &file_name).await
                }
                RustupScanFileType::RustupRepositoryBundle => {
                    self.import_repository_bundle(file).await
                }
                RustupScanFileType::MetadataRecord => Ok(RustupImportOutcome::skipped(
                    1,
                    "元数据记录不能作为导入文件处理",
                )),
            }
        })
    }

    fn rebuild_metadata<'a>(
        &'a self,
        storage_root: &'a Path,
        dry_run: bool,
        sink: &'a mut dyn RustupScanSink,
    ) -> Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>> {
        Box::pin(async move {
            self.rebuild_rustup_package_metadata(storage_root, dry_run, None, sink)
                .await?;
            self.refresh_rustup_snapshot_counters(dry_run, sink).await?;
            self.promote_rolling_channel_snapshots(storage_root, dry_run, sink)
                .await?;
            Ok(())
        })
    }

    fn reconcile_storage<'a>(
        &'a self,
        storage_root: &'a Path,
        dry_run: bool,
        sink: &'a mut dyn RustupScanSink,
    ) -> Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>> {
        Box::pin(async move {
            let root = storage_root.to_path_buf();
            let index = tokio::task::spawn_blocking(move || build_storage_index(&root))
                .await
                .map_err(join_error)??;
            self.rebuild_snapshots_from_local_manifests(storage_root, dry_run, &index, sink)
                .await?;
            self.rebuild_rustup_package_metadata(storage_root, dry_run, Some(&index), sink)
                .await?;
            self.reconcile_rustup_storage(storage_root, dry_run, &index, sink)
                .await?;
            self.refresh_rustup_snapshot_counters(dry_run, sink).await?;
            self.promote_rolling_channel_snapshots(storage_root, dry_run, sink)
                .await?;
            Ok(())
        })
    }

    fn count_payload_files(&self, storage_root: &Path) -> i64 {
        let mut total = 0_i64;
        for root in RUSTUP_STORAGE_ROOTS {
            let directory = storage_root.join(root);
            if !directory.is_dir() {
            } else {
                let mut files = Vec::new();
                collect_regular_files(&directory, &mut files);
                total += files.iter().filter(|path| is_payload_file(path)).count() as i64;
            }
        }
        total
    }
}

/// 本地 rustup 存储文件索引：按 SHA-256 与文件名双路检索。
#[derive(Debug, Default)]
struct StorageIndex {
    by_sha256: HashMap<String, PathBuf>,
    by_file_name: HashMap<String, Vec<PathBuf>>,
}

impl StorageIndex {
    /// 按 SHA-256 命中唯一文件。
    fn find_by_sha256(&self, sha256: Option<&str>) -> Option<&PathBuf> {
        let key = normalize_sha256(sha256)?;
        self.by_sha256.get(&key)
    }

    /// 按文件名命中唯一文件，候选必须位于存储根目录内。
    fn find_unique_by_file_name(&self, file_name: &str, root: &Path) -> Option<&PathBuf> {
        let candidates = self.by_file_name.get(file_name)?;
        let matched: Vec<&PathBuf> = candidates
            .iter()
            .filter(|path| path.starts_with(root))
            .collect();
        if matched.len() == 1 {
            matched.first().copied()
        } else {
            None
        }
    }
}

/// 构建 rustup 正式存储索引，只收录可登记为制品的文件。
fn build_storage_index(storage_root: &Path) -> Result<StorageIndex, AppError> {
    let mut index = StorageIndex::default();
    for root in RUSTUP_STORAGE_ROOTS {
        let directory = storage_root.join(root);
        if !directory.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_regular_files(&directory, &mut files);
        files.sort();
        for file in files {
            if !is_payload_file(&file) {
                continue;
            }
            let sha256 = sha256_file(&file)?;
            if let Some(name) = file.file_name().and_then(|value| value.to_str()) {
                index
                    .by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(file.clone());
            }
            index.by_sha256.entry(sha256).or_insert(file);
        }
    }
    Ok(index)
}

impl RustupLocalScanService {
    /// 从本地 manifest 重建快照、包文件与工具链矩阵。
    async fn rebuild_snapshots_from_local_manifests(
        &self,
        storage_root: &Path,
        dry_run: bool,
        index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let dist_root = storage_root.join(DIST_CACHE_ROOT);
        if !dist_root.is_dir() {
            return Ok(());
        }
        let mut files = Vec::new();
        collect_manifest_files(&dist_root, 4, &mut files);
        files.sort();
        for file in files {
            let relative = storage_relative_path(&file, storage_root);
            if let Err(error) = self
                .scan_manifest_file(storage_root, &file, &relative, dry_run, index, sink)
                .await
            {
                sink.record_failed(
                    &relative,
                    RustupScanFileType::MetadataRecord,
                    &format!("处理 manifest 失败：{}", safe_message(&error)),
                );
            }
        }
        Ok(())
    }

    /// 处理单个本地 manifest 文件。
    async fn scan_manifest_file(
        &self,
        storage_root: &Path,
        file: &Path,
        relative: &str,
        dry_run: bool,
        index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let file_name = file
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let version = file_name
            .trim_start_matches("channel-rust-")
            .trim_end_matches(".toml")
            .to_owned();
        sink.increment_scanned();
        let text = read_text_file(file).await?;
        let manifest = parse_manifest(&text, Some(version.as_str()))?;
        let actual_version = manifest.version.clone();
        let version_key = snapshot_identity(Some(version.as_str()), actual_version.as_str());
        let existing = self
            .find_snapshot_by_version_key(&version_key, actual_version.as_str())
            .await?;
        let Some(snapshot) = existing else {
            if dry_run {
                sink.record_imported(
                    relative,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!("预检: 将创建快照 {actual_version}"),
                );
                return Ok(());
            }
            let now = Utc::now().fixed_offset();
            let inserted = rustup_snapshot::ActiveModel {
                requested_version: Set(Some(version.clone())),
                version: Set(actual_version.clone()),
                version_key: Set(Some(version_key.clone())),
                channel: Set(version.clone()),
                release_date: Set(manifest.release_date.clone()),
                sync_mode: Set(SNAPSHOT_MODE_METADATA),
                status: Set(SNAPSHOT_STATUS_SUCCESS),
                manifest_path: Set(Some(relative.to_owned())),
                total_files: Set(0),
                downloaded_files: Set(0),
                failed_files: Set(0),
                total_bytes: Set(0),
                downloaded_bytes: Set(0),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            }
            .insert(&self.db)
            .await
            .map_err(map_db_error)?;
            let file_count = self
                .create_package_files(inserted.id, &manifest.files, storage_root, index, dry_run)
                .await?;
            self.create_target_matrix(inserted.id, &manifest.matrix_entries, dry_run)
                .await?;
            sink.record_imported(
                relative,
                RustupScanFileType::MetadataRecord,
                1,
                &format!("已创建快照 {actual_version}，关联 {file_count} 个文件"),
            );
            return Ok(());
        };
        let file_count = self
            .create_package_files(snapshot.id, &manifest.files, storage_root, index, dry_run)
            .await?;
        let matrix_count = self
            .create_target_matrix(snapshot.id, &manifest.matrix_entries, dry_run)
            .await?;
        let added = file_count + matrix_count;
        if added > 0 {
            let prefix = if dry_run {
                "预检: 将补齐 "
            } else {
                "已补齐 "
            };
            sink.record_imported(
                relative,
                RustupScanFileType::MetadataRecord,
                added,
                &format!(
                    "{prefix}{file_count} 个包文件、{matrix_count} 条工具链矩阵: {actual_version}"
                ),
            );
        } else {
            sink.record_skipped(
                relative,
                RustupScanFileType::MetadataRecord,
                1,
                &format!("快照已存在，包文件和工具链矩阵已一致: {actual_version}"),
            );
        }
        Ok(())
    }

    /// 按 manifest 补齐快照包文件，返回新增条数。
    async fn create_package_files(
        &self,
        snapshot_id: i64,
        files: &[crate::manifest::RustupManifestFile],
        storage_root: &Path,
        index: &StorageIndex,
        dry_run: bool,
    ) -> Result<i64, AppError> {
        let existing = FileEntity::find()
            .filter(FileColumn::SnapshotId.eq(snapshot_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut seen: HashSet<String> = existing.into_iter().map(|row| row.file_name).collect();
        let now = Utc::now().fixed_offset();
        let mut rows: Vec<rustup_package_file::ActiveModel> = Vec::new();
        for file in files {
            if !seen.insert(file.file_name.clone()) {
                continue;
            }
            let local = index.find_by_sha256(file.sha256.as_deref());
            let storage_path = local.map(|path| storage_relative_path(path, storage_root));
            let status = if local.is_some() {
                PACKAGE_FILE_STATUS_DOWNLOADED
            } else {
                PACKAGE_FILE_STATUS_PENDING
            };
            rows.push(rustup_package_file::ActiveModel {
                snapshot_id: Set(snapshot_id),
                package_name: Set(file.package_name.clone()),
                component_kind: Set(file.component_kind.clone()),
                host_triple: Set(normalize_optional(file.host_triple.as_str())),
                target_triple: Set(normalize_optional(file.target_triple.as_str())),
                file_name: Set(file.file_name.clone()),
                upstream_url: Set(file.upstream_url.clone()),
                storage_path: Set(storage_path),
                sha256: Set(normalize_sha256(file.sha256.as_deref())),
                size_bytes: Set(file.size_bytes),
                available: Set(file.available),
                status: Set(status),
                retry_count: Set(0),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        let count = rows.len() as i64;
        if count == 0 || dry_run {
            return Ok(count);
        }
        FileEntity::insert_many(rows)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(count)
    }

    /// 按 manifest 补齐工具链矩阵，返回新增条数。
    async fn create_target_matrix(
        &self,
        snapshot_id: i64,
        entries: &[crate::manifest::RustupManifestMatrixEntry],
        dry_run: bool,
    ) -> Result<i64, AppError> {
        let existing = MatrixEntity::find()
            .filter(MatrixColumn::SnapshotId.eq(snapshot_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut seen: HashSet<(String, String, String)> = existing
            .into_iter()
            .map(|row| (row.host_triple, row.target_triple, row.component_name))
            .collect();
        let now = Utc::now().fixed_offset();
        let mut rows: Vec<rustup_target_matrix::ActiveModel> = Vec::new();
        for entry in entries {
            let key = (
                entry.host_triple.clone(),
                entry.target_triple.clone(),
                entry.component_name.clone(),
            );
            if !seen.insert(key) {
                continue;
            }
            rows.push(rustup_target_matrix::ActiveModel {
                snapshot_id: Set(snapshot_id),
                host_triple: Set(entry.host_triple.clone()),
                target_triple: Set(entry.target_triple.clone()),
                component_name: Set(entry.component_name.clone()),
                component_kind: Set(entry.component_kind.clone()),
                available: Set(entry.available),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        let count = rows.len() as i64;
        if count == 0 || dry_run {
            return Ok(count);
        }
        MatrixEntity::insert_many(rows)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(count)
    }

    /// 先按 version_key 查快照，未命中且非日期版本时回退按 version 查。
    async fn find_snapshot_by_version_key(
        &self,
        version_key: &str,
        version: &str,
    ) -> Result<Option<rustup_snapshot::Model>, AppError> {
        let by_key = SnapshotEntity::find()
            .filter(SnapshotColumn::VersionKey.eq(version_key))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if by_key.is_some() || is_dated_channel(version_key) {
            return Ok(by_key);
        }
        SnapshotEntity::find()
            .filter(SnapshotColumn::Version.eq(version))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }
}

impl RustupLocalScanService {
    /// 按批修复 rustup 包文件的本地存储元数据。
    async fn rebuild_rustup_package_metadata(
        &self,
        storage_root: &Path,
        dry_run: bool,
        index: Option<&StorageIndex>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let empty = StorageIndex::default();
        let index = index.unwrap_or(&empty);
        let batch = self.config.local_scan.effective_batch_update_size();
        let mut last_id = 0_i64;
        loop {
            let rows = FileEntity::find()
                .filter(FileColumn::Id.gt(last_id))
                .order_by_asc(FileColumn::Id)
                .limit(batch)
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            if rows.is_empty() {
                break;
            }
            last_id = rows.last().map(|row| row.id).unwrap_or(last_id);
            for row in rows {
                let id = row.id;
                let path = row.storage_path.clone().unwrap_or_default();
                if let Err(error) = self
                    .rebuild_single_rustup_package_file(storage_root, row, index, dry_run, sink)
                    .await
                {
                    let item_path = metadata_path("rustup_package_file", id, &path);
                    sink.record_failed(
                        &item_path,
                        RustupScanFileType::MetadataRecord,
                        &format!("处理 rustup 包文件元数据失败：{}", safe_message(&error)),
                    );
                }
            }
        }
        Ok(())
    }

    /// 修复单个包文件的存储路径与摘要状态。
    async fn rebuild_single_rustup_package_file(
        &self,
        storage_root: &Path,
        row: rustup_package_file::Model,
        index: &StorageIndex,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let mut storage_path = row
            .storage_path
            .clone()
            .filter(|value| !value.trim().is_empty());
        let absolute = storage_path
            .as_deref()
            .map(|value| storage_root.join(value.replace('\\', "/")));
        let resolved = match absolute {
            Some(path) if path.is_file() => Some(path),
            _ => None,
        };
        let mut updated_storage_path = false;
        let resolved = match resolved {
            Some(path) => Some(path),
            None => {
                let found = index
                    .find_by_sha256(row.sha256.as_deref())
                    .or_else(|| index.find_unique_by_file_name(&row.file_name, storage_root))
                    .cloned();
                if found.is_none() {
                    self.mark_missing_package_file(&row, dry_run, sink).await?;
                    return Ok(());
                }
                if let Some(path) = found.as_deref() {
                    storage_path = Some(storage_relative_path(path, storage_root));
                    updated_storage_path = true;
                }
                found
            }
        };
        sink.increment_scanned();
        let Some(path) = resolved else {
            return Ok(());
        };
        let path_for_digest = path.clone();
        let (size, actual) = tokio::task::spawn_blocking(move || {
            let size = file_size(&path_for_digest)?;
            let digest = sha256_file(&path_for_digest)?;
            Ok::<(i64, String), AppError>((size, digest))
        })
        .await
        .map_err(join_error)??;
        let relative = storage_relative_path(&path, storage_root);
        let expected = normalize_sha256(row.sha256.as_deref());
        let mut model = rustup_package_file::ActiveModel {
            id: Set(row.id),
            ..Default::default()
        };
        let matched = match expected.as_deref() {
            Some(expected_value) => expected_value.eq_ignore_ascii_case(actual.as_str()),
            None => true,
        };
        if !matched {
            let needs_update = row.status != PACKAGE_FILE_STATUS_FAILED
                || row.size_bytes != size
                || row.error_message.as_deref() != Some(SHA_MISMATCH_MESSAGE);
            if needs_update && !dry_run {
                model.size_bytes = Set(size);
                model.status = Set(PACKAGE_FILE_STATUS_FAILED);
                model.error_message = Set(Some(SHA_MISMATCH_MESSAGE.to_owned()));
                model.updated_at = Set(Utc::now().fixed_offset());
                if let Some(value) = storage_path.clone() {
                    model.storage_path = Set(Some(value));
                }
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            sink.record_failed(
                &relative,
                RustupScanFileType::MetadataRecord,
                &format!(
                    "rustup 文件 SHA-256 与期望值不一致，期望 {}，实际 {actual}",
                    expected.as_deref().unwrap_or_default()
                ),
            );
            return Ok(());
        }
        let needs_update = expected.is_none()
            || row.size_bytes != size
            || row.status != PACKAGE_FILE_STATUS_DOWNLOADED
            || row.error_message.is_some()
            || updated_storage_path;
        if !needs_update {
            sink.record_skipped(
                &relative,
                RustupScanFileType::MetadataRecord,
                1,
                "rustup 包文件元数据已一致",
            );
            return Ok(());
        }
        if !dry_run {
            if expected.is_none() {
                model.sha256 = Set(Some(actual.clone()));
            }
            model.size_bytes = Set(size);
            model.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
            model.error_message = Set(None);
            model.updated_at = Set(Utc::now().fixed_offset());
            if let Some(value) = storage_path.clone() {
                model.storage_path = Set(Some(value));
            }
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        let prefix = if dry_run {
            "预检: 将刷新 "
        } else {
            "已刷新 "
        };
        sink.record_imported(
            &relative,
            RustupScanFileType::MetadataRecord,
            1,
            &format!("{prefix}rustup 包文件状态"),
        );
        Ok(())
    }

    /// 本地缺失的包文件回到待下载状态。
    async fn mark_missing_package_file(
        &self,
        row: &rustup_package_file::Model,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let item_path = metadata_path(
            "rustup_package_file",
            row.id,
            row.storage_path.as_deref().unwrap_or_default(),
        );
        let changed = row.status != PACKAGE_FILE_STATUS_PENDING
            || row.error_message.as_deref() != Some(MISSING_FILE_MESSAGE);
        if !changed {
            sink.record_skipped(
                &item_path,
                RustupScanFileType::MetadataRecord,
                1,
                "rustup 包文件本地缺失，已处于待下载状态",
            );
            return Ok(());
        }
        if !dry_run {
            let model = rustup_package_file::ActiveModel {
                id: Set(row.id),
                status: Set(PACKAGE_FILE_STATUS_PENDING),
                error_message: Set(Some(MISSING_FILE_MESSAGE.to_owned())),
                updated_at: Set(Utc::now().fixed_offset()),
                ..Default::default()
            };
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        let message = if dry_run {
            "预检: 本地文件不存在，将重置为待下载"
        } else {
            "本地文件不存在，已重置为待下载"
        };
        sink.record_imported(&item_path, RustupScanFileType::MetadataRecord, 1, message);
        Ok(())
    }
}

impl RustupLocalScanService {
    /// 刷新全部快照的统计与状态，仅统计可用文件。
    async fn refresh_rustup_snapshot_counters(
        &self,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let snapshots = SnapshotEntity::find()
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if snapshots.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = snapshots.iter().map(|row| row.id).collect();
        let files = FileEntity::find()
            .filter(FileColumn::Available.eq(true))
            .filter(FileColumn::SnapshotId.is_in(ids))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut grouped: HashMap<i64, Vec<&rustup_package_file::Model>> = HashMap::new();
        for file in &files {
            grouped.entry(file.snapshot_id).or_default().push(file);
        }
        for snapshot in snapshots {
            sink.increment_scanned();
            let item_path = format!("rustup_snapshot/{}", snapshot.id);
            if snapshot.status == SNAPSHOT_STATUS_RUNNING {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    "快照正在同步，跳过统计刷新以保留同步状态",
                );
                continue;
            }
            let rows = grouped.get(&snapshot.id).cloned().unwrap_or_default();
            let total_files = rows.len() as i64;
            let downloaded_files = rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_DOWNLOADED)
                .count() as i64;
            let failed_files = rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_FAILED)
                .count() as i64;
            let total_bytes: i64 = rows.iter().map(|row| row.size_bytes).sum();
            let downloaded_bytes: i64 = rows
                .iter()
                .filter(|row| row.status == PACKAGE_FILE_STATUS_DOWNLOADED)
                .map(|row| row.size_bytes)
                .sum();
            let status = resolve_snapshot_status(total_files, downloaded_files, failed_files);
            let changed = snapshot.total_files != total_files
                || snapshot.downloaded_files != downloaded_files
                || snapshot.failed_files != failed_files
                || snapshot.downloaded_bytes != downloaded_bytes
                || snapshot.total_bytes != total_bytes
                || snapshot.status != status;
            if !changed {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    "rustup 快照统计已一致",
                );
                continue;
            }
            if !dry_run {
                let model = rustup_snapshot::ActiveModel {
                    id: Set(snapshot.id),
                    total_files: Set(total_files),
                    downloaded_files: Set(downloaded_files),
                    failed_files: Set(failed_files),
                    downloaded_bytes: Set(downloaded_bytes),
                    total_bytes: Set(total_bytes),
                    status: Set(status),
                    updated_at: Set(Utc::now().fixed_offset()),
                    ..Default::default()
                };
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            let message = if dry_run {
                "预检: 将刷新 rustup 快照统计和状态"
            } else {
                "已刷新 rustup 快照统计和状态"
            };
            sink.record_imported(&item_path, RustupScanFileType::MetadataRecord, 1, message);
        }
        Ok(())
    }

    /// 按本地 manifest 恢复 stable/beta/nightly 的 channel 指针。
    async fn promote_rolling_channel_snapshots(
        &self,
        storage_root: &Path,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let mut handled: HashSet<String> = HashSet::new();
        for (channel, version) in resolve_rolling_channel_versions(storage_root).await? {
            handled.insert(channel.clone());
            if self.find_promoted_pointer(&channel).await?.is_some() {
                continue;
            }
            let snapshot = SnapshotEntity::find()
                .filter(SnapshotColumn::Version.eq(version.as_str()))
                .order_by_asc(SnapshotColumn::Id)
                .one(&self.db)
                .await
                .map_err(map_db_error)?;
            if let Some(snapshot) = snapshot {
                self.promote_rolling_channel_snapshot(&channel, &snapshot, dry_run, sink)
                    .await?;
            }
        }
        let mut candidates = SnapshotEntity::find()
            .filter(SnapshotColumn::Channel.is_in(ROLLING_CHANNELS))
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let requested = SnapshotEntity::find()
            .filter(SnapshotColumn::RequestedVersion.is_in(ROLLING_CHANNELS))
            .order_by_asc(SnapshotColumn::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for row in requested {
            if !candidates.iter().any(|item| item.id == row.id) {
                candidates.push(row);
            }
        }
        candidates.sort_by_key(|row| row.id);
        for snapshot in candidates {
            let Some(channel) = rolling_channel_of(&snapshot) else {
                continue;
            };
            if !handled.insert(channel.clone()) {
                continue;
            }
            if self.find_promoted_pointer(&channel).await?.is_some() {
                continue;
            }
            self.promote_rolling_channel_snapshot(&channel, &snapshot, dry_run, sink)
                .await?;
        }
        Ok(())
    }

    /// 查找指定 channel 已提升的指针。
    async fn find_promoted_pointer(
        &self,
        channel: &str,
    ) -> Result<Option<rsp_infra::entity::rustup_channel_pointer::Model>, AppError> {
        PointerEntity::find()
            .filter(PointerColumn::Channel.eq(channel))
            .filter(PointerColumn::Status.eq(POINTER_STATUS_PROMOTED))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }

    /// 提升单个快照到指定 channel。
    async fn promote_rolling_channel_snapshot(
        &self,
        channel: &str,
        snapshot: &rustup_snapshot::Model,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let item_path = format!("rustup_channel/{channel}");
        sink.increment_scanned();
        if dry_run {
            sink.record_imported(
                &item_path,
                RustupScanFileType::MetadataRecord,
                1,
                &format!(
                    "预检: 将按 manifest 自动提升 {channel} -> {}",
                    snapshot.version
                ),
            );
            return Ok(());
        }
        let service =
            RustupChannelService::new(self.db.clone(), self.storage.clone(), self.config.clone());
        let request = PromoteRustupChannelRequest {
            channel: channel.to_owned(),
            description: Some(PROMOTE_DESCRIPTION.to_owned()),
        };
        match service.promote(snapshot.id, request).await {
            Ok(_) => {
                sink.record_imported(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!("已按 manifest 自动提升 {channel} -> {}", snapshot.version),
                );
                Ok(())
            }
            Err(error) => {
                sink.record_skipped(
                    &item_path,
                    RustupScanFileType::MetadataRecord,
                    1,
                    &format!("快照不满足提升条件，保留未提升: {}", safe_message(&error)),
                );
                Ok(())
            }
        }
    }
}

impl RustupLocalScanService {
    /// 对账 rustup 正式存储中的制品文件。
    async fn reconcile_rustup_storage(
        &self,
        storage_root: &Path,
        dry_run: bool,
        _index: &StorageIndex,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let package_index = load_package_file_index(&self.db).await?;
        let mut files = Vec::new();
        for root in RUSTUP_STORAGE_ROOTS {
            let directory = storage_root.join(root);
            if directory.is_dir() {
                collect_regular_files(&directory, &mut files);
            }
        }
        files.sort();
        for file in files {
            let relative = storage_relative_path(&file, storage_root);
            if let Err(error) = self
                .reconcile_rustup_file(
                    storage_root,
                    &file,
                    &relative,
                    dry_run,
                    &package_index,
                    sink,
                )
                .await
            {
                sink.record_failed(
                    &relative,
                    RustupScanFileType::RustupFile,
                    &format!("处理 rustup 文件失败：{}", safe_message(&error)),
                );
            }
        }
        Ok(())
    }

    /// 对账单个 rustup 存储文件。
    async fn reconcile_rustup_file(
        &self,
        storage_root: &Path,
        file: &Path,
        relative: &str,
        dry_run: bool,
        package_index: &HashMap<String, Vec<rustup_package_file::Model>>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        sink.increment_scanned();
        if is_manifest_file(file) {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "manifest 文件不登记为普通制品",
            );
            return Ok(());
        }
        if is_sidecar_file(file) {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "sha256 侧车文件不登记为普通 rustup 制品",
            );
            return Ok(());
        }
        let path = file.to_path_buf();
        let (size, sha256) = tokio::task::spawn_blocking(move || {
            let size = file_size(&path)?;
            let digest = sha256_file(&path)?;
            Ok::<(i64, String), AppError>((size, digest))
        })
        .await
        .map_err(join_error)??;
        let existing = ArtifactEntity::find()
            .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
            .filter(ArtifactColumn::Sha256.eq(sha256.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        match existing {
            Some(artifact) => {
                self.refresh_existing_artifact(
                    &artifact, relative, size, &sha256, None, None, dry_run, sink,
                )
                .await?;
            }
            None => {
                if dry_run {
                    sink.record_imported(
                        relative,
                        RustupScanFileType::RustupFile,
                        1,
                        "预检: 将补登记直接拷贝的 rustup 文件",
                    );
                } else {
                    let file_name = file
                        .file_name()
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let now = Utc::now().fixed_offset();
                    artifact::ActiveModel {
                        kind: Set(ARTIFACT_KIND_RUSTUP_FILE),
                        source: Set(infer_artifact_source(relative)),
                        package_name: Set(None),
                        package_version: Set(None),
                        file_name: Set(file_name),
                        storage_path: Set(relative.to_owned()),
                        size_bytes: Set(size),
                        sha256: Set(sha256.clone()),
                        content_type: Set(Some(RUSTUP_CONTENT_TYPE.to_owned())),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&self.db)
                    .await
                    .map_err(map_db_error)?;
                    sink.record_imported(
                        relative,
                        RustupScanFileType::RustupFile,
                        1,
                        "已补登记直接拷贝的 rustup 文件",
                    );
                }
            }
        }
        self.link_rustup_package_file(relative, &sha256, size, dry_run, package_index, sink)
            .await?;
        let _ = storage_root;
        Ok(())
    }

    /// 按本地磁盘刷新已存在的 rustup 制品记录。
    #[allow(clippy::too_many_arguments)]
    async fn refresh_existing_artifact(
        &self,
        artifact: &artifact::Model,
        relative: &str,
        size: i64,
        sha256: &str,
        package_name: Option<&str>,
        package_version: Option<&str>,
        dry_run: bool,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let file_name = relative.rsplit('/').next().unwrap_or(relative).to_owned();
        let mut changed = artifact.storage_path != relative
            || artifact.file_name != file_name
            || artifact.size_bytes != size
            || !artifact.sha256.eq_ignore_ascii_case(sha256);
        if let Some(value) = package_name {
            changed = changed || artifact.package_name.as_deref() != Some(value);
        }
        if let Some(value) = package_version {
            changed = changed || artifact.package_version.as_deref() != Some(value);
        }
        if !changed {
            sink.record_skipped(
                relative,
                RustupScanFileType::RustupFile,
                1,
                "制品已按本地磁盘登记",
            );
            return Ok(());
        }
        if !dry_run {
            let mut model = artifact::ActiveModel {
                id: Set(artifact.id),
                storage_path: Set(relative.to_owned()),
                file_name: Set(file_name),
                size_bytes: Set(size),
                sha256: Set(sha256.to_owned()),
                updated_at: Set(Utc::now().fixed_offset()),
                ..Default::default()
            };
            if let Some(value) = package_name {
                model.package_name = Set(Some(value.to_owned()));
            }
            if let Some(value) = package_version {
                model.package_version = Set(Some(value.to_owned()));
            }
            model.update(&self.db).await.map_err(map_db_error)?;
        }
        sink.record_imported(
            relative,
            RustupScanFileType::RustupFile,
            1,
            "已按本地磁盘刷新制品记录",
        );
        Ok(())
    }

    /// 把本地文件关联到匹配的 rustup 快照包文件。
    async fn link_rustup_package_file(
        &self,
        storage_path: &str,
        sha256: &str,
        size: i64,
        dry_run: bool,
        package_index: &HashMap<String, Vec<rustup_package_file::Model>>,
        sink: &mut dyn RustupScanSink,
    ) -> Result<(), AppError> {
        let request_path = storage_path
            .strip_prefix(DIST_CACHE_ROOT)
            .map(|value| value.trim_start_matches('/'))
            .unwrap_or(storage_path);
        let cache_path = dist_cache_path(request_path);
        let file_name = storage_path.rsplit('/').next().unwrap_or(storage_path);
        let Some(candidates) = package_index.get(file_name) else {
            return Ok(());
        };
        for candidate in candidates {
            let upstream_matched = candidate.upstream_url.ends_with(&format!("/{cache_path}"))
                && storage_path.ends_with(candidate.file_name.as_str());
            if !upstream_matched {
                continue;
            }
            let expected = normalize_sha256(candidate.sha256.as_deref());
            let matched = match expected.as_deref() {
                Some(value) => value.eq_ignore_ascii_case(sha256),
                None => true,
            };
            if !matched {
                let changed = candidate.status != PACKAGE_FILE_STATUS_FAILED
                    || candidate.error_message.as_deref() != Some(SHA_MISMATCH_MESSAGE);
                if changed && !dry_run {
                    let model = rustup_package_file::ActiveModel {
                        id: Set(candidate.id),
                        status: Set(PACKAGE_FILE_STATUS_FAILED),
                        error_message: Set(Some(SHA_MISMATCH_MESSAGE.to_owned())),
                        updated_at: Set(Utc::now().fixed_offset()),
                        ..Default::default()
                    };
                    model.update(&self.db).await.map_err(map_db_error)?;
                }
                sink.record_failed(
                    storage_path,
                    RustupScanFileType::RustupFile,
                    &format!(
                        "rustup 文件 SHA-256 与期望值不一致，期望 {}，实际 {sha256}",
                        expected.as_deref().unwrap_or_default()
                    ),
                );
                continue;
            }
            let changed = candidate.storage_path.as_deref() != Some(storage_path)
                || candidate.status != PACKAGE_FILE_STATUS_DOWNLOADED
                || candidate.size_bytes != size
                || candidate.error_message.is_some();
            if changed && !dry_run {
                let mut model = rustup_package_file::ActiveModel {
                    id: Set(candidate.id),
                    storage_path: Set(Some(storage_path.to_owned())),
                    size_bytes: Set(size),
                    status: Set(PACKAGE_FILE_STATUS_DOWNLOADED),
                    error_message: Set(None),
                    updated_at: Set(Utc::now().fixed_offset()),
                    ..Default::default()
                };
                if expected.is_none() {
                    model.sha256 = Set(Some(sha256.to_owned()));
                }
                model.update(&self.db).await.map_err(map_db_error)?;
            }
            if changed {
                sink.record_imported(
                    storage_path,
                    RustupScanFileType::RustupFile,
                    1,
                    "已关联 rustup 快照包文件",
                );
            }
        }
        Ok(())
    }
}

/// 汇总全部 rustup 包文件，按文件名分组。
async fn load_package_file_index(
    db: &DatabaseConnection,
) -> Result<HashMap<String, Vec<rustup_package_file::Model>>, AppError> {
    let rows = FileEntity::find().all(db).await.map_err(map_db_error)?;
    let mut grouped: HashMap<String, Vec<rustup_package_file::Model>> = HashMap::new();
    for row in rows {
        if row.file_name.trim().is_empty() {
            continue;
        }
        grouped.entry(row.file_name.clone()).or_default().push(row);
    }
    Ok(grouped)
}

/// 递归收集普通文件。
fn collect_regular_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_regular_files(&path, files);
        } else if path.is_file() {
            files.push(path);
        }
    }
}

/// 递归收集 manifest 文件，限制遍历深度。
fn collect_manifest_files(directory: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_manifest_files(&path, depth - 1, files);
        } else if path.is_file() {
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            if name.starts_with("channel-rust-") && name.ends_with(".toml") {
                files.push(path);
            }
        }
    }
}

/// 判断是否为 rustup 正式存储中应登记为制品的文件。
fn is_payload_file(path: &Path) -> bool {
    !is_manifest_file(path) && !is_sidecar_file(path)
}

/// 判断是否为 manifest 文件。
fn is_manifest_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("toml"))
}

/// 判断是否为 sha256 侧车文件。
fn is_sidecar_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("sha256"))
}

/// 由文件大小与下载/失败计数推导快照状态。
fn resolve_snapshot_status(total: i64, downloaded: i64, failed: i64) -> i32 {
    if failed > 0 {
        SNAPSHOT_STATUS_FAILED
    } else if downloaded < total {
        SNAPSHOT_STATUS_PENDING
    } else {
        SNAPSHOT_STATUS_SUCCESS
    }
}

/// 归一化滚动 channel 名称。
fn normalize_rolling_channel(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    if ROLLING_CHANNELS.contains(&normalized.as_str()) {
        Some(normalized)
    } else {
        None
    }
}

/// 取快照对应的滚动 channel：先看 channel，再看 requested_version。
fn rolling_channel_of(snapshot: &rustup_snapshot::Model) -> Option<String> {
    normalize_rolling_channel(snapshot.channel.as_str()).or_else(|| {
        snapshot
            .requested_version
            .as_deref()
            .and_then(normalize_rolling_channel)
    })
}

/// 读取 dist-cache 下滚动 manifest 指向的版本，每个 channel 只取首个。
async fn resolve_rolling_channel_versions(
    storage_root: &Path,
) -> Result<Vec<(String, String)>, AppError> {
    let dist_root = storage_root.join(DIST_CACHE_ROOT);
    if !dist_root.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    collect_manifest_files(&dist_root, 4, &mut files);
    files.sort();
    let mut resolved: Vec<(String, String)> = Vec::new();
    for file in files {
        let Some(channel) = file
            .file_name()
            .and_then(|value| value.to_str())
            .and_then(rolling_manifest_channel)
        else {
            continue;
        };
        if resolved.iter().any(|(name, _)| name == &channel) {
            continue;
        }
        let text = match read_text_file(&file).await {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(
                    file = %file.display(),
                    error = %safe_message(&error),
                    "扫描解析 rustup 滚动 manifest 失败"
                );
                continue;
            }
        };
        match parse_manifest(&text, Some(channel.as_str())) {
            Ok(manifest) => resolved.push((channel, manifest.version)),
            Err(error) => tracing::warn!(
                file = %file.display(),
                error = %safe_message(&error),
                "扫描解析 rustup 滚动 manifest 失败"
            ),
        }
    }
    Ok(resolved)
}

/// 从文件名识别滚动 manifest 对应的 channel。
fn rolling_manifest_channel(file_name: &str) -> Option<String> {
    for channel in ROLLING_CHANNELS {
        if file_name == format!("channel-rust-{channel}.toml") {
            return Some(channel.to_owned());
        }
    }
    None
}

/// 计算快照唯一身份：请求版本为日期版本时用请求版本，否则用解析版本。
fn snapshot_identity(requested: Option<&str>, resolved: &str) -> String {
    let normalized = requested.map(|value| value.trim().to_ascii_lowercase());
    match normalized {
        Some(value) if is_dated_channel(&value) => value,
        _ => resolved.trim().to_ascii_lowercase(),
    }
}

/// 判断是否为带日期的 channel 版本。
fn is_dated_channel(value: &str) -> bool {
    parse_identity(value).is_some_and(|identity| identity.is_dated())
}

/// 计算文件相对存储根的斜杠路径。
fn storage_relative_path(path: &Path, storage_root: &Path) -> String {
    match path.strip_prefix(storage_root) {
        Ok(relative) => to_slash_path(relative),
        Err(_) => to_slash_path(path),
    }
}

/// 把路径转成正斜杠文本。
fn to_slash_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<String>>()
        .join("/")
}

/// 空白字符串归一为 None。
fn normalize_optional(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// 元数据条目展示路径。
fn metadata_path(kind: &str, id: i64, path: &str) -> String {
    format!("{kind}/{id}:{path}")
}

/// 由存储相对路径推断制品来源。
fn infer_artifact_source(relative: &str) -> i32 {
    let normalized = format!("/{}", relative.trim_start_matches('/'));
    if normalized.contains("/proxy-cache/") {
        ARTIFACT_SOURCE_PROXY_CACHE
    } else {
        ARTIFACT_SOURCE_LOCAL_SCAN
    }
}

/// 读取文本文件。
async fn read_text_file(path: &Path) -> Result<String, AppError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || std::fs::read_to_string(&path).map_err(io_error))
        .await
        .map_err(join_error)?
}

/// 文件大小。
fn file_size(path: &Path) -> Result<i64, AppError> {
    let metadata = std::fs::metadata(path).map_err(io_error)?;
    Ok(metadata.len() as i64)
}

/// 取错误信息文本。
fn safe_message(error: &AppError) -> String {
    error.message().to_owned()
}

/// IO 错误统一转换为内部错误。
fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// spawn_blocking 的 JoinError 转换。
fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 数据库错误统一转换为内部错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}
