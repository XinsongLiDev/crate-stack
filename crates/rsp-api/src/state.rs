//! 应用共享状态。

use std::sync::Arc;

use rsp_cargo::{CargoIndexService, CargoProxyIndexProvider};
use rsp_config::Config;
use rsp_infra::{ExportCapacityGuard, LocalStorage};
use rsp_platform::job::JobQueue;
use rsp_platform::proxy::ProxyPresetRegistry;
use rsp_platform::search::{SEARCH_CACHE_TTL, SearchCache};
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
    export_capacity: Arc<ExportCapacityGuard>,
    job_queue: Option<Arc<JobQueue>>,
    proxy_presets: Arc<ProxyPresetRegistry>,
    search_cache: Arc<SearchCache>,
    metrics: Arc<crate::metrics::MetricsRegistry>,
    rustup_dirty_counters: Arc<rsp_rustup::DirtyCounterTasks>,
}

impl AppState {
    /// 由配置构造共享状态，不含数据库连接与任务队列。
    ///
    /// 用于健康检查与单元测试；需要业务域的进程必须调用 AppState::with_database。
    pub fn new(config: Config) -> Arc<Self> {
        let storage = storage_of(&config);
        let export_capacity = ExportCapacityGuard::from_config(&config);
        let search_max_entries = config.search.cache_max_entries;
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: None,
            storage,
            cargo_index: None,
            export_capacity,
            job_queue: None,
            proxy_presets: Arc::new(ProxyPresetRegistry::builtin()),
            search_cache: Arc::new(SearchCache::with_limits(
                SEARCH_CACHE_TTL,
                search_max_entries,
            )),
            metrics: Arc::new(crate::metrics::MetricsRegistry::new()),
            rustup_dirty_counters: Arc::new(rsp_rustup::DirtyCounterTasks::new()),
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
            export_capacity,
            job_queue,
            proxy_presets: Arc::new(ProxyPresetRegistry::builtin()),
            search_cache: Arc::new(SearchCache::with_limits(
                SEARCH_CACHE_TTL,
                search_max_entries,
            )),
            metrics: Arc::new(crate::metrics::MetricsRegistry::new()),
            rustup_dirty_counters: Arc::new(rsp_rustup::DirtyCounterTasks::new()),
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
            export_capacity: Arc::clone(&self.export_capacity),
            job_queue: self.job_queue.clone(),
            proxy_presets: presets,
            search_cache: Arc::clone(&self.search_cache),
            metrics: Arc::clone(&self.metrics),
            rustup_dirty_counters: Arc::clone(&self.rustup_dirty_counters),
        })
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

/// 依据配置构造本地存储句柄。
fn storage_of(config: &Config) -> LocalStorage {
    LocalStorage::new(config.storage.root.clone(), config.storage.fsync)
}
