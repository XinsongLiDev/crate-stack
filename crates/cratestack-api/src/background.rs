//! 后台维护任务。
//!
//! 包含分片上传 / rustup 多卷上传过期会话清理、导出文件保留清理、导入 staging 清理

use std::sync::Arc;

use cratestack_cargo::ChunkUploadService;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::state::AppState;

mod supervisor;
pub use supervisor::BackgroundTasks;

/// 创建后台循环定时器。
///
/// 统一使用 `MissedTickBehavior::Delay`：某一轮维护任务耗时超过周期时，错过
/// 的 tick 不再连续补跑，而是在本轮结束后重新计时一个完整周期，避免任务堆积。
fn new_ticker(period: std::time::Duration) -> tokio::time::Interval {
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker
}

/// 等待首个 tick；收到取消信号时返回 `false`，调用方直接结束任务。
async fn wait_first_tick(ticker: &mut tokio::time::Interval, cancel: &CancellationToken) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = ticker.tick() => true,
    }
}

/// 启动分片上传过期会话清理循环。
///
/// 按 `chunk_upload.cleanup_delay_ms` 周期扫描 `tmp/chunk-upload`，删除超过
/// `chunk_upload.session_ttl_ms` 未活动的会话目录。数据库不可用时直接跳过。
pub fn spawn_chunk_upload_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动分片上传清理任务");
        return None;
    };
    let delay = std::time::Duration::from_millis(state.config().chunk_upload.cleanup_delay_ms);
    let service = ChunkUploadService::new(
        database,
        state.storage().clone(),
        state.config().chunk_upload.clone(),
        state.config().cargo.import.clone(),
    )
    .with_queue(state.job_queue().cloned());
    let service = service.with_shared_state(std::sync::Arc::clone(state.chunk_upload_state()));
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match service.cleanup_expired_sessions().await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的分片上传会话");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "清理分片上传会话失败"),
            }
        }
    }))
}

/// 启动 rustup 多卷上传过期会话清理循环。
///
/// 复用 `chunk_upload.cleanup_delay_ms` 周期与 `chunk_upload.session_ttl_ms` 过期时间，
/// 扫描 `tmp/rustup-multivolume-upload` 下长时间未活动的会话目录。
pub fn spawn_rustup_multivolume_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动 rustup 多卷上传清理任务");
        return None;
    };
    let delay = std::time::Duration::from_millis(state.config().chunk_upload.cleanup_delay_ms);
    let sha256_cache = state.sha256_cache(&database);
    let service = cratestack_rustup::bundle::RustupMultiVolumeUploadService::new(
        database,
        state.storage().clone(),
        state.config().chunk_upload.clone(),
    )
    .with_config(state.config())
    .with_sha256_cache(sha256_cache)
    .with_shared_state(std::sync::Arc::clone(state.rustup_upload_state()));
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match service.cleanup_expired_sessions().await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的 rustup 多卷上传会话");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "清理 rustup 多卷上传会话失败"),
            }
        }
    }))
}

/// 启动本地扫描定时循环。
///
/// 按 `local_scan.fixed_delay_ms` 周期执行导入收件箱扫描；`local_scan.enabled` 为
/// false 时服务层直接返回 None，不产生任何扫描动作。数据库不可用时直接跳过。
pub fn spawn_local_scan_scheduler(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    if !state.config().local_scan.enabled {
        return None;
    }
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动本地扫描定时任务");
        return None;
    };
    let delay = std::time::Duration::from_millis(state.config().local_scan.fixed_delay_ms);
    let sha256_memory = state.sha256_memory().clone();
    let rustup = cratestack_rustup::RustupLocalScanService::new(
        database.clone(),
        state.storage().clone(),
        state.config().clone(),
    )
    .with_sha256_memory(sha256_memory.clone());
    let service = cratestack_cargo::LocalScanService::new(
        database,
        state.storage().clone(),
        state.config().clone(),
    )
    .with_sha256_memory(sha256_memory)
    .with_queue(state.job_queue().cloned())
    .with_rustup(Some(std::sync::Arc::new(rustup)));
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match service.scheduled_scan().await {
                Ok(Some(response)) if response.failed > 0 => {
                    tracing::warn!(
                        imported = response.imported,
                        failed = response.failed,
                        "本地扫描定时任务存在失败条目"
                    );
                }
                Ok(Some(response)) => {
                    tracing::info!(
                        imported = response.imported,
                        skipped = response.skipped,
                        "本地扫描定时任务完成"
                    );
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "本地扫描定时任务失败"),
            }
        }
    }))
}

/// 启动 rustup 发布版本目录定时同步循环。
///
/// 先等待 `initial_delay_ms`，之后每
/// `fixed_delay_ms` 触发一次官方目录同步。`rustup_release_sync.enabled` 为 false 时
/// 直接返回；部署模式禁止在线 rustup 时跳过本轮；用 `AtomicBool` 防止重入。
pub fn spawn_rustup_release_scheduler(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    if !state.config().rustup_release_sync.enabled {
        return None;
    }
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动 rustup 版本目录同步任务");
        return None;
    };
    let config = state.config().clone();
    let initial_delay =
        std::time::Duration::from_millis(config.rustup_release_sync.initial_delay_ms);
    let fixed_delay = std::time::Duration::from_millis(config.rustup_release_sync.fixed_delay_ms);
    let service = cratestack_rustup::RustupReleaseService::new(
        database.clone(),
        state.storage().clone(),
        config.clone(),
    )
    .with_health(std::sync::Arc::clone(state.proxy_health()))
    .with_runtime(std::sync::Arc::clone(state.proxy_runtime()));
    let running = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe_cache = state.proxy_runtime().probe_cache();
    Some(tokio::spawn(async move {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(initial_delay) => {}
        }
        let mut ticker = new_ticker(fixed_delay);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            if running.swap(true, std::sync::atomic::Ordering::SeqCst) {
                tracing::warn!("上一轮 rustup 版本目录同步仍在执行，跳过本轮");
                continue;
            }
            let environment = cratestack_platform::EnvironmentService::with_database(
                config.clone(),
                database.clone(),
            )
            .with_probe_cache(std::sync::Arc::clone(&probe_cache));
            if let Err(error) = environment.require_online_rustup_allowed().await {
                running.store(false, std::sync::atomic::Ordering::SeqCst);
                tracing::info!(%error, "当前部署模式禁止在线 rustup，跳过版本目录同步");
                continue;
            }
            match service.sync_official().await {
                Ok(response) => tracing::info!(
                    imported = response.imported,
                    updated = response.updated,
                    total = response.total,
                    "rustup 版本目录定时同步完成"
                ),
                Err(error) => tracing::warn!(%error, "rustup 版本目录定时同步失败"),
            }
            running.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }))
}

/// 启动网络环境探测预热与周期刷新循环。
///
/// 启动后立即探测一次网络环境并写入进程级缓存，之后每
/// `deployment.probe_cache_ttl_ms` 的一半刷新一次（最小 10 秒），
/// 保证 TTL 到期时缓存里始终已有可用的旧值。`probe_cache_ttl_ms = 0` 表示
/// 每次实时判定，预热没有意义，直接返回 None。
pub fn spawn_environment_warm_up(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let ttl_ms = state.config().deployment.probe_cache_ttl_ms;
    if ttl_ms == 0 {
        return None;
    }
    // 刷新周期取 TTL 的一半并钳制下限，避免 TTL 极小时把探测打成风暴。
    let interval =
        std::time::Duration::from_millis((ttl_ms / 2).max(ENVIRONMENT_WARM_UP_MIN_INTERVAL_MS));
    let service = match state.database() {
        Some(database) => cratestack_platform::EnvironmentService::with_database(
            state.config().clone(),
            database.clone(),
        ),
        None => cratestack_platform::EnvironmentService::new(state.config().clone()),
    }
    .with_probe_cache(state.proxy_runtime().probe_cache());
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(interval);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            let view = service.warm_up().await;
            tracing::debug!(
                environment = view.environment,
                deployment_mode = view.deployment_mode,
                "网络环境探测缓存已刷新"
            );
        }
    }))
}

/// 网络环境预热的最小刷新周期，单位毫秒。
const ENVIRONMENT_WARM_UP_MIN_INTERVAL_MS: u64 = 10_000;

/// 启动导出文件保留清理循环。
///
/// 按 `export_retention.cleanup_delay_ms` 周期扫描 `exports/`，整组删除超过
/// `export_retention.ttl_ms` 的导出集合；`max_total_bytes > 0` 时再按组从旧到新删除，
/// 直到总量不超限。磁盘扫描是阻塞 IO，统一放到 `spawn_blocking` 中执行。
pub fn spawn_export_retention_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let delay = std::time::Duration::from_millis(state.config().export_retention.cleanup_delay_ms);
    let storage = state.storage().clone();
    let config = state.config().export_retention.clone();
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            let storage = storage.clone();
            let config = config.clone();
            let result = tokio::task::spawn_blocking(move || {
                cratestack_infra::cleanup_expired_exports(&storage, &config)
            })
            .await;
            match result {
                Ok(Ok(removed)) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的导出文件");
                }
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!(%error, "清理导出文件失败"),
                Err(error) => tracing::warn!(%error, "导出清理任务异常退出"),
            }
        }
    }))
}

/// 启动导入 staging 清理循环。
///
/// 按 `import_staging.cleanup_delay_ms` 周期清理 `imports/`、`rustup/imports/staging/`
/// 与 `cargo/*/imports/staging/` 中超过 `import_staging.ttl_ms` 的普通文件。
pub fn spawn_import_staging_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let delay = std::time::Duration::from_millis(state.config().import_staging.cleanup_delay_ms);
    let ttl_ms = state.config().import_staging.ttl_ms;
    let storage = state.storage().clone();
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            let storage = storage.clone();
            let result = tokio::task::spawn_blocking(move || {
                cratestack_infra::cleanup_import_staging(&storage, ttl_ms)
            })
            .await;
            match result {
                Ok(Ok(removed)) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的导入临时文件");
                }
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!(%error, "清理导入临时文件失败"),
                Err(error) => tracing::warn!(%error, "导入临时文件清理任务异常退出"),
            }
        }
    }))
}

/// 启动代理缓存治理循环。
///
/// 按 `proxy.cache.cleanup_delay_ms` 周期依次执行：过期条目淘汰、容量水位淘汰、
/// 孤儿文件回收与临时文件清理。正在下载的缓存路径由进程级活跃路径集合保护，
/// rustup 引导目录永远跳过。
pub fn spawn_proxy_cache_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过代理缓存清理任务");
        return None;
    };
    let delay = std::time::Duration::from_millis(state.config().proxy.cache.cleanup_delay_ms);
    let storage = state.storage().clone();
    let config = state.config().proxy.cache.clone();
    let service = cratestack_platform::proxy::ProxyCacheCleanupService::new(
        database,
        storage,
        config,
        std::sync::Arc::clone(&state.proxy_runtime().active_paths()),
    );
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match service.cleanup().await {
                Ok(report) if !report.is_empty() => tracing::info!(
                    expired = report.expired_entries,
                    capacity = report.capacity_entries,
                    orphan = report.orphan_files,
                    temporary = report.temporary_files,
                    bytes = report.bytes_freed,
                    "代理缓存治理完成"
                ),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "代理缓存治理失败"),
            }
        }
    }))
}
/// 启动 SHA-256 mtime 缓存清理循环。
///
/// 按固定周期（`CACHE_CLEANUP_DELAY_MS`，24 小时）删除 `sha256_mtime_cache` 表
/// 中超过 30 天未访问的记录，并清空进程内副本，避免缓存表无限增长。
pub fn spawn_sha256_cache_cleanup(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动 SHA-256 缓存清理任务");
        return None;
    };
    let cache = state.sha256_cache(&database);
    let delay = std::time::Duration::from_millis(
        u64::try_from(cratestack_platform::sha256_cache::CACHE_CLEANUP_DELAY_MS)
            .unwrap_or(u64::MAX),
    );
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match cache.cleanup_expired().await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的 SHA-256 缓存记录");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "清理 SHA-256 缓存记录失败"),
            }
        }
    }))
}

/// 运行期回收 rustup 同步中长时间未更新进度文件的时间阈值（5 分钟）。
const RUSTUP_STALE_RUNNING_FILE_MS: i64 = 5 * 60 * 1000;

/// 启动 rustup 同步任务统计的脏标记批量刷新循环。
///
/// `RustupSyncTaskServiceImpl.flushDirtyTaskCounters`：单个文件下载结束后
/// 只登记脏标记，由本循环按 `rustup_sync.counter_refresh_delay_ms` 周期批量刷新任务
/// 统计，避免每下载一个文件就整表统计一次。刷新失败的任务会重新入队等待下个周期。
pub fn spawn_rustup_sync_counter_refresh(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动 rustup 同步任务统计刷新任务");
        return None;
    };
    let dirty = std::sync::Arc::clone(state.rustup_dirty_counters());
    let service = cratestack_rustup::RustupSyncTaskService::new(
        database,
        state.config().clone(),
        state.storage().clone(),
    )
    .with_dirty_tasks(std::sync::Arc::clone(&dirty))
    .with_health(std::sync::Arc::clone(state.proxy_health()))
    .with_runtime(std::sync::Arc::clone(state.proxy_runtime()))
    .with_download_limiter(std::sync::Arc::clone(state.rustup_download_limiter()));
    let delay = std::time::Duration::from_millis(
        state
            .config()
            .rustup_sync
            .effective_counter_refresh_delay_ms(),
    );
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        // 每 30 个刷新周期（默认约 60 秒）回收一次长时间无进度更新的 RUNNING 文件。
        let mut recovery_ticks: u32 = 0;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            for task_id in dirty.take() {
                if let Err(error) = service.flush_task_counters(task_id).await {
                    tracing::warn!(task_id, %error, "刷新 rustup 同步任务统计失败，将在下一周期重试");
                    dirty.requeue(task_id);
                }
            }
            recovery_ticks = recovery_ticks.saturating_add(1);
            if recovery_ticks.is_multiple_of(30) {
                match service
                    .recover_stale_running_files(RUSTUP_STALE_RUNNING_FILE_MS)
                    .await
                {
                    Ok(recovered) if recovered > 0 => {
                        tracing::warn!(recovered, "已回收长时间未更新的 rustup 下载文件");
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(%error, "回收长时间未更新的 rustup 下载文件失败");
                    }
                }
            }
        }
    }))
}

/// 启动 Webhook 投递循环。
///
/// 事件订阅产生记录后由该循环扫描 `webhook_delivery` 中到期未投递的行并 POST 到回调地址。
/// 未配置数据库或 `webhook.enabled = false` 时不启动。
pub fn spawn_webhook_dispatch(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    if !state.config().webhook.enabled {
        tracing::info!("Webhook 投递已禁用，跳过启动投递循环");
        return None;
    }
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动 Webhook 投递循环");
        return None;
    };
    let config = state.config();
    let service = cratestack_platform::WebhookService::new(database)
        .with_dispatch_policy(
            config.webhook.timeout_ms,
            config.webhook.max_attempts,
            config.webhook.retry_backoff_ms,
        )
        .with_subscriptions(std::sync::Arc::clone(state.webhook_subscriptions()));
    let delay = std::time::Duration::from_millis(config.webhook.effective_dispatch_delay_ms());
    let retention_ms = config.webhook.delivery_retention_ms;
    let cleanup_every = (3_600_000u64 / config.webhook.effective_dispatch_delay_ms().max(1)).max(1);
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        let mut elapsed_ticks: u64 = 0;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            match service.dispatch_pending().await {
                Ok(0) => {}
                Ok(count) => tracing::info!(count, "Webhook 投递完成"),
                Err(error) => tracing::warn!(%error, "Webhook 投递失败，将在下一周期重试"),
            }
            elapsed_ticks = elapsed_ticks.saturating_add(1);
            if elapsed_ticks.is_multiple_of(cleanup_every) {
                match service.cleanup_expired_deliveries(retention_ms).await {
                    Ok(removed) if removed > 0 => {
                        tracing::info!(removed, "已清理过期的 Webhook 投递记录");
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!(%error, "清理 Webhook 投递记录失败"),
                }
            }
        }
    }))
}
/// 启动主机指标采样循环。
///
/// 按 `metrics.sample_interval_ms` 周期刷新 CPU、内存、磁盘与负载读数。
/// sysinfo 的采样是阻塞系统调用，必须放进 `spawn_blocking`，禁止占用 async 线程；
/// 首次刷新已在 `MetricsRegistry::new` 中完成（用于建立 CPU 使用率基线），
/// 因此这里先等一个完整周期再开始循环。
pub fn spawn_metrics_sampler(
    state: Arc<AppState>,
    cancel: CancellationToken,
) -> Option<JoinHandle<()>> {
    let interval_ms = state.config().metrics.sample_interval_ms;
    let delay = std::time::Duration::from_millis(interval_ms);
    let registry = Arc::clone(state.metrics());
    Some(tokio::spawn(async move {
        let mut ticker = new_ticker(delay);
        if !wait_first_tick(&mut ticker, &cancel).await {
            return;
        }
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = ticker.tick() => {}
            }
            let sampler = Arc::clone(&registry);
            match tokio::task::spawn_blocking(move || sampler.refresh_host()).await {
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "主机指标采样任务执行失败"),
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wait_first_tick_returns_false_when_cancelled() {
        let mut ticker = new_ticker(std::time::Duration::from_secs(3600));
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(!wait_first_tick(&mut ticker, &cancel).await);
    }

    #[tokio::test]
    async fn wait_first_tick_returns_true_on_first_tick() {
        let mut ticker = new_ticker(std::time::Duration::from_secs(3600));
        let cancel = CancellationToken::new();
        assert!(wait_first_tick(&mut ticker, &cancel).await);
    }

    #[tokio::test]
    async fn new_ticker_uses_delay_missed_tick_behavior() {
        let ticker = new_ticker(std::time::Duration::from_millis(10));
        assert_eq!(
            ticker.missed_tick_behavior(),
            tokio::time::MissedTickBehavior::Delay,
            "后台循环统一使用 Delay，错过周期后重新计时而不是连续补跑"
        );
    }
}
