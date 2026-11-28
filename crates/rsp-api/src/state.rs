//! 应用共享状态。

use std::sync::Arc;

use rsp_cargo::{CargoIndexService, CargoProxyIndexProvider};
use rsp_config::Config;
use rsp_infra::{ExportCapacityGuard, LocalStorage};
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
}

impl AppState {
    /// 由配置构造共享状态，不含数据库连接。
    ///
    /// 用于健康检查与单元测试；需要业务域的进程必须调用 AppState::with_database。
    pub fn new(config: Config) -> Arc<Self> {
        let storage = storage_of(&config);
        let export_capacity = ExportCapacityGuard::from_config(&config);
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: None,
            storage,
            cargo_index: None,
            export_capacity,
        })
    }

    /// 由配置与数据库连接构造共享状态。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Arc<Self> {
        let storage = storage_of(&config);
        let provider =
            CargoProxyIndexProvider::new(database.clone(), config.clone(), storage.clone());
        let cargo_index = Arc::new(CargoIndexService::new(database.clone(), provider));
        let export_capacity = ExportCapacityGuard::from_config(&config);
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: Some(database),
            storage,
            cargo_index: Some(cargo_index),
            export_capacity,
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

    /// 本地文件存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    /// 重型导出容量保护器。
    pub fn export_capacity(&self) -> &Arc<ExportCapacityGuard> {
        &self.export_capacity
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
