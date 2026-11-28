//! 应用共享状态。

use std::sync::Arc;

use rsp_config::Config;

/// 全局共享状态，通过 `axum::extract::State<Arc<AppState>>` 注入。
#[derive(Debug)]
pub struct AppState {
    config: Arc<Config>,
    started_at: chrono::DateTime<chrono::Utc>,
}

impl AppState {
    /// 由配置构造共享状态。
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config: Arc::new(config),
            started_at: chrono::Utc::now(),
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
}
