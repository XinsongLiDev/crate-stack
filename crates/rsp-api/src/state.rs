//! 应用共享状态。

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use rsp_cargo::{CargoIndexService, CargoProxyIndexProvider};
use rsp_config::Config;
use rsp_infra::{ExportCapacityGuard, LocalStorage};
use rsp_platform::job::JobQueue;
use rsp_platform::proxy::ProxyPresetRegistry;
use rsp_platform::search::{SEARCH_CACHE_TTL, SearchCache};
use rsp_platform::storage_usage::StorageUsageCache;
use rsp_platform::webhook::WebhookSubscriptionCache;
use sea_orm::DatabaseConnection;

/// sparse index 服务类型：本地版本优先，缺失时合并上游代理索引。
pub type CargoIndex = CargoIndexService<CargoProxyIndexProvider>;

/// 全局共享状态，通过 axum::extract::State<Arc<AppState>> 注入。
#[derive(Debug)]
pub struct AppState {
    config: Arc<Config>,
    started_at: chrono::DateTime<chrono::Utc>,
    database: Option<DatabaseConnection>,
    storage: LocalStorage,
    cargo_index: Option<Arc<CargoIndex>>,
    /// Cargo publish 并发闸门，限制同时占用 DB 连接与阻塞线程池的发布请求数。
    cargo_publish_permits: Arc<Semaphore>,
    export_capacity: Arc<ExportCapacityGuard>,
    job_queue: Option<Arc<JobQueue>>,
    proxy_presets: Arc<ProxyPresetRegistry>,
    search_cache: Arc<SearchCache>,
    metrics: Arc<crate::metrics::MetricsRegistry>,
    rustup_dirty_counters: Arc<rsp_rustup::DirtyCounterTasks>,
    /// Webhook 启用订阅列表缓存，业务入队与投递循环共享同一份快照。
    webhook_subscriptions: Arc<WebhookSubscriptionCache>,
    /// 存储占用扫描结果缓存，避免每次轮询都全量遍历磁盘。
    storage_usage_cache: Arc<StorageUsageCache>,
}

impl AppState {
    /// 由配置构造共享状态，不含数据库连接与任务队列。
    ///
    /// 用于健康检查与单元测试；需要业务域的进程必须调用 AppState::with_database。
    pub fn new(config: Config) -> Arc<Self> {
        let storage = storage_of(&config);
        let export_capacity = ExportCapacityGuard::from_config(&config);
        let search_max_entries = config.search.cache_max_entries;
        let storage_usage_cache =
            StorageUsageCache::with_ttl_millis(config.storage.usage_cache_ttl_ms);
        let cargo_publish_permits = Arc::new(Semaphore::new(cargo_publish_permit_count(&config)));
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: None,
            storage,
            cargo_index: None,
            cargo_publish_permits,
            export_capacity,
            job_queue: None,
            proxy_presets: Arc::new(ProxyPresetRegistry::builtin()),
            search_cache: Arc::new(SearchCache::with_limits(
                SEARCH_CACHE_TTL,
                search_max_entries,
            )),
            metrics: Arc::new(crate::metrics::MetricsRegistry::new()),
            rustup_dirty_counters: Arc::new(rsp_rustup::DirtyCounterTasks::new()),
            webhook_subscriptions: WebhookSubscriptionCache::new(),
            storage_usage_cache: Arc::new(storage_usage_cache),
        })
    }

    /// 由配置与数据库连接构造共享状态。
    ///
    /// `job_queue.enabled` 为真时同时创建进程内任务队列；处理器由调用方通过
    /// [`AppState::job_queue`] 注册，未注册处理器的任务类型仍走直接 spawn。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Arc<Self> {
        let storage = storage_of(&config);
        let provider =
            CargoProxyIndexProvider::new(database.clone(), config.clone(), storage.clone());
        let cargo_index = Arc::new(
            CargoIndexService::new(database.clone(), provider)
                .with_proxy_index_enabled(config.cargo.merge.proxy_index_enabled)
                .with_release_age_filter(rsp_cargo::ReleaseAgeFilter::from_config(
                    &config.cargo.governance,
                )),
        );
        let export_capacity = ExportCapacityGuard::from_config(&config);
        let search_max_entries = config.search.cache_max_entries;
        let storage_usage_cache =
            StorageUsageCache::with_ttl_millis(config.storage.usage_cache_ttl_ms);
        let cargo_publish_permits = Arc::new(Semaphore::new(cargo_publish_permit_count(&config)));
        let job_queue = if config.job_queue.enabled {
            Some(JobQueue::new(&config.job_queue))
        } else {
            None
        };
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: Some(database),
            storage,
            cargo_index: Some(cargo_index),
            cargo_publish_permits,
            export_capacity,
            job_queue,
            proxy_presets: Arc::new(ProxyPresetRegistry::builtin()),
            search_cache: Arc::new(SearchCache::with_limits(
                SEARCH_CACHE_TTL,
                search_max_entries,
            )),
            metrics: Arc::new(crate::metrics::MetricsRegistry::new()),
            rustup_dirty_counters: Arc::new(rsp_rustup::DirtyCounterTasks::new()),
            webhook_subscriptions: WebhookSubscriptionCache::new(),
            storage_usage_cache: Arc::new(storage_usage_cache),
        })
    }

    /// 只读配置。
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// 进程启动时间。
    pub fn started_at(&self) -> chrono::DateTime<chrono::Utc> {
        self.started_at
    }

    /// 数据库连接池，未初始化时为 None。
    pub fn database(&self) -> Option<&DatabaseConnection> {
        self.database.as_ref()
    }

    /// 取数据库连接池，未初始化时返回统一内部错误。
    pub fn require_database(&self) -> Result<&DatabaseConnection, rsp_common::AppError> {
        self.database.as_ref().ok_or_else(|| {
            rsp_common::AppError::with_message(
                rsp_common::ErrorCode::InternalError,
                "数据库连接未初始化",
            )
        })
    }

    /// 构造 rustup 同步任务服务，统一注入配置、数据库、存储、任务队列与脏标记集合。
    pub fn rustup_sync_task_service(
        &self,
    ) -> Result<rsp_rustup::RustupSyncTaskService, rsp_common::AppError> {
        let database = self.require_database()?.clone();
        Ok(rsp_rustup::RustupSyncTaskService::new(
            database,
            self.config().clone(),
            self.storage().clone(),
        )
        .with_queue(self.job_queue().cloned())
        .with_dirty_tasks(Arc::clone(&self.rustup_dirty_counters)))
    }

    /// rustup 同步任务的脏标记集合，供文件下载与统计刷新循环共享。
    ///
    /// 集合按应用实例隔离，同一进程内不同数据库（集成测试各自 schema）互不干扰。
    pub fn rustup_dirty_counters(&self) -> &Arc<rsp_rustup::DirtyCounterTasks> {
        &self.rustup_dirty_counters
    }

    /// 本地文件存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    /// 重型导出容量保护器。
    pub fn export_capacity(&self) -> &Arc<ExportCapacityGuard> {
        &self.export_capacity
    }

    /// 进程内任务队列，未启用时为 None。
    pub fn job_queue(&self) -> Option<&Arc<JobQueue>> {
        self.job_queue.as_ref()
    }

    /// 检索结果缓存。
    pub fn search_cache(&self) -> &Arc<SearchCache> {
        &self.search_cache
    }

    /// 运行指标注册表，供指标中间件、后台采样循环与指标接口共享。
    pub fn metrics(&self) -> &Arc<crate::metrics::MetricsRegistry> {
        &self.metrics
    }

    /// Webhook 启用订阅列表缓存。
    pub fn webhook_subscriptions(&self) -> &Arc<WebhookSubscriptionCache> {
        &self.webhook_subscriptions
    }

    /// 存储占用扫描结果缓存。
    pub fn storage_usage_cache(&self) -> &Arc<StorageUsageCache> {
        &self.storage_usage_cache
    }

    /// 上游预设注册表。
    pub fn proxy_presets(&self) -> &Arc<ProxyPresetRegistry> {
        &self.proxy_presets
    }

    /// 替换上游预设注册表，返回新的共享状态。
    ///
    /// 进程启动时由 rsp_api::install_proxy_presets 调用，用于把外部 TOML 预设
    /// 注入到状态与进程级默认注册表。
    pub fn with_proxy_presets(self: Arc<Self>, presets: Arc<ProxyPresetRegistry>) -> Arc<Self> {
        Arc::new(Self {
            config: Arc::clone(&self.config),
            started_at: self.started_at,
            database: self.database.clone(),
            storage: self.storage.clone(),
            cargo_index: self.cargo_index.clone(),
            cargo_publish_permits: Arc::clone(&self.cargo_publish_permits),
            export_capacity: Arc::clone(&self.export_capacity),
            job_queue: self.job_queue.clone(),
            proxy_presets: presets,
            search_cache: Arc::clone(&self.search_cache),
            metrics: Arc::clone(&self.metrics),
            rustup_dirty_counters: Arc::clone(&self.rustup_dirty_counters),
            webhook_subscriptions: Arc::clone(&self.webhook_subscriptions),
            storage_usage_cache: Arc::clone(&self.storage_usage_cache),
        })
    }

    /// 尝试获取一个 Cargo publish 并发许可，已满时立即返回 None。
    ///
    /// 使用非阻塞获取，使超出阈值的请求直接返回 429，而不是在队列里等待
    /// 数据库连接超时后被计为 500。
    pub fn try_cargo_publish_permit(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.cargo_publish_permits)
            .try_acquire_owned()
            .ok()
    }

    /// Cargo sparse index 服务，未初始化时为 None。
    pub fn cargo_index(&self) -> Option<&Arc<CargoIndex>> {
        self.cargo_index.as_ref()
    }

    /// 取 sparse index 服务，未初始化时返回统一内部错误。
    pub fn require_cargo_index(&self) -> Result<&Arc<CargoIndex>, rsp_common::AppError> {
        self.cargo_index.as_ref().ok_or_else(|| {
            rsp_common::AppError::with_message(
                rsp_common::ErrorCode::InternalError,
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
    std::cmp::max(1, config.database.max_connections as usize * 3 / 5)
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
