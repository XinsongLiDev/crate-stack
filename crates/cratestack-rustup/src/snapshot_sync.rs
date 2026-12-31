//! rustup 快照在线同步：拉取 manifest、落盘缓存并刷新快照元数据。
//!
//! 本模块实现 RustupSnapshotOnlineSyncService：
//!
//! - 按请求版本推导 manifest 路径，经代理拉取并解析；
//! - manifest 与 `.sha256` sidecar 落到 `rustup/dist-cache`；
//! - 在单事务内写入快照、包文件与目标矩阵，并按变化情况重置为待下载；
//! - 最后重算快照文件计数。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use cratestack_infra::db::{error::is_unique_violation, placeholder_of};
use cratestack_infra::entity::{rustup_package_file, rustup_snapshot, rustup_target_matrix};
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::transaction_write;
use cratestack_platform::proxy::{
    EffectiveProxyEndpoint, ProxyCacheNamespace, ProxyCacheRequest, ProxyFetcher,
    ProxyHealthRegistry, ProxyRuntime,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DatabaseTransaction,
    DbBackend, EntityTrait, FromQueryResult, QueryFilter, Set, Statement, Value,
};

use crate::digest::normalize_hash;
use crate::manifest::{
    DIST_MANIFEST_SCAN_DEPTH, RustupManifest, RustupManifestFile, RustupManifestMatrixEntry,
    collect_manifests, parse_manifest,
};
use crate::path::{
    DIST_CACHE_ROOT, DIST_DIRECTORY, ManifestIdentity, dist_cache_path, identity_from_path,
    manifest_identity_priority, manifest_path_for, normalize_identity, parse_identity,
};
use crate::proxy::RUSTUP_REPOSITORY_CODE;
use crate::registry::{
    PACKAGE_FILE_STATUS_DOWNLOADED, PACKAGE_FILE_STATUS_FAILED, RUSTUP_CONTENT_TYPE,
    SNAPSHOT_STATUS_SUCCESS,
};
use crate::version::{is_exact_version, normalize_version};
use cratestack_platform::proxy::support::rustup_dist_path;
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

/// 快照列表缓存失效后再次扫描 dist-cache 的最小间隔（毫秒）。
pub const RUSTUP_SNAPSHOT_IMPORT_INTERVAL_MS: u64 = 5_000;

/// 快照列表 cache miss 时扫描 dist-cache 的进程内节流门。
///
/// `list` 在缓存过期后会触发 `import_cached_snapshots`；多个并发请求或多个
/// 关键词/分页 key 同时 miss 时，只允许一个扫描执行，其余复用已导入数据库的结果。
#[derive(Debug, Default)]
pub struct RustupSnapshotImportGate {
    last_scan_ms: AtomicU64,
    scan_lock: tokio::sync::Mutex<()>,
}

impl RustupSnapshotImportGate {
    /// 构造空节流门。
    pub fn new() -> Self {
        Self::default()
    }

    fn is_due(&self, now_ms: u64, interval_ms: u64) -> bool {
        let last = self.last_scan_ms.load(Ordering::Acquire);
        now_ms.saturating_sub(last) >= interval_ms
    }
}

fn wall_clock_millis() -> u64 {
    u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0)
}

/// 节流执行 `import_cached_snapshots`：窗口内直接返回 0，窗口外串行扫描。
///
/// 扫描失败也推进时间窗，避免磁盘或数据库故障时每个请求都重复扫盘。
pub async fn import_cached_snapshots_throttled(
    db: &DatabaseConnection,
    storage: &LocalStorage,
    gate: &RustupSnapshotImportGate,
) -> Result<usize, AppError> {
    let now_ms = wall_clock_millis();
    if !gate.is_due(now_ms, RUSTUP_SNAPSHOT_IMPORT_INTERVAL_MS) {
        return Ok(0);
    }
    let _guard = gate.scan_lock.lock().await;
    let now_ms = wall_clock_millis();
    if !gate.is_due(now_ms, RUSTUP_SNAPSHOT_IMPORT_INTERVAL_MS) {
        return Ok(0);
    }
    gate.last_scan_ms.store(now_ms, Ordering::Release);
    import_cached_snapshots(db, storage).await
}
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
    health: Arc<ProxyHealthRegistry>,
    runtime: Arc<ProxyRuntime>,
}

impl RustupSnapshotOnlineSyncService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        let runtime = ProxyRuntime::from_config(&config);
        let fetcher = ProxyFetcher::with_runtime(
            db.clone(),
            config.clone(),
            storage.clone(),
            Arc::clone(&runtime),
        )
        .with_health(Arc::clone(&health));
        Self {
            db,
            storage,
            config,
            fetcher,
            health,
            runtime,
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.fetcher = self.fetcher.with_health(Arc::clone(&health));
        self.health = health;
        self
    }

    /// 注入共享的代理运行期状态。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.fetcher = ProxyFetcher::with_runtime(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
            Arc::clone(&runtime),
        )
        .with_health(Arc::clone(&self.health));
        self.runtime = runtime;
        self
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
                    ErrorCode::CargoExportDownloadFailed,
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
                &manifest,
                &relative,
                mode,
                None,
            )
            .await?;
        if request.include_rustup {
            // update-root 与 dist 共用同一批上游：先按 dist 端点过滤 update 端点，
            // 保证自更新与首次引导两条链路走同一个代理仓库。
            let service = crate::update_root::RustupUpdateRootSyncService::new(
                self.db.clone(),
                self.config.clone(),
                self.storage.clone(),
            )
            .with_health(Arc::clone(&self.health))
            .with_runtime(Arc::clone(&self.runtime));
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
                usize::try_from(self.config.proxy.cache.max_text_bytes).unwrap_or(usize::MAX),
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
            Err(error) if error.code() == ErrorCode::ArtifactFileNotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    // 请求与清单字段来自上游抓取结果，拆结构体会让调用点重复搬运同一组值。
    #[allow(clippy::too_many_arguments)]
    async fn persist_snapshot_metadata(
        &self,
        requested: &str,
        version: &str,
        version_key: &str,
        manifest: &RustupManifest,
        manifest_relative: &str,
        mode: i32,
        cached_files: Option<HashMap<String, (String, i64)>>,
    ) -> Result<rustup_snapshot::Model, AppError> {
        let db = self.db.clone();
        let requested = requested.to_owned();
        let version = version.to_owned();
        let version_key = version_key.to_owned();
        let manifest = manifest.clone();
        let manifest_relative = manifest_relative.to_owned();
        transaction_write(&db, move |txn| {
            Box::pin(async move {
                persist_in_transaction(
                    txn,
                    &requested,
                    &version,
                    &version_key,
                    &manifest,
                    &manifest_relative,
                    mode,
                    cached_files,
                )
                .await
            })
        })
        .await
        .map_err(map_txn_error)
    }
}

// 事务内持久化需要请求、版本与清单全部字段，保持与 persist_snapshot_metadata 对称。
#[allow(clippy::too_many_arguments)]
async fn persist_in_transaction(
    txn: &DatabaseTransaction,
    requested: &str,
    version: &str,
    version_key: &str,
    manifest: &RustupManifest,
    manifest_relative: &str,
    mode: i32,
    cached_files: Option<HashMap<String, (String, i64)>>,
) -> Result<rustup_snapshot::Model, AppError> {
    let now = cratestack_common::time::now().fixed_offset();
    let existing = find_by_version_key(txn, version_key).await?;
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
                // 同一版本的清单可以被不同任务重复同步；快照模式只能升不能降，
                // 避免 metadata 任务覆盖 FULL/SELECTED 快照的已选范围语义。
                sync_mode: Set(row.sync_mode.max(mode)),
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
                    let row = find_by_version_key(txn, version_key)
                        .await?
                        .ok_or_else(|| {
                            AppError::with_message(
                                ErrorCode::InternalError,
                                "rustup 快照并发写入冲突",
                            )
                        })?;
                    let update = rustup_snapshot::ActiveModel {
                        id: Set(row.id),
                        sync_mode: Set(row.sync_mode.max(mode)),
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
    if let Some(cached_files) = cached_files {
        mark_cached_package_files(txn, snapshot_id, &cached_files, now).await?;
    }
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
        .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))
}

async fn find_by_version_key<C>(
    db: &C,
    version_key: &str,
) -> Result<Option<rustup_snapshot::Model>, AppError>
where
    C: ConnectionTrait,
{
    rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::VersionKey.eq(version_key))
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
    let plan = plan_package_files(&existing, files);
    let mut changed = false;
    let mut pending: Vec<rustup_package_file::ActiveModel> = Vec::with_capacity(plan.inserts.len());
    for file in &plan.inserts {
        pending.push(rustup_package_file::ActiveModel {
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
        });
    }
    if !plan.inserts.is_empty() {
        changed = true;
    }
    let mut updates: Vec<PackageFileUpdate> = Vec::with_capacity(plan.updates.len());
    for (row, file) in &plan.updates {
        if let Some(update) = plan_package_file_update(row, file) {
            updates.push(update);
        }
    }
    if batch_merge_package_files(db, &updates, now).await? {
        changed = true;
    }
    // 新文件分块批量插入：一个 manifest 可含数百到数千个文件条目。
    for chunk in pending.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_package_file::Entity::insert_many(chunk.to_vec())
            .exec_without_returning(db)
            .await
            .map_err(map_db_error)?;
    }
    // 已下线文件同样合并成一条 UPDATE，避免逐行往返。
    for chunk in plan.stale.chunks(SNAPSHOT_ROW_CHUNK) {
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

/// 一次 manifest 合并相对既有快照的差异计划。
///
/// 规划阶段只做纯内存计算（`by_url`/`seen` 各一次遍历），写入阶段按内容是否变化
/// 分组后以 CASE 批量落库：去重与匹配都是 O(1) 哈希查找，整体复杂度 O(n + m)。
struct PackageFilePlan<'a> {
    /// 需要新增的文件，顺序与 manifest 中出现顺序一致。
    inserts: Vec<&'a RustupManifestFile>,
    /// 需要合并到既有行的文件。
    updates: Vec<(&'a rustup_package_file::Model, &'a RustupManifestFile)>,
    /// 需要标记为下线的既有行 id。
    stale: Vec<i64>,
}

fn plan_package_files<'a>(
    existing: &'a [rustup_package_file::Model],
    files: &'a [RustupManifestFile],
) -> PackageFilePlan<'a> {
    // 唯一索引 `uk_rustup_package_file_snapshot_url` 保证同一快照内 upstream_url 唯一，
    // 按 URL 一次建哈希索引即可。
    let mut by_url: HashMap<&str, &rustup_package_file::Model> =
        HashMap::with_capacity(existing.len());
    for row in existing {
        by_url.entry(row.upstream_url.as_str()).or_insert(row);
    }
    // 同一 upstream_url 可能被多个 target 共享（例如 rust-docs 的多平台条目都指向
    // 同一个 x86_64 文档包）。保留能由文件名校验出自身 target 的 canonical 条目，
    // 其余共享项仅作为别名，避免把 canonical 行记录成无关平台而选不中。
    let mut chosen: HashMap<&str, usize> = HashMap::with_capacity(files.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        seen.insert(file.upstream_url.as_str());
        match chosen.get(file.upstream_url.as_str()) {
            None => {
                chosen.insert(file.upstream_url.as_str(), index);
            }
            Some(&current) if !is_canonical_package_file(&files[current]) => {
                if is_canonical_package_file(file) {
                    chosen.insert(file.upstream_url.as_str(), index);
                }
            }
            Some(_) => {}
        }
    }
    let mut inserts: Vec<&RustupManifestFile> = Vec::new();
    let mut updates: Vec<(&rustup_package_file::Model, &RustupManifestFile)> =
        Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        if chosen.get(file.upstream_url.as_str()).copied() != Some(index) {
            continue;
        }
        match by_url.get(file.upstream_url.as_str()) {
            None => inserts.push(file),
            Some(row) => updates.push((row, file)),
        }
    }
    let stale: Vec<i64> = by_url
        .values()
        .filter(|row| row.available && !seen.contains(row.upstream_url.as_str()))
        .map(|row| row.id)
        .collect();
    PackageFilePlan {
        inserts,
        updates,
        stale,
    }
}

/// 判断 manifest 条目是否为文件名包含自身平台 triple 的 canonical 条目。
fn is_canonical_package_file(file: &RustupManifestFile) -> bool {
    let target = file.target_triple.trim();
    !target.is_empty() && target != "*" && file.file_name.contains(target)
}

struct PackageFileUpdate {
    id: i64,
    package_name: String,
    component_kind: String,
    host_triple: String,
    target_triple: String,
    file_name: String,
    available: bool,
    sha256: Option<String>,
    size_bytes: i64,
    content_changed: bool,
}

fn plan_package_file_update(
    existing: &rustup_package_file::Model,
    incoming: &RustupManifestFile,
) -> Option<PackageFileUpdate> {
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
        return None;
    }
    Some(PackageFileUpdate {
        id: existing.id,
        package_name: incoming.package_name.clone(),
        component_kind: incoming.component_kind.clone(),
        host_triple: incoming.host_triple.clone(),
        target_triple: incoming.target_triple.clone(),
        file_name: incoming.file_name.clone(),
        available: incoming.available,
        sha256: incoming_sha,
        size_bytes: if size_known {
            incoming.size_bytes
        } else {
            existing.size_bytes
        },
        content_changed,
    })
}

const PACKAGE_FILE_UPDATE_CHUNK: usize = 200;

fn bind_sql_value<T: Into<Value>>(
    values: &mut Vec<Value>,
    backend: DbBackend,
    index: &mut usize,
    value: T,
) -> String {
    *index += 1;
    values.push(value.into());
    placeholder_of(backend, *index)
}

fn case_clause<T, F>(
    values: &mut Vec<Value>,
    backend: DbBackend,
    index: &mut usize,
    column: &str,
    rows: &[&PackageFileUpdate],
    value_of: F,
) -> String
where
    T: Into<Value>,
    F: Fn(&PackageFileUpdate) -> T,
{
    let mut clause = format!("{column} = CASE id");
    for row in rows {
        let id_placeholder = bind_sql_value(values, backend, index, row.id);
        let value_placeholder = bind_sql_value(values, backend, index, value_of(row));
        clause.push_str(&format!(" WHEN {id_placeholder} THEN {value_placeholder}"));
    }
    clause.push_str(&format!(" ELSE {column} END"));
    clause
}

/// 分块以 CASE 批量合并已有包文件行；内容变化的行同时重置下载状态。
async fn batch_merge_package_files<C>(
    db: &C,
    updates: &[PackageFileUpdate],
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<bool, AppError>
where
    C: ConnectionTrait,
{
    if updates.is_empty() {
        return Ok(false);
    }
    let backend = db.get_database_backend();
    let reset: Vec<&PackageFileUpdate> = updates
        .iter()
        .filter(|update| update.content_changed)
        .collect();
    let preserve: Vec<&PackageFileUpdate> = updates
        .iter()
        .filter(|update| !update.content_changed)
        .collect();
    for (rows, clear_download_state) in [(&reset, true), (&preserve, false)] {
        for chunk in rows.chunks(PACKAGE_FILE_UPDATE_CHUNK) {
            let mut values: Vec<Value> = Vec::new();
            let mut index = 0usize;
            let mut assignments = vec![
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "package_name",
                    chunk,
                    |row| row.package_name.clone(),
                ),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "component_kind",
                    chunk,
                    |row| row.component_kind.clone(),
                ),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "host_triple",
                    chunk,
                    |row| row.host_triple.clone(),
                ),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "target_triple",
                    chunk,
                    |row| row.target_triple.clone(),
                ),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "file_name",
                    chunk,
                    |row| row.file_name.clone(),
                ),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "available",
                    chunk,
                    |row| row.available,
                ),
                case_clause(&mut values, backend, &mut index, "sha256", chunk, |row| {
                    row.sha256.clone()
                }),
                case_clause(
                    &mut values,
                    backend,
                    &mut index,
                    "size_bytes",
                    chunk,
                    |row| row.size_bytes,
                ),
            ];
            let now_placeholder = bind_sql_value(&mut values, backend, &mut index, now);
            assignments.push(format!("updated_at = {now_placeholder}"));
            if clear_download_state {
                let status_placeholder = bind_sql_value(
                    &mut values,
                    backend,
                    &mut index,
                    PACKAGE_FILE_STATUS_PENDING,
                );
                assignments.push("storage_path = NULL".to_owned());
                assignments.push(format!("status = {status_placeholder}"));
                assignments.push("retry_count = 0".to_owned());
                assignments.push("error_message = NULL".to_owned());
            }
            let mut sql = format!(
                "UPDATE rustup_package_file SET {} WHERE id IN (",
                assignments.join(", ")
            );
            for (position, row) in chunk.iter().enumerate() {
                if position > 0 {
                    sql.push(',');
                }
                let id_placeholder = bind_sql_value(&mut values, backend, &mut index, row.id);
                sql.push_str(&id_placeholder);
            }
            sql.push(')');
            db.execute_raw(Statement::from_sql_and_values(backend, sql, values))
                .await
                .map_err(map_db_error)?;
        }
    }
    Ok(true)
}

async fn mark_cached_package_files<C>(
    db: &C,
    snapshot_id: i64,
    cached_files: &HashMap<String, (String, i64)>,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), AppError>
where
    C: ConnectionTrait,
{
    if cached_files.is_empty() {
        return Ok(());
    }
    let rows = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .all(db)
        .await
        .map_err(map_db_error)?;
    // 同一缓存路径与大小可一次批量更新，避免逐文件一次往返。
    let mut groups: BTreeMap<(String, i64), Vec<i64>> = BTreeMap::new();
    for row in rows {
        let Some((storage_path, size_bytes)) = cached_files.get(&row.upstream_url) else {
            continue;
        };
        if row.selected
            && row.status == PACKAGE_FILE_STATUS_DOWNLOADED
            && row.storage_path.as_deref() == Some(storage_path.as_str())
            && row.size_bytes == *size_bytes
        {
            continue;
        }
        groups
            .entry((storage_path.clone(), *size_bytes))
            .or_default()
            .push(row.id);
    }
    for ((storage_path, size_bytes), ids) in groups {
        for chunk in ids.chunks(SNAPSHOT_ROW_CHUNK) {
            rustup_package_file::Entity::update_many()
                .col_expr(rustup_package_file::Column::Selected, Expr::value(true))
                .col_expr(
                    rustup_package_file::Column::Status,
                    Expr::value(PACKAGE_FILE_STATUS_DOWNLOADED),
                )
                .col_expr(
                    rustup_package_file::Column::StoragePath,
                    Expr::value(Some(storage_path.clone())),
                )
                .col_expr(
                    rustup_package_file::Column::SizeBytes,
                    Expr::value(size_bytes),
                )
                .col_expr(rustup_package_file::Column::RetryCount, Expr::value(0))
                .col_expr(
                    rustup_package_file::Column::ErrorMessage,
                    Expr::value(Option::<String>::None),
                )
                .col_expr(rustup_package_file::Column::UpdatedAt, Expr::value(now))
                .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                .filter(rustup_package_file::Column::Id.is_in(chunk.to_vec()))
                .exec(db)
                .await
                .map_err(map_db_error)?;
        }
    }
    Ok(())
}

struct CachedManifestCandidate {
    requested_version: String,
    version: String,
    version_key: String,
    manifest: RustupManifest,
    manifest_relative: String,
    cached_files: HashMap<String, (String, i64)>,
}

fn scan_cached_manifests(
    storage: &LocalStorage,
    existing_versions: &HashSet<String>,
) -> Result<Vec<CachedManifestCandidate>, AppError> {
    let root = storage.root();
    let dist_root = root.join(DIST_CACHE_ROOT).join(DIST_DIRECTORY);
    if !dist_root.is_dir() {
        return Ok(Vec::new());
    }
    let manifests = collect_manifests(&dist_root, DIST_MANIFEST_SCAN_DEPTH)?;
    // 同一解析版本可能同时存在精确版本、滚动与日期化 manifest；按优先级和路径稳定去重，
    // 避免一次扫描重复创建同一版本的快照。
    let mut candidates: BTreeMap<String, (u8, String, CachedManifestCandidate)> = BTreeMap::new();
    for path in manifests {
        let Some(relative_to_dist) =
            cratestack_infra::storage_relative_slash_path(&path, &dist_root)
        else {
            continue;
        };
        let Some(identity) = identity_from_path(&relative_to_dist) else {
            continue;
        };
        let requested_version = normalize_identity(&identity.to_string());
        let Some(manifest_relative) = cratestack_infra::storage_relative_slash_path(&path, &root)
        else {
            continue;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "读取本地缓存的 rustup manifest 失败");
                continue;
            }
        };
        let manifest = match parse_manifest(&text, Some(&requested_version)) {
            Ok(manifest) => manifest,
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "解析本地缓存的 rustup manifest 失败");
                continue;
            }
        };
        let Ok(version) = normalize_version(&manifest.version) else {
            continue;
        };
        let valid_identity = match &identity {
            ManifestIdentity::Version(identity_version) => version == *identity_version,
            ManifestIdentity::Channel(_) | ManifestIdentity::Dated { .. } => {
                is_exact_version(&version)
            }
        };
        if !valid_identity {
            continue;
        }
        let version_key = if identity.is_dated() {
            requested_version.clone()
        } else {
            normalize_identity(&version)
        };
        if existing_versions.contains(&version_key) || existing_versions.contains(&version) {
            continue;
        }
        let mut cached_files = HashMap::new();
        for file in &manifest.files {
            if !file.available {
                continue;
            }
            let relative = format!(
                "{}/{}",
                DIST_CACHE_ROOT,
                dist_cache_path(&file.upstream_url)
            );
            let Ok(metadata) = std::fs::metadata(root.join(&relative)) else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            if file.size_bytes > 0 && i64::try_from(metadata.len()).ok() != Some(file.size_bytes) {
                continue;
            }
            let actual_size = i64::try_from(metadata.len()).unwrap_or(0);
            cached_files.insert(file.upstream_url.clone(), (relative, actual_size));
        }
        let priority = manifest_identity_priority(Some(&identity));
        let replace = match candidates.get(&version) {
            Some((current_priority, current_relative, _)) => {
                priority < *current_priority
                    || (priority == *current_priority && manifest_relative < *current_relative)
            }
            None => true,
        };
        if !replace {
            continue;
        }
        let candidate = CachedManifestCandidate {
            requested_version,
            version,
            version_key,
            manifest,
            manifest_relative,
            cached_files,
        };
        candidates.insert(
            candidate.version.clone(),
            (priority, candidate.manifest_relative.clone(), candidate),
        );
    }
    Ok(candidates
        .into_values()
        .map(|(_, _, candidate)| candidate)
        .collect())
}

/// 把本地缓存的 manifest（精确版本、滚动 channel 与日期化 channel）导入为可选快照，
/// 并把已缓存的包文件标为已下载。
///
/// 只处理没有既有快照记录的版本，已有快照仍由同步任务维护选择范围。
pub async fn import_cached_snapshots(
    db: &DatabaseConnection,
    storage: &LocalStorage,
) -> Result<usize, AppError> {
    let rows = rustup_snapshot::Entity::find()
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut existing_versions = HashSet::new();
    for row in rows {
        if let Some(key) = row.version_key {
            existing_versions.insert(key);
        }
        existing_versions.insert(normalize_identity(&row.version));
        existing_versions.insert(row.version);
    }
    let storage_for_scan = storage.clone();
    let candidates = tokio::task::spawn_blocking(move || {
        scan_cached_manifests(&storage_for_scan, &existing_versions)
    })
    .await
    .map_err(join_error)??;
    let mut imported = 0;
    for candidate in candidates {
        let created = transaction_write(db, move |txn| {
            Box::pin(async move {
                if find_by_version_key(txn, &candidate.version_key)
                    .await?
                    .is_some()
                {
                    return Ok(false);
                }
                persist_in_transaction(
                    txn,
                    &candidate.requested_version,
                    &candidate.version,
                    &candidate.version_key,
                    &candidate.manifest,
                    &candidate.manifest_relative,
                    SNAPSHOT_MODE_SELECTED,
                    Some(candidate.cached_files),
                )
                .await?;
                Ok(true)
            })
        })
        .await
        .map_err(map_txn_error)?;
        if created {
            imported += 1;
        }
    }
    Ok(imported)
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
    let plan = plan_matrix_entries(&existing, entries);
    let mut changed = !plan.inserts.is_empty();
    let mut pending: Vec<rustup_target_matrix::ActiveModel> =
        Vec::with_capacity(plan.inserts.len());
    for entry in &plan.inserts {
        pending.push(rustup_target_matrix::ActiveModel {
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
    for (row, entry) in &plan.updates {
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
    for chunk in pending.chunks(SNAPSHOT_ROW_CHUNK) {
        rustup_target_matrix::Entity::insert_many(chunk.to_vec())
            .exec_without_returning(db)
            .await
            .map_err(map_db_error)?;
    }
    for chunk in plan.stale.chunks(SNAPSHOT_ROW_CHUNK) {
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

/// 一次 manifest 合并相对既有目标矩阵的差异计划，判定与 `PackageFilePlan` 同构。
struct MatrixPlan<'a> {
    /// 需要新增的条目，顺序与 manifest 中出现顺序一致。
    inserts: Vec<&'a RustupManifestMatrixEntry>,
    /// 内容有变化、需要原地更新的条目。
    updates: Vec<(
        &'a rustup_target_matrix::Model,
        &'a RustupManifestMatrixEntry,
    )>,
    /// 需要标记为下线的既有行 id。
    stale: Vec<i64>,
}

fn plan_matrix_entries<'a>(
    existing: &'a [rustup_target_matrix::Model],
    entries: &'a [RustupManifestMatrixEntry],
) -> MatrixPlan<'a> {
    // 唯一索引 `uk_rustup_target_matrix_snapshot_host_target_component` 保证
    // 同一 (snapshot, host, target, component) 唯一，按字符串键一次建哈希索引避免 O(n²)。
    let mut by_key: HashMap<String, &rustup_target_matrix::Model> =
        HashMap::with_capacity(existing.len());
    for row in existing {
        by_key
            .entry(matrix_key(
                &row.host_triple,
                &row.target_triple,
                &row.component_name,
            ))
            .or_insert(row);
    }
    // 保序去重：`seen` 判重，`inserts`/`updates` 保持 manifest 中的原始顺序。
    let mut seen: HashSet<String> = HashSet::with_capacity(entries.len());
    let mut inserts: Vec<&RustupManifestMatrixEntry> = Vec::new();
    let mut updates: Vec<(&rustup_target_matrix::Model, &RustupManifestMatrixEntry)> = Vec::new();
    for entry in entries {
        let key = matrix_key(
            &entry.host_triple,
            &entry.target_triple,
            &entry.component_name,
        );
        if seen.contains(&key) {
            continue;
        }
        match by_key.get(&key) {
            None => inserts.push(entry),
            Some(row) => {
                // 内容未变化时不进入更新队列，避免无意义的 UPDATE 往返。
                if row.available != entry.available || row.component_kind != entry.component_kind {
                    updates.push((row, entry));
                }
            }
        }
        seen.insert(key);
    }
    let stale: Vec<i64> = existing
        .iter()
        .filter(|row| {
            row.available
                && !seen.contains(&matrix_key(
                    &row.host_triple,
                    &row.target_triple,
                    &row.component_name,
                ))
        })
        .map(|row| row.id)
        .collect();
    MatrixPlan {
        inserts,
        updates,
        stale,
    }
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
    let has_selected = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::Available.eq(true))
        .filter(rustup_package_file::Column::Selected.eq(true))
        .one(db)
        .await
        .map_err(map_db_error)?
        .is_some();
    let scope_filter = if has_selected {
        format!(" AND selected = {}", placeholder_of(backend, 3))
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT COUNT(*) AS total_files, \
         CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total_bytes, \
         COALESCE(SUM(CASE WHEN status = {downloaded} THEN 1 ELSE 0 END), 0) AS downloaded_files, \
         CAST(COALESCE(SUM(CASE WHEN status = {downloaded} THEN size_bytes ELSE 0 END), 0) AS BIGINT) AS downloaded_bytes, \
         COALESCE(SUM(CASE WHEN status = {failed} THEN 1 ELSE 0 END), 0) AS failed_files \
         FROM rustup_package_file WHERE snapshot_id = {} AND available = {}{}",
        placeholder_of(backend, 1),
        placeholder_of(backend, 2),
        scope_filter,
        downloaded = PACKAGE_FILE_STATUS_DOWNLOADED,
        failed = PACKAGE_FILE_STATUS_FAILED,
    );
    let mut values = vec![snapshot_id.into(), true.into()];
    if has_selected {
        values.push(true.into());
    }
    let statement = Statement::from_sql_and_values(backend, sql, values);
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
    // 保序去重：`seen` 判重，返回顺序仍是 manifest 中首次出现的顺序。
    let mut seen: HashSet<&str> = HashSet::new();
    let mut triples: Vec<String> = Vec::new();
    for file in &manifest.files {
        for triple in [&file.host_triple, &file.target_triple] {
            let value = triple.trim();
            if !value.is_empty() && seen.insert(value) {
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
    use crate::manifest::{KIND_COMPONENT, KIND_PACKAGE};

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

    fn sample_file(url: &str, available: bool) -> RustupManifestFile {
        RustupManifestFile {
            package_name: "rust".to_owned(),
            component_kind: KIND_PACKAGE.to_owned(),
            host_triple: "x86_64-unknown-linux-gnu".to_owned(),
            target_triple: "x86_64-unknown-linux-gnu".to_owned(),
            file_name: url.rsplit('/').next().unwrap_or_default().to_owned(),
            upstream_url: url.to_owned(),
            sha256: Some(
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            ),
            size_bytes: 1024,
            available,
        }
    }

    fn sample_row(id: i64, url: &str, available: bool) -> rustup_package_file::Model {
        rustup_package_file::Model {
            id,
            snapshot_id: 7,
            package_name: "rust".to_owned(),
            component_kind: KIND_PACKAGE.to_owned(),
            host_triple: Some("x86_64-unknown-linux-gnu".to_owned()),
            target_triple: Some("x86_64-unknown-linux-gnu".to_owned()),
            file_name: "rustc.tar.gz".to_owned(),
            upstream_url: url.to_owned(),
            storage_path: None,
            sha256: None,
            size_bytes: 0,
            available,
            selected: false,
            status: PACKAGE_FILE_STATUS_PENDING,
            retry_count: 0,
            error_message: None,
            created_at: cratestack_common::time::now().fixed_offset(),
            updated_at: cratestack_common::time::now().fixed_offset(),
        }
    }

    #[test]
    fn plan_package_files_keeps_first_occurrence_order() {
        let existing = vec![sample_row(
            1,
            "https://static.rust-lang.org/dist/b.tar.gz",
            true,
        )];
        let files = vec![
            sample_file("https://static.rust-lang.org/dist/a.tar.gz", true),
            sample_file("https://static.rust-lang.org/dist/b.tar.gz", true),
            sample_file("https://static.rust-lang.org/dist/a.tar.gz", false),
        ];
        let plan = plan_package_files(&existing, &files);
        // 保序去重：同 URL 只保留首次出现；重复项不会覆盖首次出现的 available 值。
        assert_eq!(
            plan.inserts
                .iter()
                .map(|file| file.upstream_url.as_str())
                .collect::<Vec<_>>(),
            vec!["https://static.rust-lang.org/dist/a.tar.gz"]
        );
        assert!(plan.inserts[0].available);
        assert_eq!(plan.updates.len(), 1);
        assert_eq!(plan.updates[0].0.id, 1);
        // 下游没有任何已下线文件：b.tar.gz 仍在新 manifest 中。
        assert!(plan.stale.is_empty());
    }

    #[test]
    fn plan_package_files_prefers_canonical_shared_url_entry() {
        let mut alias = sample_file(
            "https://static.rust-lang.org/dist/rust-docs-1.99.0-x86_64-unknown-linux-gnu.tar.xz",
            true,
        );
        alias.package_name = "rust-docs".to_owned();
        alias.target_triple = "armv7-unknown-linux-gnueabihf".to_owned();
        let mut canonical = alias.clone();
        canonical.target_triple = "x86_64-unknown-linux-gnu".to_owned();
        let files = vec![alias, canonical];
        let plan = plan_package_files(&[], &files);
        assert_eq!(plan.inserts.len(), 1);
        assert_eq!(plan.inserts[0].target_triple, "x86_64-unknown-linux-gnu");
    }

    #[test]
    fn plan_package_files_marks_missing_rows_stale() {
        let existing = vec![
            sample_row(1, "https://static.rust-lang.org/dist/a.tar.gz", true),
            sample_row(2, "https://static.rust-lang.org/dist/gone.tar.gz", true),
            sample_row(3, "https://static.rust-lang.org/dist/old.tar.gz", false),
        ];
        let files = vec![sample_file(
            "https://static.rust-lang.org/dist/a.tar.gz",
            true,
        )];
        let plan = plan_package_files(&existing, &files);
        assert!(plan.inserts.is_empty());
        assert_eq!(plan.updates.len(), 1);
        // 已下线的行不重复下线；丢失的可用行才需要更新。
        assert_eq!(plan.stale, vec![2]);
    }

    #[test]
    fn plan_package_file_update_tracks_content_changes() {
        let existing = sample_row(1, "https://static.rust-lang.org/dist/a.tar.gz", true);
        let incoming = sample_file("https://static.rust-lang.org/dist/a.tar.gz", true);
        let update = plan_package_file_update(&existing, &incoming).expect("metadata changed");
        assert!(update.content_changed);
        assert_eq!(update.id, 1);
        assert_eq!(update.size_bytes, 1024);
        assert!(update.sha256.is_some());

        let mut unchanged = incoming.clone();
        unchanged.sha256 = None;
        unchanged.size_bytes = 0;
        unchanged.file_name = existing.file_name.clone();
        assert!(plan_package_file_update(&existing, &unchanged).is_none());
    }

    fn sample_entry(component: &str, available: bool) -> RustupManifestMatrixEntry {
        RustupManifestMatrixEntry {
            host_triple: "x86_64-unknown-linux-gnu".to_owned(),
            target_triple: "aarch64-unknown-linux-gnu".to_owned(),
            component_name: component.to_owned(),
            component_kind: KIND_COMPONENT.to_owned(),
            available,
        }
    }

    fn sample_matrix_row(id: i64, component: &str, available: bool) -> rustup_target_matrix::Model {
        rustup_target_matrix::Model {
            id,
            snapshot_id: 7,
            host_triple: "x86_64-unknown-linux-gnu".to_owned(),
            target_triple: "aarch64-unknown-linux-gnu".to_owned(),
            component_name: component.to_owned(),
            component_kind: KIND_COMPONENT.to_owned(),
            available,
            created_at: cratestack_common::time::now().fixed_offset(),
            updated_at: cratestack_common::time::now().fixed_offset(),
        }
    }

    #[test]
    fn plan_matrix_entries_dedups_and_skips_unchanged_rows() {
        let existing = vec![
            sample_matrix_row(1, "rustc", true),
            sample_matrix_row(2, "gone", true),
        ];
        let entries = vec![
            sample_entry("rustc", true),
            sample_entry("cargo", true),
            sample_entry("cargo", false),
        ];
        let plan = plan_matrix_entries(&existing, &entries);
        assert_eq!(
            plan.inserts
                .iter()
                .map(|entry| entry.component_name.as_str())
                .collect::<Vec<_>>(),
            vec!["cargo"]
        );
        // rustc 内容未变，不产生 UPDATE。
        assert!(plan.updates.is_empty());
        assert_eq!(plan.stale, vec![2]);
    }

    #[test]
    fn plan_matrix_entries_updates_changed_rows() {
        let existing = vec![sample_matrix_row(1, "rustc", true)];
        let entries = vec![sample_entry("rustc", false)];
        let plan = plan_matrix_entries(&existing, &entries);
        assert!(plan.inserts.is_empty());
        assert_eq!(plan.updates.len(), 1);
        assert_eq!(plan.updates[0].0.id, 1);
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

    const SCAN_MANIFEST: &str = concat!(
        "[pkg.rust]\nversion = \"1.88.0\"\ndate = \"2025-04-17\"\n",
        "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n",
        "xz_url = \"https://static.rust-lang.org/dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz\"\n",
        "xz_hash = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
        "xz_size = 5\n",
        "[pkg.rust-src]\nversion = \"1.88.0\"\n",
        "[pkg.rust-src.target.\"*\"]\navailable = true\n",
        "xz_url = \"https://static.rust-lang.org/dist/2025-04-17/rust-src-1.88.0.tar.xz\"\n",
        "xz_hash = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n",
        "xz_size = 7\n"
    );
    const SCAN_RUST_SRC_URL: &str =
        "https://static.rust-lang.org/dist/2025-04-17/rust-src-1.88.0.tar.xz";

    fn scan_storage() -> (std::path::PathBuf, LocalStorage) {
        let root =
            std::env::temp_dir().join(format!("cratestack-rustup-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let storage = LocalStorage::new(&root, false);
        (root, storage)
    }

    fn write_scan_manifest(root: &std::path::Path, manifest_relative: &str, cache_package: bool) {
        let dist_root = root.join(DIST_CACHE_ROOT).join(DIST_DIRECTORY);
        let manifest_path = dist_root.join(manifest_relative);
        std::fs::create_dir_all(manifest_path.parent().unwrap()).unwrap();
        std::fs::write(&manifest_path, SCAN_MANIFEST).unwrap();
        if cache_package {
            let package_path = root
                .join(DIST_CACHE_ROOT)
                .join(dist_cache_path(SCAN_RUST_SRC_URL));
            std::fs::create_dir_all(package_path.parent().unwrap()).unwrap();
            std::fs::write(&package_path, b"rustsrc").unwrap();
        }
    }

    #[test]
    fn scan_cached_manifests_supports_channel_dated_and_exact_paths() {
        for (manifest_relative, expected_requested, expected_key) in [
            ("channel-rust-stable.toml", "stable", "1.88.0"),
            (
                "2025-04-17/channel-rust-stable.toml",
                "stable-2025-04-17",
                "stable-2025-04-17",
            ),
            ("channel-rust-1.88.0.toml", "1.88.0", "1.88.0"),
        ] {
            let (root, storage) = scan_storage();
            write_scan_manifest(&root, manifest_relative, true);
            let candidates =
                scan_cached_manifests(&storage, &HashSet::new()).expect("扫描 manifest");
            assert_eq!(candidates.len(), 1, "{manifest_relative}");
            let candidate = &candidates[0];
            assert_eq!(candidate.requested_version, expected_requested);
            assert_eq!(candidate.version, "1.88.0");
            assert_eq!(candidate.version_key, expected_key);
            assert_eq!(candidate.cached_files.len(), 1);
            assert!(candidate.cached_files.contains_key(SCAN_RUST_SRC_URL));
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn scan_cached_manifests_returns_manifest_only_candidate() {
        let (root, storage) = scan_storage();
        write_scan_manifest(&root, "channel-rust-stable.toml", false);
        let candidates = scan_cached_manifests(&storage, &HashSet::new()).expect("扫描 manifest");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].requested_version, "stable");
        assert_eq!(candidates[0].version, "1.88.0");
        assert!(candidates[0].cached_files.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_cached_manifests_prefers_exact_manifest_over_channel() {
        let (root, storage) = scan_storage();
        for relative in [
            "channel-rust-stable.toml",
            "channel-rust-1.88.0.toml",
            "2025-04-17/channel-rust-stable.toml",
        ] {
            write_scan_manifest(&root, relative, true);
        }
        let candidates = scan_cached_manifests(&storage, &HashSet::new()).expect("扫描 manifest");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].requested_version, "1.88.0");
        assert_eq!(candidates[0].version_key, "1.88.0");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_cached_manifests_prefers_channel_over_dated() {
        let (root, storage) = scan_storage();
        for relative in [
            "channel-rust-stable.toml",
            "2025-04-17/channel-rust-stable.toml",
        ] {
            write_scan_manifest(&root, relative, true);
        }
        let candidates = scan_cached_manifests(&storage, &HashSet::new()).expect("扫描 manifest");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].requested_version, "stable");
        assert_eq!(candidates[0].version_key, "1.88.0");
        assert_eq!(
            candidates[0].manifest_relative,
            format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-stable.toml")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_cached_manifests_skips_existing_version() {
        let (root, storage) = scan_storage();
        write_scan_manifest(&root, "channel-rust-stable.toml", true);
        let existing = HashSet::from(["1.88.0".to_owned()]);
        let candidates = scan_cached_manifests(&storage, &existing).expect("扫描 manifest");
        assert!(candidates.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_gate_respects_scan_interval() {
        let gate = RustupSnapshotImportGate::new();
        assert!(gate.is_due(10_000, 5_000));
        gate.last_scan_ms.store(10_000, Ordering::Release);
        assert!(!gate.is_due(14_999, 5_000));
        assert!(gate.is_due(15_000, 5_000));
    }
}
