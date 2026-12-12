//! rustup 快照在线同步：拉取 manifest、落盘缓存并刷新快照元数据。
//!
//! 本模块实现 RustupSnapshotOnlineSyncService：
//!
//! - 按请求版本推导 manifest 路径，经代理拉取并解析；
//! - manifest 与 `.sha256` sidecar 落到 `rustup/dist-cache`；
//! - 在单事务内写入快照、包文件与目标矩阵，并按变化情况重置为待下载；
//! - 最后重算快照文件计数。

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::db::placeholder_of;
use rsp_infra::entity::{rustup_package_file, rustup_snapshot, rustup_target_matrix};
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::{
    EffectiveProxyEndpoint, ProxyCacheNamespace, ProxyCacheRequest, ProxyFetcher,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DatabaseTransaction,
    EntityTrait, FromQueryResult, QueryFilter, Set, Statement, TransactionTrait,
};

use crate::manifest::{
    RustupManifest, RustupManifestFile, RustupManifestMatrixEntry, parse_manifest,
};
use crate::path::{
    DIST_CACHE_ROOT, ManifestIdentity, dist_cache_path, manifest_path_for, normalize_identity,
    normalize_version, parse_identity,
};
use crate::proxy::RUSTUP_REPOSITORY_CODE;
use crate::registry::{
    PACKAGE_FILE_STATUS_DOWNLOADED, PACKAGE_FILE_STATUS_FAILED, RUSTUP_CONTENT_TYPE,
    SNAPSHOT_STATUS_SUCCESS,
};
use rsp_platform::proxy::support::rustup_dist_path;
/// 快照文件计数的聚合结果；空结果集下聚合列返回 NULL，故全部用 Option 承接。
#[derive(Debug, Default, FromQueryResult)]
struct SnapshotFileCounters {
    total_files: Option<i64>,
    total_bytes: Option<i64>,
    downloaded_files: Option<i64>,
    downloaded_bytes: Option<i64>,
    failed_files: Option<i64>,
}

/// 快照渠道固定值：按精确版本同步。
pub const SNAPSHOT_CHANNEL_VERSION: &str = "version";
/// 快照模式：仅元数据。
pub const SNAPSHOT_MODE_METADATA: i32 = 1;
/// 快照包文件与目标矩阵的分块写入大小，避免单条 SQL 绑定参数超过数据库上限。
const SNAPSHOT_ROW_CHUNK: usize = 500;

/// 快照模式：按选择范围下载。
pub const SNAPSHOT_MODE_SELECTED: i32 = 2;
/// 快照模式：全量下载。
pub const SNAPSHOT_MODE_FULL: i32 = 3;
/// 快照状态：待下载。
pub const SNAPSHOT_STATUS_PENDING: i32 = 1;
/// 发布状态：已发现。
pub const RELEASE_STATUS_DISCOVERED: i32 = 1;
/// 包文件状态：待下载。
pub const PACKAGE_FILE_STATUS_PENDING: i32 = 1;
/// manifest 变更后等待重新下载的提示。
pub const SNAPSHOT_STALE_MESSAGE: &str = "manifest 文件集合或校验信息已变化，等待重新下载";

/// 快照在线同步请求。
#[derive(Debug, Clone, Default)]
pub struct RustupSnapshotSyncRequest {
    /// 请求版本，可为 channel、dated channel 或精确版本。
    pub version: String,
    /// 同步模式 code，缺省按 METADATA 处理。
    pub mode: Option<i32>,
    /// 是否同步 rustup update-root 资源。
    pub include_rustup: bool,
    /// host triple 过滤条件。
    pub host_triples: Vec<String>,
    /// target triple 过滤条件。
    pub target_triples: Vec<String>,
    /// 组件过滤条件。
    pub components: Vec<String>,
}

/// 快照在线同步服务。
#[derive(Debug, Clone)]
pub struct RustupSnapshotOnlineSyncService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
    fetcher: ProxyFetcher,
}

impl RustupSnapshotOnlineSyncService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let fetcher = ProxyFetcher::new(db.clone(), config.clone(), storage.clone());
        Self {
            db,
            storage,
            config,
            fetcher,
        }
    }

    /// 拉取 manifest 并刷新快照元数据，返回落库后的快照。
    pub async fn sync_snapshot(
        &self,
        request: &RustupSnapshotSyncRequest,
        endpoints: &[EffectiveProxyEndpoint],
    ) -> Result<rustup_snapshot::Model, AppError> {
        let requested = normalize_version(&request.version)?;
        let mode = resolve_mode(request.mode)?;
        let identity = parse_identity(&requested)
            .unwrap_or_else(|| ManifestIdentity::Version(requested.clone()));
        let requested_manifest = manifest_path_for(&identity);
        let text = self
            .fetch_text(endpoints, &requested_manifest)
            .await
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::RustupManifestFetchFailed,
                    "rustup manifest 拉取失败",
                )
                .with_source(error)
            })?;
        let manifest = parse_manifest(&text, Some(&requested))?;
        let version = normalize_version(&manifest.version)?;
        let version_key = if identity.is_dated() {
            requested.clone()
        } else {
            normalize_identity(&version)
        };
        let stored_manifest = if identity.is_dated() {
            requested_manifest.clone()
        } else {
            manifest_path_for(&ManifestIdentity::Version(version.clone()))
        };
        let relative = self
            .save_manifest(&stored_manifest, text.as_bytes())
            .await?;
        self.cache_sidecar(endpoints, &requested_manifest).await?;
        if !identity.is_dated() && stored_manifest != requested_manifest {
            self.cache_sidecar(endpoints, &stored_manifest).await?;
        }
        let snapshot = self
            .persist_snapshot_metadata(
                &requested,
                &version,
                &version_key,
                identity.is_dated(),
                &manifest,
                &relative,
                mode,
            )
            .await?;
        if request.include_rustup {
            // update-root 与 dist 共用同一批上游：先按 dist 端点过滤 update 端点，
            // 保证自更新与首次引导两条链路走同一个代理仓库。
            let service = crate::update_root::RustupUpdateRootSyncService::new(
                self.db.clone(),
                self.config.clone(),
                self.storage.clone(),
            );
            let rustup_version = service
                .sync(
                    &request.host_triples,
                    &manifest_triples(&manifest),
                    endpoints,
                )
                .await?;
            tracing::debug!(
                snapshot_id = snapshot.id,
                rustup_version,
                "rustup update-root 预缓存完成"
            );
        }
        Ok(snapshot)
    }

    async fn fetch_text(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        manifest_path: &str,
    ) -> Result<String, AppError> {
        let root = endpoints
            .iter()
            .find_map(EffectiveProxyEndpoint::root)
            .unwrap_or_default();
        let upstream_path = rustup_dist_path(root, manifest_path);
        self.fetcher
            .fetch_text(
                endpoints,
                &upstream_path,
                self.config.proxy.cache.max_text_bytes as usize,
            )
            .await
    }

    async fn save_manifest(&self, path: &str, bytes: &[u8]) -> Result<String, AppError> {
        let relative = format!("{}/{}", DIST_CACHE_ROOT, dist_cache_path(path));
        let storage = self.storage.clone();
        let target = std::path::PathBuf::from(relative.clone());
        let payload = bytes.to_vec();
        tokio::task::spawn_blocking(move || {
            let mut reader = std::io::Cursor::new(payload);
            storage.save(&target, &mut reader)
        })
        .await
        .map_err(join_error)??;
        Ok(relative)
    }

    async fn cache_sidecar(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        manifest_path: &str,
    ) -> Result<(), AppError> {
        let sidecar = format!("{manifest_path}.sha256");
        let root = endpoints
            .iter()
            .find_map(EffectiveProxyEndpoint::root)
            .unwrap_or_default();
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::RustupManifest,
            RUSTUP_REPOSITORY_CODE,
            DIST_CACHE_ROOT,
            dist_cache_path(&sidecar),
            Some(RUSTUP_CONTENT_TYPE),
        )?
        .with_upstream_path(rustup_dist_path(root, &sidecar));
        match self.fetcher.fetch_object(&request, endpoints).await {
            Ok(_) => Ok(()),
            // 部分私有上游不提供 sidecar，缺失时按无校验信息处理。
            Err(error) if error.code() == ErrorCode::ProxyUpstreamNotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_snapshot_metadata(
        &self,
        requested: &str,
        version: &str,
        version_key: &str,
        dated: bool,
        manifest: &RustupManifest,
        manifest_relative: &str,
        mode: i32,
    ) -> Result<rustup_snapshot::Model, AppError> {
        let db = self.db.clone();
        let requested = requested.to_owned();
        let version = version.to_owned();
        let version_key = version_key.to_owned();
        let manifest = manifest.clone();
        let manifest_relative = manifest_relative.to_owned();
        db.transaction(move |txn| {
            Box::pin(async move {
                persist_in_transaction(
                    txn,
                    &requested,
                    &version,
                    &version_key,
                    dated,
                    &manifest,
                    &manifest_relative,
                    mode,
                )
                .await
            })
        })
        .await
        .map_err(map_txn_error)
    }
}

#[allow(clippy::too_many_arguments)]
async fn persist_in_transaction(
    txn: &DatabaseTransaction,
    requested: &str,
    version: &str,
    version_key: &str,
    dated: bool,
    manifest: &RustupManifest,
    manifest_relative: &str,
    mode: i32,
) -> Result<rustup_snapshot::Model, AppError> {
    let now = Utc::now().fixed_offset();
    let existing = find_by_version_key(txn, version_key, version, dated).await?;
    let total_bytes: i64 = manifest.files.iter().map(|file| file.size_bytes).sum();
    let (snapshot_id, is_new) = match existing {
        Some(row) => {
            let mut active = rustup_snapshot::ActiveModel {
                id: Set(row.id),
                requested_version: Set(Some(requested.to_owned())),
                version: Set(version.to_owned()),
                version_key: Set(Some(version_key.to_owned())),
                channel: Set(SNAPSHOT_CHANNEL_VERSION.to_owned()),
                release_date: Set(manifest.release_date.clone()),
                sync_mode: Set(mode),
                total_bytes: Set(total_bytes),
                manifest_path: Set(Some(manifest_relative.to_owned())),
                error_message: Set(None),
                updated_at: Set(now),
                ..Default::default()
            };
            if row.release_status.is_none() {
                active.release_status = Set(Some(RELEASE_STATUS_DISCOVERED));
            }
            active.update(txn).await.map_err(map_db_error)?;
            (row.id, false)
        }
        None => {
            let active = rustup_snapshot::ActiveModel {
                requested_version: Set(Some(requested.to_owned())),
                version: Set(version.to_owned()),
                version_key: Set(Some(version_key.to_owned())),
                channel: Set(SNAPSHOT_CHANNEL_VERSION.to_owned()),
                release_date: Set(manifest.release_date.clone()),
                sync_mode: Set(mode),
                status: Set(SNAPSHOT_STATUS_SUCCESS),
                release_status: Set(Some(RELEASE_STATUS_DISCOVERED)),
                total_files: Set(0),
                downloaded_files: Set(0),
                failed_files: Set(0),
                total_bytes: Set(total_bytes),
                downloaded_bytes: Set(0),
                manifest_path: Set(Some(manifest_relative.to_owned())),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            };
            match active.insert(txn).await {
                Ok(model) => (model.id, true),
                Err(error) if is_unique_violation(&error) => {
                    let row = find_by_version_key(txn, version_key, version, dated)
                        .await?
                        .ok_or_else(|| {
                            AppError::with_message(
                                ErrorCode::InternalError,
                                "rustup 快照并发写入冲突",
                            )
                        })?;
                    let update = rustup_snapshot::ActiveModel {
                        id: Set(row.id),
                        total_bytes: Set(total_bytes),
                        manifest_path: Set(Some(manifest_relative.to_owned())),
                        error_message: Set(None),
                        updated_at: Set(now),
                        ..Default::default()
                    };
                    update.update(txn).await.map_err(map_db_error)?;
                    (row.id, false)
                }
                Err(error) => return Err(map_db_error(error)),
            }
        }
    };
    let files_changed = insert_package_files(txn, snapshot_id, &manifest.files, now).await?;
    let matrix_changed =
        insert_matrix_entries(txn, snapshot_id, &manifest.matrix_entries, now).await?;
    if !is_new && (files_changed || matrix_changed) {
        let active = rustup_snapshot::ActiveModel {
            id: Set(snapshot_id),
            status: Set(SNAPSHOT_STATUS_PENDING),
            error_message: Set(Some(SNAPSHOT_STALE_MESSAGE.to_owned())),
            updated_at: Set(now),
            ..Default::default()
        };
        active.update(txn).await.map_err(map_db_error)?;
    }
    refresh_file_counters(txn, snapshot_id, now).await?;
    rustup_snapshot::Entity::find_by_id(snapshot_id)
        .one(txn)
        .await
        .map_err(map_db_error)?
        .ok_or_else(|| AppError::new(ErrorCode::RustupSnapshotNotFound))
}

async fn find_by_version_key<C>(
    db: &C,
    version_key: &str,
    version: &str,
    dated: bool,
) -> Result<Option<rustup_snapshot::Model>, AppError>
where
    C: ConnectionTrait,
{
    let by_key = rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::VersionKey.eq(version_key))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if by_key.is_some() || dated {
        return Ok(by_key);
    }
    rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::Version.eq(version))
        .one(db)
        .await
        .map_err(map_db_error)
}

async fn insert_package_files<C>(
    db: &C,
    snapshot_id: i64,
    files: &[RustupManifestFile],
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<bool, AppError>
where
    C: ConnectionTrait,
{
    let existing = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut by_url: Vec<(String, rustup_package_file::Model)> = Vec::new();
    for row in existing {
        if by_url.iter().all(|(url, _)| url != &row.upstream_url) {
            by_url.push((row.upstream_url.clone(), row));
        }
    }
    let mut current: Vec<String> = Vec::new();
    let mut changed = false;
    let mut pending: Vec<rustup_package_file::ActiveModel> = Vec::new();
    for file in files {
        if current.iter().any(|url| url == &file.upstream_url) {
            continue;
        }
        current.push(file.upstream_url.clone());
        let matched = by_url.iter().position(|(url, _)| url == &file.upstream_url);
        match matched {
            None => {
                let active = rustup_package_file::ActiveModel {
                    snapshot_id: Set(snapshot_id),
                    package_name: Set(file.package_name.clone()),
                    component_kind: Set(file.component_kind.clone()),
                    host_triple: Set(Some(file.host_triple.clone())),
                    target_triple: Set(Some(file.target_triple.clone())),
                    file_name: Set(file.file_name.clone()),
                    upstream_url: Set(file.upstream_url.clone()),
                    storage_path: Set(None),
                    sha256: Set(normalize_hash(file.sha256.as_deref())),
                    size_bytes: Set(file.size_bytes),
                    available: Set(file.available),
                    status: Set(PACKAGE_FILE_STATUS_PENDING),
                    retry_count: Set(0),
                    error_message: Set(None),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                pending.push(active);
                changed = true;
            }
            Some(index) => {
                if merge_package_file(db, &by_url[index].1, file, now).await? {
                    changed = true;
                }
            }
        }
    }
    // 新文件分块批量插入：一个 manifest 可含数百到数千个文件条目。
    for chunk in pending.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_package_file::Entity::insert_many(chunk.to_vec())
            .exec_without_returning(db)
            .await
            .map_err(map_db_error)?;
    }
    // 已下线文件同样合并成一条 UPDATE，避免逐行往返。
    let stale: Vec<i64> = by_url
        .iter()
        .filter(|(url, row)| row.available && !current.iter().any(|item| item == url))
        .map(|(_, row)| row.id)
        .collect();
    for chunk in stale.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_package_file::Entity::update_many()
            .col_expr(rustup_package_file::Column::Available, Expr::value(false))
            .col_expr(rustup_package_file::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_package_file::Column::Id.is_in(chunk.to_vec()))
            .exec(db)
            .await
            .map_err(map_db_error)?;
        changed = true;
    }
    Ok(changed)
}

async fn merge_package_file<C>(
    db: &C,
    existing: &rustup_package_file::Model,
    incoming: &RustupManifestFile,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<bool, AppError>
where
    C: ConnectionTrait,
{
    let incoming_sha = normalize_hash(incoming.sha256.as_deref());
    let existing_sha = normalize_hash(existing.sha256.as_deref());
    let size_known = incoming.size_bytes > 0;
    let content_changed =
        existing_sha != incoming_sha || (size_known && existing.size_bytes != incoming.size_bytes);
    let metadata_changed = existing.package_name != incoming.package_name
        || existing.component_kind != incoming.component_kind
        || existing.host_triple.as_deref() != Some(incoming.host_triple.as_str())
        || existing.target_triple.as_deref() != Some(incoming.target_triple.as_str())
        || existing.file_name != incoming.file_name
        || content_changed
        || existing.available != incoming.available;
    if !metadata_changed {
        return Ok(false);
    }
    let mut active = rustup_package_file::ActiveModel {
        id: Set(existing.id),
        package_name: Set(incoming.package_name.clone()),
        component_kind: Set(incoming.component_kind.clone()),
        host_triple: Set(Some(incoming.host_triple.clone())),
        target_triple: Set(Some(incoming.target_triple.clone())),
        file_name: Set(incoming.file_name.clone()),
        available: Set(incoming.available),
        updated_at: Set(now),
        ..Default::default()
    };
    if size_known {
        active.size_bytes = Set(incoming.size_bytes);
    }
    active.sha256 = Set(incoming_sha.clone());
    if content_changed {
        active.storage_path = Set(None);
        active.status = Set(PACKAGE_FILE_STATUS_PENDING);
        active.retry_count = Set(0);
        active.error_message = Set(None);
    }
    active.update(db).await.map_err(map_db_error)?;
    Ok(true)
}

async fn insert_matrix_entries<C>(
    db: &C,
    snapshot_id: i64,
    entries: &[RustupManifestMatrixEntry],
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<bool, AppError>
where
    C: ConnectionTrait,
{
    let existing = rustup_target_matrix::Entity::find()
        .filter(rustup_target_matrix::Column::SnapshotId.eq(snapshot_id))
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut changed = false;
    let mut current: Vec<String> = Vec::new();
    let mut pending: Vec<rustup_target_matrix::ActiveModel> = Vec::new();
    for entry in entries {
        let key = matrix_key(
            &entry.host_triple,
            &entry.target_triple,
            &entry.component_name,
        );
        if current.contains(&key) {
            continue;
        }
        current.push(key.clone());
        let matched = existing.iter().find(|row| {
            matrix_key(&row.host_triple, &row.target_triple, &row.component_name) == key
        });
        match matched {
            None => {
                let active = rustup_target_matrix::ActiveModel {
                    snapshot_id: Set(snapshot_id),
                    host_triple: Set(entry.host_triple.clone()),
                    target_triple: Set(entry.target_triple.clone()),
                    component_name: Set(entry.component_name.clone()),
                    component_kind: Set(entry.component_kind.clone()),
                    available: Set(entry.available),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                pending.push(active);
                changed = true;
            }
            Some(row) => {
                if row.available == entry.available && row.component_kind == entry.component_kind {
                    continue;
                }
                let active = rustup_target_matrix::ActiveModel {
                    id: Set(row.id),
                    component_kind: Set(entry.component_kind.clone()),
                    available: Set(entry.available),
                    updated_at: Set(now),
                    ..Default::default()
                };
                active.update(db).await.map_err(map_db_error)?;
                changed = true;
            }
        }
    }
    for chunk in pending.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_target_matrix::Entity::insert_many(chunk.to_vec())
            .exec_without_returning(db)
            .await
            .map_err(map_db_error)?;
    }
    let stale: Vec<i64> = existing
        .iter()
        .filter(|row| {
            row.available
                && !current.contains(&matrix_key(
                    &row.host_triple,
                    &row.target_triple,
                    &row.component_name,
                ))
        })
        .map(|row| row.id)
        .collect();
    for chunk in stale.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_target_matrix::Entity::update_many()
            .col_expr(rustup_target_matrix::Column::Available, Expr::value(false))
            .col_expr(rustup_target_matrix::Column::UpdatedAt, Expr::value(now))
            .filter(rustup_target_matrix::Column::Id.is_in(chunk.to_vec()))
            .exec(db)
            .await
            .map_err(map_db_error)?;
        changed = true;
    }
    Ok(changed)
}

async fn refresh_file_counters<C>(
    db: &C,
    snapshot_id: i64,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), AppError>
where
    C: ConnectionTrait,
{
    let backend = db.get_database_backend();
    let sql = format!(
        "SELECT COUNT(*) AS total_files, \
         CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total_bytes, \
         COALESCE(SUM(CASE WHEN status = {downloaded} THEN 1 ELSE 0 END), 0) AS downloaded_files, \
         CAST(COALESCE(SUM(CASE WHEN status = {downloaded} THEN size_bytes ELSE 0 END), 0) AS BIGINT) AS downloaded_bytes, \
         COALESCE(SUM(CASE WHEN status = {failed} THEN 1 ELSE 0 END), 0) AS failed_files \
         FROM rustup_package_file WHERE snapshot_id = {}",
        placeholder_of(backend, 1),
        downloaded = PACKAGE_FILE_STATUS_DOWNLOADED,
        failed = PACKAGE_FILE_STATUS_FAILED,
    );
    let statement = Statement::from_sql_and_values(backend, sql, vec![snapshot_id.into()]);
    let counters = SnapshotFileCounters::find_by_statement(statement)
        .one(db)
        .await
        .map_err(map_db_error)?
        .unwrap_or_default();
    let active = rustup_snapshot::ActiveModel {
        id: Set(snapshot_id),
        total_files: Set(counters.total_files.unwrap_or_default()),
        total_bytes: Set(counters.total_bytes.unwrap_or_default()),
        downloaded_files: Set(counters.downloaded_files.unwrap_or_default()),
        failed_files: Set(counters.failed_files.unwrap_or_default()),
        downloaded_bytes: Set(counters.downloaded_bytes.unwrap_or_default()),
        updated_at: Set(now),
        ..Default::default()
    };
    active.update(db).await.map_err(map_db_error)?;
    Ok(())
}

/// manifest 中出现的全部平台，用于 update-root 预缓存覆盖上游新增平台。
fn manifest_triples(manifest: &crate::manifest::RustupManifest) -> Vec<String> {
    let mut triples: Vec<String> = Vec::new();
    for file in &manifest.files {
        for triple in [&file.host_triple, &file.target_triple] {
            let value = triple.trim();
            if !value.is_empty() && !triples.iter().any(|item| item == value) {
                triples.push(value.to_owned());
            }
        }
    }
    triples
}

fn matrix_key(host: &str, target: &str, component: &str) -> String {
    format!("{host}\n{target}\n{component}")
}

/// 解析快照模式，缺省按 METADATA 处理。
pub fn resolve_mode(code: Option<i32>) -> Result<i32, AppError> {
    match code {
        None => Ok(SNAPSHOT_MODE_METADATA),
        Some(code @ 1..=3) => Ok(code),
        Some(_) => Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "rustup 快照模式不合法",
        )),
    }
}

/// 摘要归一化：空白转 None，其余 trim + 小写。
pub fn normalize_hash(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
}

fn is_unique_violation(error: &sea_orm::DbErr) -> bool {
    error.to_string().contains("duplicate key")
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "rustup 快照同步阻塞任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(err) => map_db_error(err),
        sea_orm::TransactionError::Transaction(err) => err,
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 快照元数据写入失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_triples_collects_unique_platforms() {
        let text = concat!(
            "[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n",
            "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n",
            "xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n",
            "xz_hash = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
            "xz_size = 1234\n"
        );
        let manifest =
            crate::manifest::parse_manifest(text, Some("stable")).expect("解析 manifest 失败");
        let triples = manifest_triples(&manifest);
        assert!(
            triples
                .iter()
                .any(|triple| triple == "x86_64-unknown-linux-gnu")
        );
        assert_eq!(
            triples
                .iter()
                .filter(|triple| *triple == "x86_64-unknown-linux-gnu")
                .count(),
            1
        );
    }

    #[test]
    fn resolve_mode_defaults_to_metadata() {
        assert_eq!(resolve_mode(None).unwrap(), SNAPSHOT_MODE_METADATA);
        assert_eq!(resolve_mode(Some(3)).unwrap(), SNAPSHOT_MODE_FULL);
        assert!(resolve_mode(Some(9)).is_err());
    }

    #[test]
    fn normalize_hash_trims_and_lowercases() {
        assert_eq!(normalize_hash(Some(" ABC ")), Some("abc".to_owned()));
        assert_eq!(normalize_hash(Some("   ")), None);
        assert_eq!(normalize_hash(None), None);
    }
}
