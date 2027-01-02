//! rustup 本地扫描：收件箱导入、元数据重建、存储对账、快照统计与 channel 指针恢复。
//!
//! LocalScanStorageIndexer 的 rustup 分支。
//! 收件箱遍历、静默期判断与归档由 Cargo 扫描驱动统一负责，本模块通过
//! RustupScanDelegate 注入 rustup 域的导入、重建与对账步骤。

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use cratestack_common::{
    AppError, ErrorCode, normalize_relative_slash_path, sanitize_file_name, validate_path_segment,
};
use cratestack_config::Config;
use cratestack_infra::entity::artifact::{
    self, Column as ArtifactColumn, Entity as ArtifactEntity,
};
use cratestack_infra::entity::rustup_channel_pointer::{
    Column as PointerColumn, Entity as PointerEntity,
};
use cratestack_infra::entity::rustup_package_file::{
    self, Column as FileColumn, Entity as FileEntity,
};
use cratestack_infra::entity::rustup_snapshot::{
    self, Column as SnapshotColumn, Entity as SnapshotEntity,
};
use cratestack_infra::entity::rustup_target_matrix::{
    self, Column as MatrixColumn, Entity as MatrixEntity,
};
use cratestack_infra::{LocalStorage, storage_relative_slash_path};
use cratestack_infra::{collect_files, collect_files_with_depth};
use cratestack_platform::job::task;
use cratestack_platform::local_scan::{
    RustupImportOutcome, RustupScanDelegate, RustupScanFileType, RustupScanSink,
};
use cratestack_platform::sha256_cache::Sha256MtimeCache;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set,
};

use crate::bundle::RustupRepositoryV2MultiVolumeManifest;
use crate::bundle::importer::RustupRepositoryV2Importer;
use crate::channel_service::POINTER_STATUS_PROMOTED;
use crate::channel_service::{PromoteRustupChannelRequest, RustupChannelService};
use crate::digest::normalize_sha256;
use crate::manifest::parse_manifest;
use crate::path::{
    CLIENT_MANIFEST_DIRECTORY, DIST_CACHE_ROOT, DIST_DIRECTORY, ManifestIdentity, dist_cache_path,
    identity_from_path, normalize_identity,
};
use crate::registry::{
    ARTIFACT_KIND_RUSTUP_FILE, ARTIFACT_SOURCE_PROXY_CACHE, RUSTUP_CONTENT_TYPE,
};
use crate::version::ROLLING_CHANNELS;

mod rebuild;
mod reconcile;

/// 删除未登记入库的 rustup 暂存文件；失败只记录日志，不影响本次导入结果。
async fn remove_staged_file(storage: LocalStorage, relative: String, reason: &'static str) {
    let path = PathBuf::from(&relative);
    match tokio::task::spawn_blocking(move || storage.remove(&path)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(path = %relative, %error, reason, "清理 rustup 暂存文件失败");
        }
        Err(error) => {
            tracing::warn!(path = %relative, %error, reason, "清理 rustup 暂存文件任务失败");
        }
    }
}

use reconcile::{is_payload_file, join_error, map_db_error};

/// rustup 单文件上传落盘目录。
pub const RUSTUP_UPLOADS_ROOT: &str = "rustup/uploads";
/// rustup 正式存储参与对账的根目录。
pub const RUSTUP_STORAGE_ROOTS: [&str; 2] = [DIST_CACHE_ROOT, RUSTUP_UPLOADS_ROOT];
/// 制品来源：命令行上传。
const ARTIFACT_SOURCE_CLI_UPLOAD: i32 = 2;
/// 制品来源：本地扫描。
const ARTIFACT_SOURCE_LOCAL_SCAN: i32 = 6;
/// 多卷 rustup 离线包清单文件名后缀，与导出侧保持一致。
const MULTIVOLUME_MANIFEST_SUFFIX: &str = "-manifest.json";

/// 判断收件箱路径是否为多卷离线包清单。
fn is_multivolume_manifest(file: &Path) -> bool {
    file.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            name.to_ascii_lowercase()
                .ends_with(MULTIVOLUME_MANIFEST_SUFFIX)
        })
        .unwrap_or(false)
}
/// 包文件状态：待下载。
const PACKAGE_FILE_STATUS_PENDING: i32 = 1;
/// 包文件状态：已下载。
const PACKAGE_FILE_STATUS_DOWNLOADED: i32 = 3;
/// 包文件状态：失败。
const PACKAGE_FILE_STATUS_FAILED: i32 = 4;
/// 快照状态：待下载。
const SNAPSHOT_STATUS_PENDING: i32 = 1;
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
    sha256: Sha256MtimeCache,
}

impl RustupLocalScanService {
    /// 创建服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        let sha256 =
            Sha256MtimeCache::new(db.clone(), &config.local_scan).with_storage_root(storage.root());
        Self {
            db,
            storage,
            config,
            sha256,
        }
    }

    /// 数据库连接。
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 注入共享的 SHA-256 内存副本，使清理任务能失效扫描与导入持有的缓存。
    #[must_use]
    pub fn with_sha256_memory(
        mut self,
        memory: cratestack_platform::sha256_cache::Sha256MemoryCache,
    ) -> Self {
        self.sha256 = self.sha256.with_memory_cache(memory);
        self
    }

    /// 本地存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    /// 构建 rustup 正式存储索引，走 SHA-256 mtime 缓存与并行计算。
    pub(super) async fn build_storage_index(
        &self,
        storage_root: &Path,
        dry_run: bool,
    ) -> Result<StorageIndex, AppError> {
        let root = storage_root.to_path_buf();
        let files = tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            collect_payload_files(&root, &mut files);
            files
        })
        .await
        .map_err(join_error)?;
        let digests = self.sha256.index_file_digests(&files, !dry_run).await?;
        let mut index = StorageIndex::default();
        for entry in digests {
            if let Some(name) = entry.path.file_name().and_then(|value| value.to_str()) {
                index
                    .by_file_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(entry.path.clone());
            }
            index
                .by_path
                .insert(entry.path.clone(), entry.sha256.clone());
            index.by_sha256.entry(entry.sha256).or_insert(entry.path);
        }
        Ok(index)
    }

    /// 导入收件箱中的 rustup 单文件。
    pub(super) async fn import_single_file(
        &self,
        file: &Path,
        file_name: &str,
    ) -> Result<RustupImportOutcome, AppError> {
        // 本地扫描读的是本机落盘文件，不经过任何网络传输，因此不受
        // `deployment.direct_upload_enabled`（HTTP 直传能力）约束：内网离线部署下
        // 收件箱导入正是把 rustup 文件放进仓库的唯一途径。
        let is_file = tokio::fs::metadata(file)
            .await
            .map(|metadata| metadata.is_file())
            .unwrap_or(false);
        if !is_file {
            return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let relative = format!(
            "{RUSTUP_UPLOADS_ROOT}/{}-{}",
            uuid::Uuid::new_v4(),
            sanitize_file_name(file_name, "file")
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
            remove_staged_file(
                self.storage.clone(),
                relative.clone(),
                "跳过重复的 rustup 文件",
            )
            .await;
            return Ok(RustupImportOutcome::skipped(
                1,
                format!("rustup 文件已存在，已跳过: {file_name}"),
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
            remove_staged_file(
                self.storage.clone(),
                relative.clone(),
                "登记 rustup 文件失败",
            )
            .await;
            return Err(error);
        }
        Ok(RustupImportOutcome::imported(
            1,
            format!("rustup 文件已导入: {file_name}"),
        ))
    }

    /// 导入 rustup v2 仓库离线包。
    ///
    /// 文件名以 `-manifest.json` 结尾时按多卷包处理：清单同目录下的分卷会被
    /// 一起读取，并在导入成功后交回扫描器整组归档。
    pub(super) async fn import_repository_bundle(
        &self,
        file: &Path,
    ) -> Result<RustupImportOutcome, AppError> {
        if is_multivolume_manifest(file) {
            return self.import_multivolume_bundle(file).await;
        }
        let importer = RustupRepositoryV2Importer::new(self.db.clone(), self.storage.clone())
            .with_capacity(Some(self.config.import_capacity.clone()))
            .with_sha256_cache(self.sha256.clone());
        let responses = importer.import_bundle(file.to_path_buf(), None).await?;
        let imported: i64 = responses.iter().map(|item| item.imported_files).sum();
        let skipped: i64 = responses.iter().map(|item| item.skipped_files).sum();
        Ok(RustupImportOutcome {
            imported,
            skipped,
            message: "rustup v2 仓库包已导入".to_owned(),
            consumed: Vec::new(),
        })
    }

    /// 导入 rustup v2 多卷仓库离线包。
    ///
    /// 只以清单为入口：分卷文件名取自清单，必须在同一目录下齐全，
    /// 缺失时直接报错，避免把不完整的卷组写进数据库。
    pub(super) async fn import_multivolume_bundle(
        &self,
        manifest_path: &Path,
    ) -> Result<RustupImportOutcome, AppError> {
        let directory = manifest_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let bytes = tokio::fs::read(manifest_path).await.map_err(|error| {
            AppError::new(ErrorCode::CargoRepositoryZipMissingEntry).with_source(error)
        })?;
        let manifest: RustupRepositoryV2MultiVolumeManifest = serde_json::from_slice(&bytes)
            .map_err(|error| {
                AppError::new(ErrorCode::CargoExportFileNameInvalid).with_source(error)
            })?;
        let mut volume_paths: Vec<(String, PathBuf)> = Vec::new();
        for volume in &manifest.volumes {
            let name = volume.file_name.trim().to_owned();
            validate_path_segment(&name).map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("rustup 仓库多卷分卷名不合法: {error}"),
                )
            })?;
            let path = directory.join(&name);
            let is_file = tokio::fs::metadata(&path)
                .await
                .map(|metadata| metadata.is_file())
                .unwrap_or(false);
            if !is_file {
                return Err(AppError::with_message(
                    ErrorCode::CargoRepositoryZipMissingEntry,
                    format!("rustup 仓库多卷缺少分卷: {name}"),
                ));
            }
            volume_paths.push((name, path));
        }
        let consumed: Vec<PathBuf> = volume_paths.iter().map(|(_, path)| path.clone()).collect();
        let importer = RustupRepositoryV2Importer::new(self.db.clone(), self.storage.clone())
            .with_capacity(Some(self.config.import_capacity.clone()))
            .with_sha256_cache(self.sha256.clone());
        let responses = importer
            .import_multi_volume(manifest_path.to_path_buf(), volume_paths, None)
            .await?;
        let imported: i64 = responses.iter().map(|item| item.imported_files).sum();
        let skipped: i64 = responses.iter().map(|item| item.skipped_files).sum();
        Ok(RustupImportOutcome {
            imported,
            skipped,
            message: format!("rustup v2 多卷仓库包已导入（{} 卷）", consumed.len()),
            consumed,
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
            let index = self.build_storage_index(storage_root, dry_run).await?;
            self.rebuild_rustup_package_metadata(storage_root, dry_run, Some(&index), sink)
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
            let index = self.build_storage_index(storage_root, dry_run).await?;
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
                collect_files(&directory, &mut files);
                let count = files.iter().filter(|path| is_payload_file(path)).count();
                total = total.saturating_add(i64::try_from(count).unwrap_or(i64::MAX));
            }
        }
        total
    }
}

/// 本地 rustup 存储文件索引：按 SHA-256 与文件名双路检索。
#[derive(Debug, Default)]
pub(super) struct StorageIndex {
    by_sha256: HashMap<String, PathBuf>,
    by_path: HashMap<PathBuf, String>,
    by_file_name: HashMap<String, Vec<PathBuf>>,
}

impl StorageIndex {
    /// 按 SHA-256 命中唯一文件。
    fn find_by_sha256(&self, sha256: Option<&str>) -> Option<&PathBuf> {
        let key = normalize_sha256(sha256)?;
        self.by_sha256.get(&key)
    }

    /// 按文件路径读取已计算的 SHA-256，避免重复哈希。
    fn find_sha256_by_path(&self, path: &Path) -> Option<&str> {
        self.by_path.get(path).map(String::as_str)
    }

    /// 按文件名命中唯一文件，候选必须位于存储根目录内。
    fn find_unique_by_file_name(&self, file_name: &str, root: &Path) -> Option<&PathBuf> {
        let candidates = self.by_file_name.get(file_name)?;
        let matched: Vec<&PathBuf> = candidates
            .iter()
            .filter(|path| storage_relative_slash_path(path, root).is_some())
            .collect();
        if matched.len() == 1 {
            matched.first().copied()
        } else {
            None
        }
    }
}

/// 可登记为 rustup 制品的普通文件批量收集。
pub(super) fn collect_payload_files(storage_root: &Path, out: &mut Vec<PathBuf>) {
    for root in RUSTUP_STORAGE_ROOTS {
        let directory = storage_root.join(root);
        if !directory.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_files(&directory, &mut files);
        files.sort();
        out.extend(files.into_iter().filter(|file| is_payload_file(file)));
    }
}
