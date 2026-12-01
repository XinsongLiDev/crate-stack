//! RSP Manager 服务端入口。
//!
//! 内存分配器按平台选择（默认构建保持系统分配器，避免交叉构建引入 C 工具链）：
//! - Linux glibc：`--features jemalloc`，后台线程定时 purge，缓解多 arena 碎片；
//! - Windows：`--features mimalloc`，空闲页 MEM_DECOMMIT 归还，降低 Private Bytes；
//! - Linux musl：保持 musl malloc，配合应用侧流式化与有界缓存。
#[cfg(all(feature = "jemalloc", target_os = "linux", target_env = "gnu"))]
#[global_allocator]
static ALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(feature = "mimalloc", target_family = "windows"))]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::sync::Arc;

use rsp_api::AppState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = rsp_config::load_default()?;
    // 结构化 JSON 日志：字段可被采集端直接解析，禁止改回纯文本。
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

    rsp_api::spawn_chunk_upload_cleanup(Arc::clone(&state));
    rsp_api::spawn_local_scan_scheduler(Arc::clone(&state));
    rsp_api::spawn_rustup_multivolume_cleanup(Arc::clone(&state));
    rsp_api::spawn_rustup_release_scheduler(Arc::clone(&state));
    rsp_api::spawn_export_retention_cleanup(Arc::clone(&state));
    rsp_api::spawn_import_staging_cleanup(Arc::clone(&state));
    rsp_api::spawn_proxy_cache_cleanup(Arc::clone(&state));
    rsp_api::spawn_sha256_cache_cleanup(Arc::clone(&state));
    rsp_api::spawn_rustup_sync_counter_refresh(Arc::clone(&state));

    let app = rsp_api::build_router(Arc::clone(&state));

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "rsp-server 已启动");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(shutdown_timeout))
        .await?;

    tracing::info!("rsp-server 已退出");
    Ok(())
}

async fn shutdown_signal(timeout: std::time::Duration) {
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

    tracing::info!(timeout_ms = timeout.as_millis(), "等待在途请求结束");
}
