//! rustup 内网 channel 指针。
//!
//! 对应 Java 版 `RustupChannelPointerServiceImpl`：查询指针、把快照提升为内网 channel，
//! 并生成重写下载地址后的客户端 manifest 与配套 `.sha256` 校验文件。

use std::path::{Path, PathBuf};

use chrono::Utc;
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_infra::entity::{rustup_channel_pointer, rustup_package_file, rustup_snapshot};
use rsp_infra::storage::LocalStorage;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};

use crate::client_manifest::{ensure_checksum, materialize, resolve_dist_server};
use crate::digest::sha256_file;
use crate::path::{ManifestIdentity, manifest_file_name, normalize_version, parse_identity};
use crate::registry::{PACKAGE_FILE_STATUS_DOWNLOADED, SNAPSHOT_STATUS_SUCCESS};

/// 支持的滚动 channel。
pub const SUPPORTED_CHANNELS: [&str; 3] = ["stable", "beta", "nightly"];
/// 指针状态：可发布。
pub const POINTER_STATUS_READY: i32 = 3;
/// 指针状态：已提升。
pub const POINTER_STATUS_PROMOTED: i32 = 4;
/// channel 名最大长度。
const CHANNEL_MAX_LEN: usize = 64;
/// 说明最大长度。
const DESCRIPTION_MAX_LEN: usize = 512;

/// 提升 channel 指针请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteRustupChannelRequest {
    /// 内网 channel 名称。
    pub channel: String,
    /// 操作说明。
    pub description: Option<String>,
}

/// channel 指针视图，对齐 Java 版 `RustupChannelPointerResponse`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupChannelPointerView {
    pub id: i64,
    pub channel: String,
    pub version: String,
    pub snapshot_id: i64,
    pub status: i32,
    pub manifest_path: Option<String>,
    pub description: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl RustupChannelPointerView {
    /// 由实体模型构造视图。
    pub fn from_model(model: &rustup_channel_pointer::Model) -> Self {
        Self {
            id: model.id,
            channel: model.channel.clone(),
            version: model.version.clone(),
            snapshot_id: model.snapshot_id,
            status: model.status,
            manifest_path: model.manifest_path.clone(),
            description: model.description.clone(),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// channel 指针服务。
#[derive(Debug, Clone)]
pub struct RustupChannelService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: rsp_config::Config,
}

impl RustupChannelService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: rsp_config::Config) -> Self {
        Self {
            db,
            storage,
            config,
        }
    }

    /// 列出全部指针，按 channel 升序。
    pub async fn list(&self) -> Result<Vec<RustupChannelPointerView>, AppError> {
        let rows = rustup_channel_pointer::Entity::find()
            .order_by_asc(rustup_channel_pointer::Column::Channel)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(rows
            .iter()
            .map(RustupChannelPointerView::from_model)
            .collect())
    }

    /// 分页列出指针，按 channel 升序。
    pub async fn page(
        &self,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RustupChannelPointerView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = rustup_channel_pointer::Entity::find()
            .order_by_asc(rustup_channel_pointer::Column::Channel)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows
            .iter()
            .map(RustupChannelPointerView::from_model)
            .collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 把快照提升为指定内网 channel。
    pub async fn promote(
        &self,
        snapshot_id: i64,
        request: PromoteRustupChannelRequest,
    ) -> Result<RustupChannelPointerView, AppError> {
        let channel = normalize_channel(&request.channel)?;
        let description = normalize_description(request.description.as_deref())?;
        let storage = self.storage.clone();
        let db = self.db.clone();
        db.transaction(move |txn| {
            Box::pin(async move {
                let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
                    .lock_exclusive()
                    .one(txn)
                    .await
                    .map_err(map_db_error)?
                    .ok_or_else(|| {
                        AppError::with_message(
                            ErrorCode::RustupSnapshotNotFound,
                            "rustup 快照不存在",
                        )
                    })?;
                validate_snapshot_ready(&storage, txn, &snapshot).await?;
                let now = Utc::now().fixed_offset();
                let existing = rustup_channel_pointer::Entity::find()
                    .filter(rustup_channel_pointer::Column::Channel.eq(channel.as_str()))
                    .one(txn)
                    .await
                    .map_err(map_db_error)?;
                let pointer = match existing {
                    Some(model) => {
                        let mut active: rustup_channel_pointer::ActiveModel = model.into();
                        active.version = Set(snapshot.version.clone());
                        active.snapshot_id = Set(snapshot.id);
                        active.status = Set(POINTER_STATUS_PROMOTED);
                        active.manifest_path = Set(snapshot.manifest_path.clone());
                        active.description = Set(description.clone());
                        active.updated_at = Set(now);
                        active.update(txn).await.map_err(map_db_error)?
                    }
                    None => rustup_channel_pointer::ActiveModel {
                        channel: Set(channel.clone()),
                        version: Set(snapshot.version.clone()),
                        snapshot_id: Set(snapshot.id),
                        status: Set(POINTER_STATUS_PROMOTED),
                        manifest_path: Set(snapshot.manifest_path.clone()),
                        description: Set(description.clone()),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(txn)
                    .await
                    .map_err(map_db_error)?,
                };
                clear_previous_promoted(txn, &channel, snapshot.id, now).await?;
                let mut active: rustup_snapshot::ActiveModel = snapshot.into();
                active.promoted_channel = Set(Some(channel.clone()));
                active.release_status = Set(Some(POINTER_STATUS_PROMOTED));
                active.updated_at = Set(now);
                active.update(txn).await.map_err(map_db_error)?;
                Ok(RustupChannelPointerView::from_model(&pointer))
            })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 查询已提升的 channel 指针。
    pub async fn find_promoted(
        &self,
        channel: &str,
    ) -> Result<Option<rustup_channel_pointer::Model>, AppError> {
        let channel = normalize_channel(channel)?;
        rustup_channel_pointer::Entity::find()
            .filter(rustup_channel_pointer::Column::Channel.eq(channel))
            .filter(rustup_channel_pointer::Column::Status.eq(POINTER_STATUS_PROMOTED))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }

    /// 生成 channel 的客户端 manifest 文件。
    pub async fn promoted_manifest(&self, channel: &str) -> Result<PathBuf, AppError> {
        let channel = normalize_channel(channel)?;
        let pointer = self
            .find_promoted(&channel)
            .await?
            .ok_or_else(|| AppError::new(ErrorCode::RustupChannelPointerMissing))?;
        let manifest_path = pointer
            .manifest_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::new(ErrorCode::RustupChannelPointerMissing))?;
        let source = self.resolve_manifest(manifest_path)?;
        let target_directory = source
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| source.clone());
        let identity = ManifestIdentity::Channel(channel);
        let dist_server = self.dist_server()?;
        materialize(
            &source,
            &target_directory,
            &manifest_file_name(&identity),
            &dist_server,
        )
    }

    /// 生成 channel manifest 的 `.sha256` 校验文件。
    pub async fn promoted_manifest_checksum(&self, channel: &str) -> Result<PathBuf, AppError> {
        let manifest = self.promoted_manifest(channel).await?;
        ensure_checksum(&manifest)
    }

    /// 生成指定 Rust 版本的客户端 manifest 文件。
    pub async fn version_manifest(&self, version: &str) -> Result<PathBuf, AppError> {
        let identity = version_identity(version)?;
        let snapshot = self.find_by_identity(&identity).await?.ok_or_else(|| {
            AppError::with_message(
                ErrorCode::RustupVersionManifestMissing,
                "本地不存在该 Rust 版本的快照",
            )
        })?;
        let manifest_path = snapshot
            .manifest_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::with_message(
                    ErrorCode::RustupVersionManifestMissing,
                    "该 Rust 版本快照缺少 manifest",
                )
            })?;
        let source = self.resolve_version_manifest(manifest_path)?;
        let target_directory = source
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| source.clone());
        let dist_server = self.dist_server()?;
        materialize(
            &source,
            &target_directory,
            &manifest_file_name(&identity),
            &dist_server,
        )
    }

    /// 生成指定 Rust 版本 manifest 的 `.sha256` 校验文件。
    pub async fn version_manifest_checksum(&self, version: &str) -> Result<PathBuf, AppError> {
        let manifest = self.version_manifest(version).await?;
        ensure_checksum(&manifest)
    }

    fn resolve_manifest(&self, manifest_path: &str) -> Result<PathBuf, AppError> {
        let source = self
            .storage
            .resolve(Path::new(manifest_path))
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::RustupChannelManifestInvalid,
                    "无法生成本地 rustup channel manifest",
                )
                .with_source(error)
            })?;
        if !source.is_file() {
            return Err(AppError::new(ErrorCode::RustupChannelManifestMissing));
        }
        Ok(source)
    }

    fn resolve_version_manifest(&self, manifest_path: &str) -> Result<PathBuf, AppError> {
        let source = self
            .storage
            .resolve(Path::new(manifest_path))
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::RustupVersionManifestMissing,
                    "该 Rust 版本 manifest 路径不合法",
                )
                .with_source(error)
            })?;
        if !source.is_file() {
            return Err(AppError::with_message(
                ErrorCode::RustupVersionManifestMissing,
                "该 Rust 版本 manifest 文件不存在",
            ));
        }
        Ok(source)
    }

    fn dist_server(&self) -> Result<String, AppError> {
        resolve_dist_server(
            self.config.proxy.rustup.dist_server.as_deref(),
            self.config.server.public_base_url.as_deref(),
        )
    }

    async fn find_by_identity(
        &self,
        identity: &ManifestIdentity,
    ) -> Result<Option<rustup_snapshot::Model>, AppError> {
        let key = identity.as_str();
        let row = rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::VersionKey.eq(key.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if row.is_some() || identity.is_dated() {
            return Ok(row);
        }
        rustup_snapshot::Entity::find()
            .filter(rustup_snapshot::Column::Version.eq(key))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }
}

fn version_identity(version: &str) -> Result<ManifestIdentity, AppError> {
    let normalized = normalize_version(version)?;
    parse_identity(&normalized).ok_or_else(|| {
        AppError::with_message(ErrorCode::RustupVersionInvalid, "Rust 版本格式不合法")
    })
}

fn normalize_channel(channel: &str) -> Result<String, AppError> {
    let trimmed = channel.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::RustupChannelInvalid,
            "rustup channel 不能为空",
        ));
    }
    if trimmed.chars().count() > CHANNEL_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("channel 长度不能超过 {CHANNEL_MAX_LEN}"),
        ));
    }
    let lowered = trimmed.to_ascii_lowercase();
    if !SUPPORTED_CHANNELS.contains(&lowered.as_str()) {
        return Err(AppError::with_message(
            ErrorCode::RustupChannelInvalid,
            "仅支持 stable、beta、nightly channel",
        ));
    }
    Ok(lowered)
}

fn normalize_description(description: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(value) = description else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > DESCRIPTION_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("说明长度不能超过 {DESCRIPTION_MAX_LEN}"),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

async fn validate_snapshot_ready(
    storage: &LocalStorage,
    txn: &sea_orm::DatabaseTransaction,
    snapshot: &rustup_snapshot::Model,
) -> Result<(), AppError> {
    if snapshot.status != SNAPSHOT_STATUS_SUCCESS {
        return Err(AppError::new(ErrorCode::RustupSnapshotNotReady));
    }
    let manifest_path = snapshot
        .manifest_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::RustupSnapshotManifestMissing,
                "快照缺少 manifest，无法提升",
            )
        })?;
    let manifest = storage.resolve(Path::new(manifest_path)).map_err(|error| {
        AppError::with_message(
            ErrorCode::RustupSnapshotManifestMissing,
            "快照 manifest 路径不合法，无法提升",
        )
        .with_source(error)
    })?;
    let storage_for_manifest = storage.clone();
    let manifest_exists =
        tokio::task::spawn_blocking(move || storage_for_manifest.exists(&manifest))
            .await
            .map_err(join_error)?
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::RustupSnapshotManifestMissing,
                    "快照 manifest 路径不合法，无法提升",
                )
                .with_source(error)
            })?;
    if !manifest_exists {
        return Err(AppError::with_message(
            ErrorCode::RustupSnapshotManifestMissing,
            "快照 manifest 文件不存在，无法提升",
        ));
    }
    let files = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot.id))
        .filter(rustup_package_file::Column::Available.eq(true))
        .all(txn)
        .await
        .map_err(map_db_error)?;
    if files.is_empty() {
        return Err(AppError::new(ErrorCode::RustupSnapshotIncomplete));
    }
    let expectations: Vec<PackageFileExpectation> = files
        .into_iter()
        .map(|file| PackageFileExpectation {
            status: file.status,
            storage_path: file.storage_path,
            size_bytes: file.size_bytes,
            sha256: file.sha256,
        })
        .collect();
    let storage = storage.clone();
    tokio::task::spawn_blocking(move || {
        for expectation in &expectations {
            verify_package_file(&storage, expectation)?;
        }
        Ok::<(), AppError>(())
    })
    .await
    .map_err(join_error)??;
    Ok(())
}

/// 提升前校验所需的包文件元数据。
#[derive(Debug, Clone)]
struct PackageFileExpectation {
    status: i32,
    storage_path: Option<String>,
    size_bytes: i64,
    sha256: Option<String>,
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "rustup channel 校验任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

async fn clear_previous_promoted(
    txn: &sea_orm::DatabaseTransaction,
    channel: &str,
    current_snapshot_id: i64,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), AppError> {
    let rows = rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::PromotedChannel.eq(channel))
        .all(txn)
        .await
        .map_err(map_db_error)?;
    for row in rows {
        if row.id == current_snapshot_id {
            continue;
        }
        let mut active: rustup_snapshot::ActiveModel = row.into();
        active.promoted_channel = Set(None);
        active.release_status = Set(Some(POINTER_STATUS_READY));
        active.updated_at = Set(now);
        active.update(txn).await.map_err(map_db_error)?;
    }
    Ok(())
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "rustup channel 数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

/// 校验包文件的大小与摘要，供提升前一致性检查使用。
///
/// 该函数执行阻塞文件 IO，必须在 `spawn_blocking` 中调用。
fn verify_package_file(
    storage: &LocalStorage,
    file: &PackageFileExpectation,
) -> Result<(), AppError> {
    if file.status != PACKAGE_FILE_STATUS_DOWNLOADED {
        return Err(AppError::new(ErrorCode::RustupSnapshotIncomplete));
    }
    let storage_path = file
        .storage_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::new(ErrorCode::RustupSnapshotIncomplete))?;
    let expected = file
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::new(ErrorCode::RustupSnapshotIncomplete))?;
    let path = storage
        .resolve(Path::new(storage_path))
        .map_err(|_| AppError::new(ErrorCode::RustupSnapshotIncomplete))?;
    if !path.is_file() {
        return Err(AppError::new(ErrorCode::RustupSnapshotIncomplete));
    }
    let size = std::fs::metadata(&path)
        .map_err(|_| AppError::new(ErrorCode::RustupSnapshotIncomplete))?
        .len();
    if size != file.size_bytes as u64 {
        return Err(AppError::new(ErrorCode::RustupSnapshotIncomplete));
    }
    let actual =
        sha256_file(&path).map_err(|_| AppError::new(ErrorCode::RustupSnapshotIncomplete))?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(AppError::new(ErrorCode::RustupSnapshotIncomplete));
    }
    Ok(())
}
