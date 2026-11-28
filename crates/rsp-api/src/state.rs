//! 应用共享状态。

use std::sync::Arc;

use rsp_config::Config;
use sea_orm::DatabaseConnection;

/// 全局共享状态，通过 axum::extract::State<Arc<AppState>> 注入。
#[derive(Debug)]
pub struct AppState {
    config: Arc<Config>,
    started_at: chrono::DateTime<chrono::Utc>,
    database: Option<DatabaseConnection>,
}

impl AppState {
    /// 由配置构造共享状态，不含数据库连接。
    ///
    /// 用于健康检查与单元测试；需要业务域的进程必须调用 AppState::with_database。
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: None,
        })
    }

    /// 由配置与数据库连接构造共享状态。
    pub fn with_database(config: Config, database: DatabaseConnection) -> Arc<Self> {
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
            database: Some(database),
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
}
