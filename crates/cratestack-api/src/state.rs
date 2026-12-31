//! 应用共享状态。

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use cratestack_cargo::{CargoIndexService, CargoProxyIndexProvider};
use cratestack_common::PageResult;
use cratestack_config::Config;
use cratestack_infra::{ExportCapacityGuard, LocalStorage};
use cratestack_platform::job::JobQueue;
use cratestack_platform::proxy::{ProxyHealthRegistry, ProxyPresetRegistry, ProxyRuntime};
use cratestack_platform::search::{SEARCH_CACHE_TTL, SearchCache};
use cratestack_platform::storage_usage::{SnapshotCache, StorageUsageCache};
use cratestack_platform::webhook::WebhookSubscriptionCache;
use sea_orm::DatabaseConnection;

/// sparse index 服务类型：本地版本优先，缺失时合并上游代理索引。
pub type CargoIndex = CargoIndexService<CargoProxyIndexProvider>;

/// 制品目录检索缓存类型。
pub type ArtifactSearchCache = SearchCache<PageResult<cratestack_platform::ArtifactView>>;
/// Cargo 检索缓存类型（本地检索与代理检索各持有一个实例）。
pub type CargoSearchCache = SearchCache<cratestack_cargo::search::CargoSearchResponse>;
/// Cargo 版本列表检索缓存类型。
pub type CrateVersionsSearchCache =
    SearchCache<PageResult<cratestack_cargo::search::CrateVersionView>>;
/// rustup 快照列表检索缓存类型。
pub type RustupSnapshotsSearchCache =
    SearchCache<PageResult<cratestack_rustup::snapshot_service::RustupSnapshotView>>;
/// rustup 包文件列表检索缓存类型。
pub type RustupPackageFilesSearchCache =
    SearchCache<cratestack_rustup::snapshot_service::RustupSnapshotFilesPageView>;
/// rustup 工具链矩阵检索缓存类型。
pub type RustupMatrixSearchCache =
    SearchCache<cratestack_rustup::snapshot_service::RustupMatrixView>;

/// 全局共享状态，通过 axum::extract::State<Arc<AppState>> 注入。
///
/// 全部字段都放在 `Inner` 里共享；上游预设注册表由 `ProxyRuntime` 统一持有，
/// 运行时替换预设对所有共享同一运行期的服务立即生效。
#[derive(Debug)]
pub struct AppState {
    inner: Arc<Inner>,
}

/// 状态中的全部共享字段。
#[derive(Debug)]
struct Inner {
    config: Arc<Config>,
    /// 代理运行期共享状态：预设注册表、并发限流、活跃路径、回源校验队列与 HTTP 客户端池。
    proxy_runtime: Arc<ProxyRuntime>,
    /// 管理端登录失败限流器，按客户端 IP 与用户名计数。
    admin_login_limiter: Arc<cratestack_platform::AdminLoginLimiter>,
    /// 无效 Cargo token 负缓存，避免重复断言无效凭据时反复查库。
    cargo_token_negative_cache: Arc<crate::cargo_auth::CargoTokenNegativeCache>,
    started_at: chrono::DateTime<chrono::Utc>,
    database: Option<DatabaseConnection>,
    storage: LocalStorage,
    cargo_index: Option<Arc<CargoIndex>>,
    /// Cargo publish 并发闸门，限制同时占用 DB 连接与阻塞线程池的发布请求数。
    cargo_publish_permits: Arc<Semaphore>,
    export_capacity: Arc<ExportCapacityGuard>,
    job_queue: Option<Arc<JobQueue>>,
    artifact_search_cache: Arc<ArtifactSearchCache>,
    cargo_search_cache: Arc<CargoSearchCache>,
    cargo_proxy_search_cache: Arc<CargoSearchCache>,
    crate_versions_search_cache: Arc<CrateVersionsSearchCache>,
    rustup_snapshots_search_cache: Arc<RustupSnapshotsSearchCache>,
    rustup_package_files_search_cache: Arc<RustupPackageFilesSearchCache>,
    rustup_matrix_search_cache: Arc<RustupMatrixSearchCache>,
    /// rustup 快照列表扫描 dist-cache 的节流门，跨请求共享。
    rustup_snapshot_import_gate: Arc<cratestack_rustup::RustupSnapshotImportGate>,
    metrics: Arc<crate::metrics::MetricsRegistry>,
    rustup_dirty_counters: Arc<cratestack_rustup::DirtyCounterTasks>,
    /// rustup 版本平台目录 manifest 缓存，平台接口与任务范围校验共享。
    rustup_version_platforms_cache: Arc<cratestack_rustup::RustupVersionPlatformsCache>,
    /// Webhook 启用订阅列表缓存，业务入队与投递循环共享同一份快照。
    webhook_subscriptions: Arc<WebhookSubscriptionCache>,
    /// 存储占用扫描结果缓存，避免每次轮询都全量遍历磁盘。
    storage_usage_cache: Arc<StorageUsageCache>,
    /// 低 IO 存储占用结果缓存，避免每次轮询都执行聚合 SQL 与 statvfs。
    storage_usage_fast_cache: Arc<StorageUsageCache>,
    /// 仪表盘去重存储字节缓存，与深度扫描各持一份快照。
    dashboard_storage_bytes_cache: Arc<SnapshotCache<i64>>,
    /// rustup dist 完整性索引，进程内共享一份，避免每次请求都重新扫描 dist 目录。
    rustup_integrity_resolver: Arc<cratestack_rustup::RustupManifestIntegrityResolver>,
    /// 代理端点健康状态注册表，进程内各代理链路共享。
    proxy_health: Arc<ProxyHealthRegistry>,
    /// 分片上传共享协调状态：清单写入锁与正在完成会话集合。
    chunk_upload_state: Arc<cratestack_cargo::ChunkUploadSharedState>,
    /// rustup 多卷上传共享完成集合。
    rustup_upload_state: Arc<cratestack_rustup::bundle::RustupUploadSharedState>,
    /// rustup 同步任务进程级下载并发信号量。
    rustup_download_limiter: Arc<cratestack_rustup::RustupDownloadLimiter>,
    /// 进程内共享的 SHA-256 记忆缓存，各摘要计算服务注入同一份以避免重复计算。
    sha256_memory: cratestack_platform::Sha256MemoryCache,
}

impl AppState {
    /// 由配置构造共享状态，不含数据库连接与任务队列。
    ///
    /// 用于健康检查与单元测试；需要业务域的进程必须调用 AppState::with_database。
    pub fn new(config: Config) -> Arc<Self> {
        Self::assemble(config, None)
    }

    /// 由配置与数据库连接构造共享状态。
    ///
    /// `job_queue.enabled` 为真时同时创建进程内任务队列；处理器由调用方通过
    /// [`AppState::job_queue`] 注册，未注册处理器的任务类型仍走直接 spawn。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Arc<Self> {
        Self::assemble(config, Some(database))
    }

    /// 唯一的构造入口：`database` 为 None 时不建索引服务与任务队列。
    fn assemble(config: Config, database: Option<DatabaseConnection>) -> Arc<Self> {
        let storage = storage_of(&config);
        let proxy_runtime = ProxyRuntime::from_config(&config);
        let proxy_health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        let cargo_index = database.as_ref().map(|database| {
            let provider =
                CargoProxyIndexProvider::new(database.clone(), config.clone(), storage.clone())
                    .with_health(Arc::clone(&proxy_health))
                    .with_runtime(Arc::clone(&proxy_runtime));
            Arc::new(
                CargoIndexService::new(database.clone(), provider)
                    .with_proxy_index_enabled(config.cargo.merge.proxy_index_enabled)
                    .with_proxy_index_local_first(
                        config.cargo.merge.proxy_index_local_first,
                        config.cargo.merge.proxy_index_local_wait_ms,
                    )
                    .with_release_age_filter(cratestack_cargo::ReleaseAgeFilter::from_config(
                        &config.cargo.governance,
                    )),
            )
        });
        let export_capacity = ExportCapacityGuard::from_config(&config);
        let search_max_entries = config.search.cache_max_entries;
        let usage_cache_ttl_ms = config.storage.usage_cache_ttl_ms;
        let storage_usage_cache = StorageUsageCache::with_ttl_millis(usage_cache_ttl_ms);
        let storage_usage_fast_cache = StorageUsageCache::with_ttl_millis(usage_cache_ttl_ms);
        let dashboard_storage_bytes_cache = SnapshotCache::with_ttl_millis(usage_cache_ttl_ms);
        let cargo_publish_permits = Arc::new(Semaphore::new(cargo_publish_permit_count(&config)));
        let rustup_integrity_resolver =
            Arc::new(cratestack_rustup::RustupManifestIntegrityResolver::new(
                storage
                    .root()
                    .join(cratestack_rustup::DIST_CACHE_ROOT)
                    .join("dist"),
            ));
        // 任务队列依赖数据库处理器注册，没有数据库时即使配置开启也不创建。
        let job_queue = if database.is_some() && config.job_queue.enabled {
            Some(JobQueue::new(&config.job_queue, database.clone()))
        } else {
            None
        };
        Arc::new(Self {
            inner: Arc::new(Inner {
                config: Arc::new(config),
                admin_login_limiter: Arc::new(cratestack_platform::AdminLoginLimiter::new()),
                cargo_token_negative_cache: Arc::new(
                    crate::cargo_auth::CargoTokenNegativeCache::new(),
                ),
                started_at: cratestack_common::time::now(),
                database,
                storage,
                cargo_index,
                cargo_publish_permits,
                export_capacity,
                job_queue,
                artifact_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                cargo_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                cargo_proxy_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                crate_versions_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                rustup_snapshots_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                rustup_package_files_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                rustup_matrix_search_cache: Arc::new(SearchCache::with_limits(
                    SEARCH_CACHE_TTL,
                    search_max_entries,
                )),
                rustup_snapshot_import_gate: Arc::new(
                    cratestack_rustup::RustupSnapshotImportGate::new(),
                ),
                metrics: Arc::new(crate::metrics::MetricsRegistry::new()),
                rustup_dirty_counters: Arc::new(cratestack_rustup::DirtyCounterTasks::new()),
                rustup_version_platforms_cache: Arc::new(
                    cratestack_rustup::RustupVersionPlatformsCache::new(),
                ),
                webhook_subscriptions: WebhookSubscriptionCache::new(),
                storage_usage_cache: Arc::new(storage_usage_cache),
                storage_usage_fast_cache: Arc::new(storage_usage_fast_cache),
                dashboard_storage_bytes_cache: Arc::new(dashboard_storage_bytes_cache),
                rustup_integrity_resolver,
                proxy_health,
                proxy_runtime,
                chunk_upload_state: Arc::new(cratestack_cargo::ChunkUploadSharedState::default()),
                rustup_upload_state: Arc::new(
                    cratestack_rustup::bundle::RustupUploadSharedState::default(),
                ),
                rustup_download_limiter: Arc::new(
                    cratestack_rustup::RustupDownloadLimiter::default(),
                ),
                sha256_memory: cratestack_platform::Sha256MemoryCache::new(),
            }),
        })
    }

    /// 只读配置。
    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    /// 管理端登录失败限流器。
    pub fn admin_login_limiter(&self) -> &Arc<cratestack_platform::AdminLoginLimiter> {
        &self.inner.admin_login_limiter
    }

    /// 无效 Cargo token 负缓存。
    pub(crate) fn cargo_token_negative_cache(
        &self,
    ) -> &Arc<crate::cargo_auth::CargoTokenNegativeCache> {
        &self.inner.cargo_token_negative_cache
    }

    /// 进程启动时间。
    pub fn started_at(&self) -> chrono::DateTime<chrono::Utc> {
        self.inner.started_at
    }

    /// 数据库连接池，未初始化时为 None。
    pub fn database(&self) -> Option<&DatabaseConnection> {
        self.inner.database.as_ref()
    }

    /// 取数据库连接池，未初始化时返回统一内部错误。
    pub fn require_database(&self) -> Result<&DatabaseConnection, cratestack_common::AppError> {
        self.inner.database.as_ref().ok_or_else(|| {
            cratestack_common::AppError::with_message(
                cratestack_common::ErrorCode::InternalError,
                "数据库连接未初始化",
            )
        })
    }

    /// 构造 rustup 同步任务服务，统一注入配置、数据库、存储、任务队列与脏标记集合。
    pub fn rustup_sync_task_service(
        &self,
    ) -> Result<cratestack_rustup::RustupSyncTaskService, cratestack_common::AppError> {
        let database = self.require_database()?.clone();
        Ok(cratestack_rustup::RustupSyncTaskService::new(
            database,
            self.config().clone(),
            self.storage().clone(),
        )
        .with_queue(self.job_queue().cloned())
        .with_dirty_tasks(Arc::clone(&self.inner.rustup_dirty_counters))
        .with_health(Arc::clone(self.proxy_health()))
        .with_version_platforms_cache(Arc::clone(&self.inner.rustup_version_platforms_cache))
        .with_runtime(Arc::clone(self.proxy_runtime()))
        .with_download_limiter(Arc::clone(&self.inner.rustup_download_limiter)))
    }

    /// 分片上传共享协调状态。
    pub fn chunk_upload_state(&self) -> &Arc<cratestack_cargo::ChunkUploadSharedState> {
        &self.inner.chunk_upload_state
    }

    /// rustup 多卷上传共享完成集合。
    pub fn rustup_upload_state(&self) -> &Arc<cratestack_rustup::bundle::RustupUploadSharedState> {
        &self.inner.rustup_upload_state
    }

    /// rustup 同步任务进程级下载信号量。
    pub fn rustup_download_limiter(&self) -> &Arc<cratestack_rustup::RustupDownloadLimiter> {
        &self.inner.rustup_download_limiter
    }

    /// 进程内共享的 SHA-256 记忆缓存。
    pub fn sha256_memory(&self) -> &cratestack_platform::Sha256MemoryCache {
        &self.inner.sha256_memory
    }

    /// 构造共享同一内存缓存的 SHA-256 摘要服务。
    pub fn sha256_cache(
        &self,
        database: &DatabaseConnection,
    ) -> cratestack_platform::Sha256MtimeCache {
        cratestack_platform::Sha256MtimeCache::new(database.clone(), &self.config().local_scan)
            .with_storage_root(self.storage().root())
            .with_memory_cache(self.inner.sha256_memory.clone())
    }

    /// rustup 同步任务的脏标记集合，供文件下载与统计刷新循环共享。
    ///
    /// 集合按应用实例隔离，同一进程内不同数据库（集成测试各自 schema）互不干扰。
    pub fn rustup_dirty_counters(&self) -> &Arc<cratestack_rustup::DirtyCounterTasks> {
        &self.inner.rustup_dirty_counters
    }

    /// rustup 版本平台目录 manifest 缓存。
    pub fn rustup_version_platforms_cache(
        &self,
    ) -> &Arc<cratestack_rustup::RustupVersionPlatformsCache> {
        &self.inner.rustup_version_platforms_cache
    }

    /// 本地文件存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.inner.storage
    }

    /// 重型导出容量保护器。
    pub fn export_capacity(&self) -> &Arc<ExportCapacityGuard> {
        &self.inner.export_capacity
    }

    /// 进程内任务队列，未启用时为 None。
    pub fn job_queue(&self) -> Option<&Arc<JobQueue>> {
        self.inner.job_queue.as_ref()
    }

    /// 制品目录检索缓存。
    pub fn artifact_search_cache(&self) -> &Arc<ArtifactSearchCache> {
        &self.inner.artifact_search_cache
    }

    /// Cargo 本地检索缓存。
    pub fn cargo_search_cache(&self) -> &Arc<CargoSearchCache> {
        &self.inner.cargo_search_cache
    }

    /// Cargo 代理检索缓存。
    pub fn cargo_proxy_search_cache(&self) -> &Arc<CargoSearchCache> {
        &self.inner.cargo_proxy_search_cache
    }

    /// Cargo 版本列表检索缓存。
    pub fn crate_versions_search_cache(&self) -> &Arc<CrateVersionsSearchCache> {
        &self.inner.crate_versions_search_cache
    }

    /// rustup 快照列表检索缓存。
    pub fn rustup_snapshots_search_cache(&self) -> &Arc<RustupSnapshotsSearchCache> {
        &self.inner.rustup_snapshots_search_cache
    }

    /// rustup 包文件列表检索缓存。
    pub fn rustup_package_files_search_cache(&self) -> &Arc<RustupPackageFilesSearchCache> {
        &self.inner.rustup_package_files_search_cache
    }

    /// rustup 工具链矩阵检索缓存。
    pub fn rustup_matrix_search_cache(&self) -> &Arc<RustupMatrixSearchCache> {
        &self.inner.rustup_matrix_search_cache
    }

    /// rustup 快照列表扫描节流门。
    pub fn rustup_snapshot_import_gate(&self) -> &Arc<cratestack_rustup::RustupSnapshotImportGate> {
        &self.inner.rustup_snapshot_import_gate
    }

    /// 全部检索缓存当前条目总数。
    pub fn search_cache_entries(&self) -> usize {
        [
            self.inner.artifact_search_cache.len(),
            self.inner.cargo_search_cache.len(),
            self.inner.cargo_proxy_search_cache.len(),
            self.inner.crate_versions_search_cache.len(),
            self.inner.rustup_snapshots_search_cache.len(),
            self.inner.rustup_package_files_search_cache.len(),
            self.inner.rustup_matrix_search_cache.len(),
        ]
        .into_iter()
        .sum()
    }

    /// 单个检索缓存的条目上限。
    pub fn search_cache_max_entries(&self) -> usize {
        self.inner.config.search.cache_max_entries
    }

    /// 运行指标注册表，供指标中间件、后台采样循环与指标接口共享。
    pub fn metrics(&self) -> &Arc<crate::metrics::MetricsRegistry> {
        &self.inner.metrics
    }

    /// Webhook 启用订阅列表缓存。
    pub fn webhook_subscriptions(&self) -> &Arc<WebhookSubscriptionCache> {
        &self.inner.webhook_subscriptions
    }

    /// 存储占用扫描结果缓存。
    pub fn storage_usage_cache(&self) -> &Arc<StorageUsageCache> {
        &self.inner.storage_usage_cache
    }

    /// 低 IO 存储占用结果缓存，与深度扫描缓存分开保存。
    pub fn storage_usage_fast_cache(&self) -> &Arc<StorageUsageCache> {
        &self.inner.storage_usage_fast_cache
    }

    /// 仪表盘去重存储字节缓存，有效期同 `[storage].usage_cache_ttl_ms`。
    pub fn dashboard_storage_bytes_cache(&self) -> &Arc<SnapshotCache<i64>> {
        &self.inner.dashboard_storage_bytes_cache
    }

    /// rustup dist 完整性索引，进程内共享一份，索引缓存按 TTL 复用。
    pub fn rustup_integrity_resolver(
        &self,
    ) -> &Arc<cratestack_rustup::RustupManifestIntegrityResolver> {
        &self.inner.rustup_integrity_resolver
    }

    /// 代理端点健康注册表。
    pub fn proxy_health(&self) -> &Arc<ProxyHealthRegistry> {
        &self.inner.proxy_health
    }

    /// 上游预设注册表（由代理运行期统一持有）。
    pub fn proxy_presets(&self) -> Arc<ProxyPresetRegistry> {
        self.inner.proxy_runtime.presets()
    }

    /// 代理运行期共享状态。
    pub fn proxy_runtime(&self) -> &Arc<ProxyRuntime> {
        &self.inner.proxy_runtime
    }

    /// 替换上游预设注册表，返回同一个共享状态。
    ///
    /// 进程启动时由 cratestack_api::install_proxy_presets 调用，把外部 TOML 预设注入
    /// 由 `ProxyRuntime` 统一持有的注册表，已构造的服务共享同一份预设。
    pub fn with_proxy_presets(self: Arc<Self>, presets: Arc<ProxyPresetRegistry>) -> Arc<Self> {
        self.inner.proxy_runtime.set_presets(presets);
        self
    }

    /// 尝试获取一个 Cargo publish 并发许可，已满时立即返回 None。
    ///
    /// 使用非阻塞获取，使超出阈值的请求直接返回 429，而不是在队列里等待
    /// 数据库连接超时后被计为 500。
    pub fn try_cargo_publish_permit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.inner.cargo_publish_permits)
            .try_acquire_owned()
            .ok()
    }

    /// Cargo sparse index 服务，未初始化时为 None。
    pub fn cargo_index(&self) -> Option<&Arc<CargoIndex>> {
        self.inner.cargo_index.as_ref()
    }

    /// 取 sparse index 服务，未初始化时返回统一内部错误。
    pub fn require_cargo_index(&self) -> Result<&Arc<CargoIndex>, cratestack_common::AppError> {
        self.inner.cargo_index.as_ref().ok_or_else(|| {
            cratestack_common::AppError::with_message(
                cratestack_common::ErrorCode::InternalError,
                "Cargo 索引服务未初始化",
            )
        })
    }
}

/// publish 并发许可数：约为数据库连接池的 60%，至少 1。
///
/// 留出 40% 连接给读请求与后台任务，避免批量发布打满连接池后
/// 索引与检索请求一起排队。
fn cargo_publish_permit_count(config: &Config) -> usize {
    let connections = usize::try_from(config.database.max_connections).unwrap_or(usize::MAX);
    std::cmp::max(1, connections.saturating_mul(3) / 5)
}

/// 依据配置构造本地存储句柄。
fn storage_of(config: &Config) -> LocalStorage {
    LocalStorage::new(config.storage.root.clone(), config.storage.fsync)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_permit_count_is_fraction_of_pool() {
        let mut config = Config::default();
        config.database.max_connections = 20;
        assert_eq!(cargo_publish_permit_count(&config), 12);
        config.database.max_connections = 1;
        assert_eq!(cargo_publish_permit_count(&config), 1);
    }

    #[test]
    fn publish_permits_drain_without_waiting() {
        let mut config = Config::default();
        config.database.max_connections = 3;
        let state = AppState::new(config);
        let first = state.try_cargo_publish_permit().expect("first permit");
        assert!(state.try_cargo_publish_permit().is_none());
        drop(first);
        assert!(state.try_cargo_publish_permit().is_some());
    }
}
