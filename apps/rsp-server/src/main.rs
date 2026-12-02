//! RSP Manager 服务端入口。
//!
//! 统一使用平台默认分配器（glibc / musl / Windows HeapAlloc）：不启用外置 jemalloc / mimalloc，
//! 内存峰值与碎片由应用侧流式处理、有界缓存和缓存上限治理，避免交叉构建 C 工具链依赖。

use std::sync::Arc;
use std::time::Duration;

use rsp_api::AppState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = rsp_config::load_default()?;
    // 日志格式由 [logging].format 决定（默认 plain，可配 json）。
    // 文件滚动、归档与清理由 [logging] 配置驱动，见 docs/protocols/config.md。
    rsp_infra::logging::init_logging(&config.logging)?;
    rsp_infra::logging::spawn_log_maintenance(config.logging.clone());
    let addr = format!("{}:{}", config.server.host, config.server.port);
    let shutdown_timeout = std::time::Duration::from_millis(config.server.shutdown_timeout_ms);

    let state = match rsp_infra::connect(&config).await {
        Ok(database) => {
            let applied = rsp_infra::run_migrations(&database).await?;
            tracing::info!(applied, "数据库迁移完成");
            AppState::with_database(config, database)
        }
        Err(error) => {
            tracing::error!(%error, "数据库连接失败，业务接口将返回内部错误");
            AppState::new(config)
        }
    };

    let state = match rsp_api::install_proxy_presets(state).await {
        Ok(state) => state,
        Err(error) => {
            tracing::error!(%error, "代理镜像预设加载失败，服务启动中止");
            return Err(Box::new(error) as Box<dyn std::error::Error>);
        }
    };

    rsp_api::register_handlers(&state);
    rsp_api::recover_pending(&state).await;

    let background = rsp_api::BackgroundTasks::start(Arc::clone(&state));

    let app = rsp_api::build_router(Arc::clone(&state));

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "rsp-server 已启动");

    let (cleanup_done_tx, cleanup_done_rx) = tokio::sync::oneshot::channel::<()>();
    let serve = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal(
        shutdown_timeout,
        Arc::clone(&state),
        Arc::clone(&background),
        cleanup_done_tx,
    ));
    // 关闭预算一分为二：前半段取消后台任务与任务队列 worker，后半段等待在途请求；
    // 任一阶段超时都强制结束 serve，避免长连接悬挂导致进程无法退出。
    let drain_budget = shutdown_timeout / 2;
    let finished = tokio::select! {
        result = serve => {
            result?;
            true
        }
        _ = async move {
            let _ = cleanup_done_rx.await;
            tokio::time::sleep(drain_budget).await;
        } => {
            tracing::warn!(timeout_ms = shutdown_timeout.as_millis(), "在途请求超过关闭预算，强制退出");
            false
        }
    };
    if !finished {
        drop(background);
        drop(state);
        return Ok(());
    }

    tracing::info!("rsp-server 已退出");
    Ok(())
}

async fn shutdown_signal(
    timeout: Duration,
    state: Arc<rsp_api::AppState>,
    background: Arc<rsp_api::BackgroundTasks>,
    cleanup_done: tokio::sync::oneshot::Sender<()>,
) {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "监听中断信号失败");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "监听 SIGTERM 失败");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("收到中断信号，开始优雅关闭"),
        () = terminate => tracing::info!("收到 SIGTERM，开始优雅关闭"),
    }

    tracing::info!(
        timeout_ms = timeout.as_millis(),
        "取消后台维护任务与任务队列 worker"
    );
    background.shutdown(timeout / 2).await;
    if let Some(queue) = state.job_queue() {
        queue.shutdown();
    }
    let _ = cleanup_done.send(());
    tracing::info!("后台任务已停止，等待在途请求结束");
}
