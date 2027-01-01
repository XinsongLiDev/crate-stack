//! rustup 内网 channel 指针。
//!
//! 查询指针、把快照提升为内网 channel，
//! 并生成重写下载地址后的客户端 manifest 与配套 `.sha256` 校验文件。

use std::path::{Path, PathBuf};

use chrono::Utc;
use cratestack_common::{
    AppError, ErrorCode, PageResult, normalize_page, normalize_relative_slash_path, normalize_size,
};
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::{
    rustup_channel_pointer, rustup_package_file, rustup_snapshot, rustup_sync_task,
};
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, Set, TryInsertResult,
};
use serde::{Deserialize, Serialize};

use crate::channel_scope::{
    CHANNEL_SCOPE_SELECTED, build_scoped_manifest, missing_closure_packages, normalize_scope_kind,
};
use crate::client_manifest::{ensure_checksum_async, materialize_async, resolve_dist_server};
use crate::digest::{sha256_bytes, sha256_file};
use crate::path::{ManifestIdentity, manifest_file_name, parse_identity};
use crate::registry::{PACKAGE_FILE_STATUS_DOWNLOADED, SNAPSHOT_STATUS_SUCCESS};
use crate::sync_task::{
    TASK_STATUS_CANCELING, TASK_STATUS_PENDING, TASK_STATUS_RUNNING, TASK_STATUS_STOPPING,
};
use crate::version::normalize_version;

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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct PromoteRustupChannelRequest {
    /// 内网 channel 名称。
    pub channel: String,
    /// 操作说明。
    pub description: Option<String>,
    /// 提升范围：0 完整快照，1 同步任务选中范围；缺省为完整快照。
    pub scope_kind: Option<i32>,
}

/// channel 指针视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupChannelPointerView {
    pub id: i64,
    pub channel: String,
    pub version: String,
    pub snapshot_id: i64,
    pub status: i32,
    pub manifest_path: Option<String>,
    pub scope_kind: i32,
    pub scope_file_count: i64,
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
            scope_kind: model.scope_kind,
            scope_file_count: model.scope_file_count,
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
    config: cratestack_config::Config,
    /// 可选的共享 SHA-256 mtime 缓存，用于提升时复用未变化文件的摘要。
    sha256_cache: Option<cratestack_platform::Sha256MtimeCache>,
}

impl RustupChannelService {
    /// 构造服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        config: cratestack_config::Config,
    ) -> Self {
        Self {
            db,
            storage,
            config,
            sha256_cache: None,
        }
    }

    /// 注入共享 SHA-256 缓存；未注入时提升流程逐文件重算摘要。
    pub fn with_sha256_cache(mut self, cache: cratestack_platform::Sha256MtimeCache) -> Self {
        self.sha256_cache = Some(cache);
        self
    }

    /// 构造仅用于提升的轻量服务。
    ///
    /// 提升流程不读取配置，只有生成客户端 manifest 时才需要 `[proxy.rustup]` 与 `[server]`，
    /// 因此导入器等调用方可省去传递配置。
    pub fn for_promotion(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self {
            db,
            storage,
            config: cratestack_config::Config::default(),
            sha256_cache: None,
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
        self.promote_inner(snapshot_id, request, false, false)
            .await?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::InternalError, "显式提升 channel 未生成指针")
            })
    }

    /// 提升实现。
    ///
    /// skip_if_current 为真时，若该快照已被提升到同一 channel，直接返回现有指针，
    /// 避免导入后自动提升重复扫描全部包文件。
    async fn promote_inner(
        &self,
        snapshot_id: i64,
        request: PromoteRustupChannelRequest,
        skip_if_current: bool,
        require_newer: bool,
    ) -> Result<Option<RustupChannelPointerView>, AppError> {
        let scope_kind = normalize_scope_kind(request.scope_kind)?;
        let channel = normalize_channel(&request.channel)?;
        let description = normalize_description(request.description.as_deref())?;
        let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "rustup 快照不存在")
            })?;
        if skip_if_current
            && let Some(pointer) = rustup_channel_pointer::Entity::find()
                .filter(rustup_channel_pointer::Column::Channel.eq(channel.as_str()))
                .one(&self.db)
                .await
                .map_err(map_db_error)?
            && pointer.status == POINTER_STATUS_PROMOTED
            && pointer.snapshot_id == snapshot.id
            && pointer.scope_kind == scope_kind
        {
            return Ok(Some(RustupChannelPointerView::from_model(&pointer)));
        }
        // 繁重工作（逐文件读取并计算 SHA-256、生成范围 manifest）在写事务外完成，
        // 避免 SQLite 唯一写锁被按分钟占用，拖垮同步下载等并发写者。
        let prepared = prepare_snapshot_ready(
            &self.storage,
            &self.db,
            &snapshot,
            scope_kind,
            self.sha256_cache.as_ref(),
        )
        .await?;
        let backend = self.db.get_database_backend();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let snapshot =
                    with_row_lock(rustup_snapshot::Entity::find_by_id(snapshot_id), backend)
                        .one(txn)
                        .await
                        .map_err(map_db_error)?
                        .ok_or_else(|| {
                            AppError::with_message(
                                ErrorCode::ArtifactFileNotFound,
                                "rustup 快照不存在",
                            )
                        })?;
                // 锁定已有 channel 指针，让并发提升在同一行上串行比较版本；
                // 首次创建时没有可锁的行，后续用 UNIQUE 冲突的 do_nothing 路径重查。
                let existing = with_row_lock(
                    rustup_channel_pointer::Entity::find()
                        .filter(rustup_channel_pointer::Column::Channel.eq(channel.as_str())),
                    backend,
                )
                .one(txn)
                .await
                .map_err(map_db_error)?;
                if skip_if_current
                    && let Some(pointer) = existing.as_ref()
                    && pointer.status == POINTER_STATUS_PROMOTED
                    && pointer.snapshot_id == snapshot.id
                    && pointer.scope_kind == scope_kind
                {
                    return Ok(Some(RustupChannelPointerView::from_model(pointer)));
                }
                // 自动提升必须在写事务内比较版本，避免两个导入事务都在事务外看到旧指针后，
                // 较旧版本最后提交覆盖较新 channel。
                if require_newer
                    && let Some(pointer) = existing.as_ref()
                    && pointer.status == POINTER_STATUS_PROMOTED
                    && !version_is_newer(&snapshot.version, &pointer.version)
                {
                    tracing::info!(
                        channel = %channel,
                        current_version = %pointer.version,
                        imported_version = %snapshot.version,
                        "目标 channel 已有同版本或更新版本，跳过自动提升"
                    );
                    return Ok(None);
                }
                // 事务内只做轻量重查：确认预校验之后没有启动同步任务，并且包文件清单
                // 与校验时完全一致。磁盘哈希不在事务内重复执行。
                let current = inspect_snapshot_ready(txn, &snapshot, scope_kind).await?;
                if current != prepared.metadata {
                    return Err(AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
                        "rustup 快照在校验期间发生变化，请重试提升 channel",
                    ));
                }
                let manifest_path = prepared.published_manifest_path.clone();
                let scope_file_count = i64::try_from(current.expectations.len())
                    .map_err(|_| AppError::new(ErrorCode::InternalError))?;
                let now = cratestack_common::time::now().fixed_offset();
                let pointer = match existing {
                    Some(model) => {
                        let mut active: rustup_channel_pointer::ActiveModel = model.into();
                        active.version = Set(snapshot.version.clone());
                        active.snapshot_id = Set(snapshot.id);
                        active.status = Set(POINTER_STATUS_PROMOTED);
                        active.manifest_path = Set(manifest_path.clone());
                        active.scope_kind = Set(scope_kind);
                        active.scope_file_count = Set(scope_file_count);
                        active.description = Set(description.clone());
                        active.updated_at = Set(now);
                        active.update(txn).await.map_err(map_db_error)?
                    }
                    None => {
                        let inserted = rustup_channel_pointer::Entity::insert(
                            rustup_channel_pointer::ActiveModel {
                                channel: Set(channel.clone()),
                                version: Set(snapshot.version.clone()),
                                snapshot_id: Set(snapshot.id),
                                status: Set(POINTER_STATUS_PROMOTED),
                                manifest_path: Set(manifest_path.clone()),
                                scope_kind: Set(scope_kind),
                                scope_file_count: Set(scope_file_count),
                                description: Set(description.clone()),
                                created_at: Set(now),
                                updated_at: Set(now),
                                ..Default::default()
                            },
                        )
                        .on_conflict_do_nothing_on([rustup_channel_pointer::Column::Channel])
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                        let current = rustup_channel_pointer::Entity::find()
                            .filter(rustup_channel_pointer::Column::Channel.eq(channel.as_str()))
                            .one(txn)
                            .await
                            .map_err(map_db_error)?
                            .ok_or_else(|| {
                                AppError::with_message(
                                    ErrorCode::InternalError,
                                    "rustup channel 指针写入后未找到",
                                )
                            })?;
                        match inserted {
                            TryInsertResult::Inserted(_) => current,
                            TryInsertResult::Empty => {
                                return Err(AppError::with_message(
                                    ErrorCode::InternalError,
                                    "rustup channel 指针未执行写入",
                                ));
                            }
                            TryInsertResult::Conflicted => {
                                // 并发首次创建已经提交：在锁外重查后仍需重新执行版本比较。
                                if skip_if_current
                                    && current.status == POINTER_STATUS_PROMOTED
                                    && current.snapshot_id == snapshot.id
                                    && current.scope_kind == scope_kind
                                {
                                    return Ok(Some(RustupChannelPointerView::from_model(
                                        &current,
                                    )));
                                }
                                if require_newer
                                    && current.status == POINTER_STATUS_PROMOTED
                                    && !version_is_newer(&snapshot.version, &current.version)
                                {
                                    tracing::info!(
                                        channel = %channel,
                                        current_version = %current.version,
                                        imported_version = %snapshot.version,
                                        "目标 channel 已有同版本或更新版本，跳过自动提升"
                                    );
                                    return Ok(None);
                                }
                                let mut active: rustup_channel_pointer::ActiveModel =
                                    current.into();
                                active.version = Set(snapshot.version.clone());
                                active.snapshot_id = Set(snapshot.id);
                                active.status = Set(POINTER_STATUS_PROMOTED);
                                active.manifest_path = Set(manifest_path.clone());
                                active.scope_kind = Set(scope_kind);
                                active.scope_file_count = Set(scope_file_count);
                                active.description = Set(description.clone());
                                active.updated_at = Set(now);
                                active.update(txn).await.map_err(map_db_error)?
                            }
                        }
                    }
                };
                clear_previous_promoted(txn, &channel, snapshot.id, now).await?;
                let mut active: rustup_snapshot::ActiveModel = snapshot.into();
                active.promoted_channel = Set(Some(channel.clone()));
                active.release_status = Set(Some(POINTER_STATUS_PROMOTED));
                active.updated_at = Set(now);
                active.update(txn).await.map_err(map_db_error)?;
                Ok(Some(RustupChannelPointerView::from_model(&pointer)))
            })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 自动提升：仅当 channel 尚未提升，或已提升版本更旧时写入。
    ///
    /// 返回 `None` 表示目标 channel 已有更新或同版本指针，本次未改动。
    pub async fn promote_if_newer(
        &self,
        snapshot_id: i64,
        channel: &str,
    ) -> Result<Option<RustupChannelPointerView>, AppError> {
        let target = normalize_channel(channel)?;
        let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "rustup 快照不存在")
            })?;
        let current = self.find_promoted(&target).await?;
        if let Some(pointer) = current
            && !version_is_newer(&snapshot.version, &pointer.version)
        {
            tracing::info!(
                channel = %target,
                current_version = %pointer.version,
                imported_version = %snapshot.version,
                "目标 channel 已有同版本或更新版本，跳过自动提升"
            );
            return Ok(None);
        }
        let request = PromoteRustupChannelRequest {
            channel: target.clone(),
            description: Some("导入后自动提升".to_owned()),
            scope_kind: None,
        };
        self.promote_inner(snapshot_id, request, true, true).await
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
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let manifest_path = pointer
            .manifest_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let source = self.resolve_manifest(manifest_path).await?;
        let target_directory = source
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| source.clone());
        let identity = ManifestIdentity::Channel(channel);
        let dist_server = self.dist_server()?;
        materialize_async(
            source,
            target_directory,
            manifest_file_name(&identity),
            dist_server,
        )
        .await
    }

    /// 生成 channel manifest 的 `.sha256` 校验文件。
    pub async fn promoted_manifest_checksum(&self, channel: &str) -> Result<PathBuf, AppError> {
        let manifest = self.promoted_manifest(channel).await?;
        ensure_checksum_async(manifest).await
    }

    /// 生成指定 Rust 版本的客户端 manifest 文件。
    pub async fn version_manifest(&self, version: &str) -> Result<PathBuf, AppError> {
        let identity = version_identity(version)?;
        let snapshot = self.find_by_identity(&identity).await?.ok_or_else(|| {
            AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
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
                    ErrorCode::ArtifactFileNotFound,
                    "该 Rust 版本快照缺少 manifest",
                )
            })?;
        let source = self.resolve_version_manifest(manifest_path).await?;
        let target_directory = source
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| source.clone());
        let dist_server = self.dist_server()?;
        materialize_async(
            source,
            target_directory,
            manifest_file_name(&identity),
            dist_server,
        )
        .await
    }

    /// 生成指定 Rust 版本 manifest 的 `.sha256` 校验文件。
    pub async fn version_manifest_checksum(&self, version: &str) -> Result<PathBuf, AppError> {
        let manifest = self.version_manifest(version).await?;
        ensure_checksum_async(manifest).await
    }

    async fn resolve_manifest(&self, manifest_path: &str) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let manifest_path = manifest_path.trim().to_owned();
        tokio::task::spawn_blocking(move || {
            let normalized = normalize_relative_slash_path(&manifest_path).map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    "无法生成本地 rustup channel manifest",
                )
                .with_source(error)
            })?;
            let source = storage.resolve(Path::new(&normalized)).map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    "无法生成本地 rustup channel manifest",
                )
                .with_source(error)
            })?;
            if !source.is_file() {
                return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
            }
            Ok(source)
        })
        .await
        .map_err(join_error)?
    }

    async fn resolve_version_manifest(&self, manifest_path: &str) -> Result<PathBuf, AppError> {
        let storage = self.storage.clone();
        let manifest_path = manifest_path.trim().to_owned();
        tokio::task::spawn_blocking(move || {
            let normalized = normalize_relative_slash_path(&manifest_path).map_err(|error| {
                AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "该 Rust 版本 manifest 路径不合法",
                )
                .with_source(error)
            })?;
            let source = storage.resolve(Path::new(&normalized)).map_err(|error| {
                AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "该 Rust 版本 manifest 路径不合法",
                )
                .with_source(error)
            })?;
            if !source.is_file() {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "该 Rust 版本 manifest 文件不存在",
                ));
            }
            Ok(source)
        })
        .await
        .map_err(join_error)?
    }

    fn dist_server(&self) -> Result<String, AppError> {
        resolve_dist_server(
            self.config.proxy.rustup.client_dist_server.as_deref(),
            self.config.server.public_base_url.as_deref(),
            self.config.server.port,
        )
    }

    async fn find_by_identity(
        &self,
        identity: &ManifestIdentity,
    ) -> Result<Option<rustup_snapshot::Model>, AppError> {
        let key = identity.to_string();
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
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "Rust 版本格式不合法")
    })
}

fn normalize_channel(channel: &str) -> Result<String, AppError> {
    let trimmed = channel.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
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
            ErrorCode::ValidationFailed,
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

/// 校验并规范化一组 channel 名称，去重后保持输入顺序。
pub fn normalize_channels(values: &[String]) -> Result<Vec<String>, AppError> {
    let mut normalized = Vec::with_capacity(values.len());
    for value in values {
        let channel = normalize_channel(value)?;
        if !normalized.contains(&channel) {
            normalized.push(channel);
        }
    }
    Ok(normalized)
}

/// 比较两个 Rust 版本号，判断候选版本是否更新。
///
/// 使用 `semver` 解析稳定的 `x.y.z[-prerelease]` 版本；无法按 SemVer 解析的
/// channel 名称等输入回退到点分数字前缀比较，保证既有调用点不会因格式异常报错。
pub(crate) fn version_is_newer(candidate: &str, current: &str) -> bool {
    let candidate = candidate.trim();
    let current = current.trim();
    if let (Ok(left), Ok(right)) = (
        semver::Version::parse(candidate),
        semver::Version::parse(current),
    ) {
        return left > right;
    }
    fn numeric_prefix(value: &str) -> Vec<u64> {
        value
            .split('.')
            .map_while(|segment| {
                let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().ok()
            })
            .collect()
    }
    match numeric_prefix(candidate).cmp(&numeric_prefix(current)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => candidate > current,
    }
}

/// 快照提升校验所需的轻量元数据（不包含磁盘读取与哈希）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotMetadata {
    manifest_path: Option<String>,
    expectations: Vec<PackageFileExpectation>,
}

/// 已完成的繁重预校验结果。
#[derive(Debug, Clone)]
struct PreparedSnapshot {
    metadata: SnapshotMetadata,
    published_manifest_path: Option<String>,
}

/// 在给定连接/事务上执行提升前的轻量一致性校验。
async fn inspect_snapshot_ready<C>(
    conn: &C,
    snapshot: &rustup_snapshot::Model,
    scope_kind: i32,
) -> Result<SnapshotMetadata, AppError>
where
    C: ConnectionTrait,
{
    if snapshot.status != SNAPSHOT_STATUS_SUCCESS {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "rustup 快照未就绪，无法提升 channel",
        ));
    }
    let manifest_path = snapshot
        .manifest_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "快照缺少 manifest，无法提升",
            )
        })?
        .to_owned();
    let active_task = rustup_sync_task::Entity::find()
        .filter(rustup_sync_task::Column::SnapshotId.eq(snapshot.id))
        .filter(rustup_sync_task::Column::Status.is_in(vec![
            TASK_STATUS_PENDING,
            TASK_STATUS_RUNNING,
            TASK_STATUS_STOPPING,
            TASK_STATUS_CANCELING,
        ]))
        .one(conn)
        .await
        .map_err(map_db_error)?;
    if let Some(task) = active_task {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            format!(
                "rustup 快照仍有同步任务运行中（任务 #{} 状态 {}），无法提升 channel",
                task.id, task.status
            ),
        ));
    }
    let mut query = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot.id))
        .filter(rustup_package_file::Column::Available.eq(true));
    if scope_kind == CHANNEL_SCOPE_SELECTED {
        query = query.filter(rustup_package_file::Column::Selected.eq(true));
    }
    let files = query.all(conn).await.map_err(map_db_error)?;
    if files.is_empty() {
        let message = if scope_kind == CHANNEL_SCOPE_SELECTED {
            "rustup 快照不完整：没有同步任务选中的包文件，无法按范围提升"
        } else {
            "rustup 快照不完整：没有可提升的包文件"
        };
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            message,
        ));
    }
    if scope_kind == CHANNEL_SCOPE_SELECTED {
        let selected_pairs: Vec<(String, String)> = files
            .iter()
            .map(|file| {
                (
                    file.package_name.clone(),
                    file.target_triple
                        .as_deref()
                        .or(file.host_triple.as_deref())
                        .unwrap_or("")
                        .to_owned(),
                )
            })
            .collect();
        let missing = missing_closure_packages(&selected_pairs);
        if !missing.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                format!(
                    "rustup 快照不完整：同步范围缺少最小安装闭包组件 {}",
                    missing.join(", ")
                ),
            ));
        }
    }
    let total = files.len();
    let completed = files
        .iter()
        .filter(|file| file.status == PACKAGE_FILE_STATUS_DOWNLOADED)
        .count();
    if completed < total {
        let failed = files
            .iter()
            .filter(|file| file.status == crate::registry::PACKAGE_FILE_STATUS_FAILED)
            .count();
        let pending = total - completed - failed;
        let samples: Vec<String> = files
            .iter()
            .filter(|file| file.status != PACKAGE_FILE_STATUS_DOWNLOADED)
            .take(5)
            .map(|file| format!("{}（状态 {}）", file.file_name, file.status))
            .collect();
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            format!(
                "rustup 快照不完整：范围内 {total} 个包文件，已完成 {completed} 个，未完成 {pending} 个，失败 {failed} 个；示例: {}",
                samples.join(", ")
            ),
        ));
    }
    let mut expectations: Vec<PackageFileExpectation> = files
        .iter()
        .map(|file| PackageFileExpectation {
            package_name: file.package_name.clone(),
            selected_target: file
                .target_triple
                .as_deref()
                .or(file.host_triple.as_deref())
                .unwrap_or("")
                .to_owned(),
            file_name: file.file_name.clone(),
            status: file.status,
            storage_path: file.storage_path.clone(),
            size_bytes: file.size_bytes,
            sha256: file.sha256.clone(),
        })
        .collect();
    expectations.sort_by(|left, right| {
        (
            left.file_name.as_str(),
            left.storage_path.as_deref(),
            left.package_name.as_str(),
            left.selected_target.as_str(),
        )
            .cmp(&(
                right.file_name.as_str(),
                right.storage_path.as_deref(),
                right.package_name.as_str(),
                right.selected_target.as_str(),
            ))
    });
    Ok(SnapshotMetadata {
        manifest_path: Some(manifest_path),
        expectations,
    })
}

/// 在写事务外完成提升前的繁重校验：manifest 存在性、逐文件 SHA-256 与范围 manifest 生成。
async fn prepare_snapshot_ready(
    storage: &LocalStorage,
    db: &DatabaseConnection,
    snapshot: &rustup_snapshot::Model,
    scope_kind: i32,
    sha256_cache: Option<&cratestack_platform::Sha256MtimeCache>,
) -> Result<PreparedSnapshot, AppError> {
    let metadata = inspect_snapshot_ready(db, snapshot, scope_kind).await?;
    let manifest_path = metadata.manifest_path.clone().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "快照缺少 manifest，无法提升",
        )
    })?;
    let storage_for_manifest = storage.clone();
    let manifest_relative = manifest_path.clone();
    let manifest_exists = tokio::task::spawn_blocking(move || {
        storage_for_manifest.exists(Path::new(&manifest_relative))
    })
    .await
    .map_err(join_error)?
    .map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "快照 manifest 路径不合法，无法提升",
        )
        .with_source(error)
    })?;
    if !manifest_exists {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "快照 manifest 文件不存在，无法提升",
        ));
    }
    verify_snapshot_files(storage, &metadata.expectations, sha256_cache).await?;
    let published_manifest_path = if scope_kind == CHANNEL_SCOPE_SELECTED {
        Some(
            write_scoped_manifest(storage, &manifest_path, snapshot.id, &metadata.expectations)
                .await?,
        )
    } else {
        Some(manifest_path)
    };
    Ok(PreparedSnapshot {
        metadata,
        published_manifest_path,
    })
}

/// 逐文件校验磁盘存在性、大小与 SHA-256（阻塞 IO 放入 spawn_blocking）。
async fn verify_snapshot_files(
    storage: &LocalStorage,
    expectations: &[PackageFileExpectation],
    sha256_cache: Option<&cratestack_platform::Sha256MtimeCache>,
) -> Result<(), AppError> {
    if let Some(cache) = sha256_cache {
        for expectation in expectations {
            let storage_for_verify = storage.clone();
            let expectation_for_prepare = expectation.clone();
            let (path, expected) = tokio::task::spawn_blocking(move || {
                verify_package_file_prepare(&storage_for_verify, &expectation_for_prepare)
            })
            .await
            .map_err(join_error)?
            .map_err(|error| {
                AppError::with_message(
                    error.code(),
                    format!("包文件 {}: {}", expectation.file_name, error.message()),
                )
            })?;
            let actual = cache.sha256(&path, true).await.map_err(|error| {
                AppError::with_message(
                    ErrorCode::ArtifactDuplicate,
                    format!(
                        "包文件 {}: rustup 快照不完整：无法计算包文件 SHA-256",
                        expectation.file_name
                    ),
                )
                .with_source(error)
            })?;
            if !actual.eq_ignore_ascii_case(&expected) {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactDuplicate,
                    format!(
                        "包文件 {}: rustup 快照不完整：包文件 SHA-256 与清单不一致",
                        expectation.file_name
                    ),
                ));
            }
        }
        return Ok(());
    }
    let storage_for_verify = storage.clone();
    let expectations = expectations.to_vec();
    tokio::task::spawn_blocking(move || {
        for expectation in &expectations {
            verify_package_file(&storage_for_verify, expectation).map_err(|error| {
                AppError::with_message(
                    error.code(),
                    format!("包文件 {}: {}", expectation.file_name, error.message()),
                )
            })?;
        }
        Ok::<(), AppError>(())
    })
    .await
    .map_err(join_error)??;
    Ok(())
}

/// 生成并落盘按同步范围裁剪的 manifest 及其 .sha256 文件，返回相对路径。
async fn write_scoped_manifest(
    storage: &LocalStorage,
    manifest_path: &str,
    snapshot_id: i64,
    expectations: &[PackageFileExpectation],
) -> Result<String, AppError> {
    let selected_pairs: Vec<(String, String)> = expectations
        .iter()
        .map(|file| (file.package_name.clone(), file.selected_target.clone()))
        .collect();
    let source_relative = manifest_path.to_owned();
    let storage_for_source = storage.clone();
    let source_text = tokio::task::spawn_blocking(move || {
        let source_relative = normalize_relative_slash_path(&source_relative).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "快照 manifest 路径不合法，无法生成范围 manifest",
            )
            .with_source(error)
        })?;
        let path = storage_for_source
            .resolve(Path::new(&source_relative))
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoRepositoryZipMissingEntry,
                    "快照 manifest 路径不合法，无法生成范围 manifest",
                )
                .with_source(error)
            })?;
        std::fs::read_to_string(&path).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "快照 manifest 无法读取，无法生成范围 manifest",
            )
            .with_source(error)
        })
    })
    .await
    .map_err(join_error)??;
    let derived_text = build_scoped_manifest(&source_text, &selected_pairs)?;
    let digest = sha256_bytes(derived_text.as_bytes());
    let short_digest = digest.get(..16).unwrap_or(&digest);
    let derived_relative = format!("rustup/channel-scopes/{snapshot_id}-{short_digest}.toml");
    let checksum_relative = format!("{derived_relative}.sha256");
    let file_name = Path::new(&derived_relative)
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{short_digest}.toml"));
    let checksum_text = format!("{digest}  {file_name}\n");
    let storage_for_write = storage.clone();
    let derived_for_write = derived_relative.clone();
    tokio::task::spawn_blocking(move || {
        if !storage_for_write.exists(Path::new(&derived_for_write))? {
            let mut bytes = derived_text.as_bytes();
            storage_for_write.save(Path::new(&derived_for_write), &mut bytes)?;
        }
        if !storage_for_write.exists(Path::new(&checksum_relative))? {
            let mut bytes = checksum_text.as_bytes();
            storage_for_write.save(Path::new(&checksum_relative), &mut bytes)?;
        }
        Ok::<(), AppError>(())
    })
    .await
    .map_err(join_error)??;
    Ok(derived_relative)
}

/// 提升前校验所需的包文件元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PackageFileExpectation {
    package_name: String,
    selected_target: String,
    file_name: String,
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
fn verify_package_file_prepare(
    storage: &LocalStorage,
    file: &PackageFileExpectation,
) -> Result<(PathBuf, String), AppError> {
    if file.status != PACKAGE_FILE_STATUS_DOWNLOADED {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：存在尚未下载完成的包文件",
        ));
    }
    let storage_path = file
        .storage_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "rustup 快照不完整：包文件缺少存储路径",
            )
        })?;
    let expected = file
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "rustup 快照不完整：包文件缺少 SHA-256 摘要",
            )
        })?;
    let normalized_path = normalize_relative_slash_path(storage_path).map_err(|error| {
        AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：包文件存储路径不合法",
        )
        .with_source(error)
    })?;
    let path = storage
        .resolve(Path::new(&normalized_path))
        .map_err(|error| {
            AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "rustup 快照不完整：包文件存储路径不合法",
            )
            .with_source(error)
        })?;
    if !path.is_file() {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：包文件不存在",
        ));
    }
    let size = std::fs::metadata(&path)
        .map_err(|_| {
            AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "rustup 快照不完整：无法读取包文件元数据",
            )
        })?
        .len();
    if u64::try_from(file.size_bytes).ok() != Some(size) {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：包文件大小与清单不一致",
        ));
    }
    Ok((path, expected.to_owned()))
}

fn verify_package_file(
    storage: &LocalStorage,
    file: &PackageFileExpectation,
) -> Result<(), AppError> {
    let (path, expected) = verify_package_file_prepare(storage, file)?;
    let actual = sha256_file(&path).map_err(|_| {
        AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：无法计算包文件 SHA-256",
        )
    })?;
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "rustup 快照不完整：包文件 SHA-256 与清单不一致",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions_are_detected() {
        assert!(version_is_newer("1.100.1", "1.99.1"));
        assert!(version_is_newer("1.99.2", "1.99.1"));
        assert!(!version_is_newer("1.99.1", "1.99.1"));
        assert!(!version_is_newer("1.98.0", "1.99.1"));
    }

    #[test]
    fn dated_nightly_compares_lexically_after_prefix() {
        // 前缀完全相同时退回原串比较，保证带日期的 nightly 也能辨识先后。
        assert!(version_is_newer(
            "1.99.0-nightly.2026-01-02",
            "1.99.0-nightly.2026-01-01"
        ));
        assert!(!version_is_newer(
            "1.99.0-nightly.2026-01-01",
            "1.99.0-nightly.2026-01-02"
        ));
    }

    #[test]
    fn prerelease_versions_follow_semver_ordering() {
        assert!(version_is_newer("1.99.0-beta.10", "1.99.0-beta.2"));
        assert!(version_is_newer("1.99.0", "1.99.0-rc.1"));
        assert!(!version_is_newer("1.99.0-rc.1", "1.99.0"));
    }

    #[test]
    fn channels_are_normalized_and_deduplicated() {
        let channels = normalize_channels(&[
            " Stable ".to_owned(),
            "beta".to_owned(),
            "STABLE".to_owned(),
        ])
        .expect("channel 应可规范化");
        assert_eq!(channels, vec!["stable".to_owned(), "beta".to_owned()]);
        let error = normalize_channels(&["dev".to_owned()]).expect_err("非法 channel 必须报错");
        assert_eq!(error.code(), ErrorCode::ValidationFailed);
    }
}
