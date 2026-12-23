//! 后台任务集合：统一持有取消令牌与任务句柄，供进程退出时优雅收尾。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{
    spawn_chunk_upload_cleanup, spawn_environment_warm_up, spawn_export_retention_cleanup,
    spawn_import_staging_cleanup, spawn_local_scan_scheduler, spawn_metrics_sampler,
    spawn_proxy_cache_cleanup, spawn_rustup_multivolume_cleanup, spawn_rustup_release_scheduler,
    spawn_rustup_sync_counter_refresh, spawn_sha256_cache_cleanup, spawn_webhook_dispatch,
};
use crate::state::AppState;

/// 后台任务集合：启动全部维护循环，并在退出时统一取消与回收。
pub struct BackgroundTasks {
    cancel: CancellationToken,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl BackgroundTasks {
    /// 启动全部后台维护任务；数据库不可用或被配置禁用的任务不会进入句柄列表。
    pub fn start(state: Arc<AppState>) -> Arc<Self> {
        let tasks = Arc::new(Self {
            cancel: CancellationToken::new(),
            handles: Mutex::new(Vec::new()),
        });
        tasks.track(spawn_chunk_upload_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_rustup_multivolume_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_local_scan_scheduler(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_rustup_release_scheduler(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_environment_warm_up(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_export_retention_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_import_staging_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_proxy_cache_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_sha256_cache_cleanup(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_rustup_sync_counter_refresh(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_webhook_dispatch(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks.track(spawn_metrics_sampler(
            Arc::clone(&state),
            tasks.cancel.clone(),
        ));
        tasks
    }

    fn track(&self, handle: Option<JoinHandle<()>>) {
        if let Some(handle) = handle {
            self.handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(handle);
        }
    }

    /// 取消全部后台循环，并在 `timeout` 内等待任务自然退出；超时则强制中止。
    pub async fn shutdown(&self, timeout: Duration) {
        self.cancel.cancel();
        let handles = std::mem::take(
            &mut *self
                .handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let deadline = tokio::time::Instant::now() + timeout;
        for mut handle in handles {
            match tokio::time::timeout_at(deadline, &mut handle).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "后台任务异常退出"),
                Err(_) => {
                    handle.abort();
                    tracing::warn!("后台任务未在关闭超时内退出，已强制中止");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cratestack_config::Config;

    #[tokio::test]
    async fn shutdown_stops_all_background_tasks() {
        let mut config = Config::default();
        config.export_retention.cleanup_delay_ms = 20;
        config.import_staging.cleanup_delay_ms = 20;
        config.local_scan.enabled = false;
        config.rustup_release_sync.enabled = false;
        let state = AppState::new(config);
        let tasks = BackgroundTasks::start(state);
        tokio::time::sleep(Duration::from_millis(60)).await;
        tasks.shutdown(Duration::from_millis(500)).await;
        assert!(
            tasks
                .handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        );
    }
}
