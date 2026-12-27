//! CrateStack 服务端入口。
//!
//! 统一使用平台默认分配器（glibc / musl / Windows HeapAlloc）：不启用外置 jemalloc / mimalloc，
//! 内存峰值与碎片由应用侧流式处理、有界缓存和缓存上限治理，避免交叉构建 C 工具链依赖。
//!
//! 启动参数只覆盖监听地址与配置来源，其余配置来自配置文件与 `CRATESTACK_` 环境变量，
//! 加载顺序见 `docs/protocols/config.md`。

mod cli;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use cratestack_api::AppState;
use cratestack_config::{Config, ConfigOverrides, ConfigSource, DEFAULT_CONFIG_PATH};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            cli::report(&error);
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let options = cli::parse_start_options();
    let config = load_config(&options.overrides)?;
    if options.print_config {
        let text =
            cratestack_config::render(&config).map_err(|error| format!("渲染配置失败: {error}"))?;
        return cli::print(&text).map_err(|error| format!("输出配置失败: {error}"));
    }

    serve(config, &options.overrides).await
}

/// 加载配置；失败时附带配置来源，便于定位「改了文件却没生效」这类问题。
fn load_config(overrides: &ConfigOverrides) -> Result<Config, String> {
    let source = config_source(overrides);
    cratestack_config::load_with_overrides(overrides)
        .map_err(|error| format!("加载配置失败（来源 {source}）: {error}"))
}

/// 描述本次配置的实际来源，供启动日志与错误提示使用。
fn config_source(overrides: &ConfigOverrides) -> String {
    let (path, source) = cratestack_config::resolve_source(overrides);
    let shown = path
        .as_deref()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    match source {
        ConfigSource::Cli => format!("命令行 --config {shown}"),
        ConfigSource::Env => format!("环境变量 CRATESTACK_CONFIG={shown}"),
        ConfigSource::Default => format!("{DEFAULT_CONFIG_PATH}（默认路径）+ CRATESTACK_ 环境变量"),
        ConfigSource::Builtin => {
            format!("内置默认值（未找到 {DEFAULT_CONFIG_PATH}）+ CRATESTACK_ 环境变量")
        }
        _ => format!("未知配置来源 {shown}"),
    }
}

async fn serve(config: Config, overrides: &ConfigOverrides) -> Result<(), String> {
    // 日志格式由 [logging].format 决定（默认 plain，可配 json）。
    // 文件滚动、归档与清理由 [logging] 配置驱动，见 docs/protocols/config.md。
    cratestack_infra::logging::init_logging(&config.logging)
        .map_err(|error| format!("初始化日志失败: {error}"))?;
    cratestack_infra::logging::spawn_log_maintenance(config.logging.clone());
    // 启动即打印配置来源：端口、数据库等取值异常时先确认读的是哪份配置。
    tracing::info!(source = %config_source(overrides), "配置加载完成");
    // 目录创建与校验是同步文件 IO：放到阻塞线程池，避免在 async 运行时线程上直接阻塞。
    let storage_root_config = config.clone();
    if let Err(error) =
        tokio::task::spawn_blocking(move || warn_storage_root(&storage_root_config)).await
    {
        tracing::warn!(%error, "存储根目录检查任务异常终止");
    }
    let addr = format!("{}:{}", config.server.host, config.server.port);
    let shutdown_timeout = std::time::Duration::from_millis(config.server.shutdown_timeout_ms);

    let database = cratestack_infra::connect(&config)
        .await
        .map_err(|error| format!("数据库连接失败: {error}"))?;
    let applied = cratestack_infra::run_migrations(&database)
        .await
        .map_err(|error| format!("执行数据库迁移失败: {error}"))?;
    tracing::info!(applied, "数据库迁移完成");
    let state = AppState::with_database(config, database);

    let state = match cratestack_api::install_proxy_presets(state).await {
        Ok(state) => state,
        Err(error) => {
            tracing::error!(%error, "代理镜像预设加载失败，服务启动中止");
            return Err(format!("代理镜像预设加载失败: {error}"));
        }
    };

    match cratestack_api::ensure_builtin_roles(&state).await {
        Ok(ids) => {
            if !ids.is_empty() {
                tracing::info!(count = ids.len(), "内置角色已同步");
            }
        }
        Err(error) => tracing::error!(%error, "内置角色同步失败，角色管理接口可能不可用"),
    }

    if let Err(error) = cratestack_api::ensure_builtin_repositories(&state).await {
        tracing::error!(%error, "内置代理与默认仓库补齐失败，可稍后在管理端手工创建");
    }

    cratestack_api::register_handlers(&state);
    cratestack_api::recover_pending(&state).await;

    let background = cratestack_api::BackgroundTasks::start(Arc::clone(&state));

    let app = cratestack_api::build_router(Arc::clone(&state));

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|error| bind_error(&addr, overrides, &error))?;
    tracing::info!(%addr, "CrateStack 服务已启动");

    let (cleanup_done_tx, cleanup_done_rx) = tokio::sync::oneshot::channel::<()>();
    let serve = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(
        shutdown_timeout,
        Arc::clone(&state),
        Arc::clone(&background),
        cleanup_done_tx,
    ));
    // 关闭预算一分为二：前半段并行结束后台维护并优雅停止任务队列（把未完成任务退回
    // Pending），后半段等待在途请求；任一阶段超时都强制结束 serve，避免长连接悬挂。
    let drain_budget = shutdown_timeout / 2;
    let finished = tokio::select! {
        result = serve => {
            result.map_err(|error| format!("HTTP 服务异常退出: {error}"))?;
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

    tracing::info!("CrateStack 服务已退出");
    Ok(())
}

/// 启动期准备存储根：建好标准目录骨架，并把配错的路径直接告警。
///
/// 相对路径按进程工作目录解析，配错时只在扫描等接口上炸，因此这里提前告警，
/// 避免运维人员到页面上撞一次 409 才发现。首次启动（目录还不存在）时自动创建
/// `cargo/`、`rustup/`、`imports/`、`exports/`、`tmp/`，内网离线场景装好即可直接投料。
fn warn_storage_root(config: &Config) {
    let root = match std::path::absolute(&config.storage.root) {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(
                root = %config.storage.root.display(),
                %error,
                "存储根目录无法解析为绝对路径"
            );
            return;
        }
    };
    // 目录骨架按需创建：已存在时 create_dir_all 是空操作，不会覆盖任何内容。
    let mut failed = Vec::new();
    for subdir in ["", "cargo", "rustup", "imports", "exports", "tmp"] {
        let path = if subdir.is_empty() {
            root.clone()
        } else {
            root.join(subdir)
        };
        if let Err(error) = std::fs::create_dir_all(&path) {
            failed.push(format!("{}（{error}）", path.display()));
        }
    }
    if !failed.is_empty() {
        tracing::warn!(
            root = %root.display(),
            storage_root = %config.storage.root.display(),
            failed = %failed.join("，"),
            "存储根目录不可用，本地扫描的元数据重建与存储对账将返回 LOCAL_SCAN_STORAGE_ROOT_INVALID"
        );
        return;
    }
    // 目录骨架刚建好，这里只校验它真的可用（例如配置指向了只读挂载点）。
    if !root.is_dir() {
        tracing::warn!(
            root = %root.display(),
            storage_root = %config.storage.root.display(),
            hint = "storage.root 需指向可写目录，也可设置 CRATESTACK_STORAGE__ROOT 指定",
            "存储根目录不可用，本地扫描的元数据重建与存储对账将返回 LOCAL_SCAN_STORAGE_ROOT_INVALID"
        );
        return;
    }
    tracing::info!(
        root = %root.display(),
        "存储根目录就绪（cargo/、rustup/、imports/、exports/、tmp/）"
    );
}

/// 把监听失败翻译成可定位的启动错误。
fn bind_error(addr: &str, overrides: &ConfigOverrides, error: &std::io::Error) -> String {
    let source = config_source(overrides);
    if error.kind() == std::io::ErrorKind::AddrInUse {
        let port = addr.rsplit_once(':').map_or(addr, |(_, port)| port);
        let mut message = format!("监听 {addr} 失败：端口已被占用");
        message.push_str(&format!("\n配置来源：{source}"));
        message.push_str(
            "\n可用 --port <端口> 或 CRATESTACK_SERVER__PORT=<端口> 覆盖，也可用 --host 换绑地址",
        );
        #[cfg(windows)]
        message.push_str(&format!(
            "\n排查占用进程：netstat -ano | findstr :{port}（或 PowerShell：Get-NetTCPConnection -LocalPort {port} | Select-Object OwningProcess）"
        ));
        #[cfg(not(windows))]
        message.push_str(&format!("\n排查占用进程：ss -ltnp 'sport = :{port}'"));
        message.push_str("\n指定外部配置文件：-c <路径> 或 CRATESTACK_CONFIG=<路径>");
        return message;
    }
    format!("监听 {addr} 失败（配置来源 {source}）: {error}")
}

async fn shutdown_signal(
    timeout: Duration,
    state: Arc<cratestack_api::AppState>,
    background: Arc<cratestack_api::BackgroundTasks>,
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
        "停止后台维护任务并优雅关闭任务队列"
    );
    let cancel_budget = timeout / 2;
    let queue = state.job_queue().cloned();
    let queue_shutdown = async move {
        if let Some(queue) = queue {
            queue.shutdown_gracefully(cancel_budget).await;
        }
    };
    tokio::join!(background.shutdown(cancel_budget), queue_shutdown);
    let _ = cleanup_done.send(());
    tracing::info!("后台任务已停止，等待在途请求结束");
}
