//! 代理镜像预设的启动期初始化。
//!
//! 读取 `[proxy.presets] external_path` 指向的 TOML 文件：文件存在时整体替换内置
//! 预设，不存在时回退 `crates/rsp-platform/src/proxy/preset.rs` 的 11 条编译期常量。
//! 加载结果同时注入 `AppState` 与进程级默认注册表，保证发现、服务与路由读到同一份数据。

use std::sync::Arc;

use rsp_common::AppError;
use rsp_platform::proxy::{ProxyPresetRegistry, install_default};

use crate::state::AppState;

/// 按配置加载上游预设并注入共享状态。
///
/// 文件读取与 TOML 解析在阻塞线程池执行，避免占用异步运行时线程。加载失败直接
/// 返回错误，由调用方决定是否中止启动。
pub async fn install(state: Arc<AppState>) -> Result<Arc<AppState>, AppError> {
    let config = state.config().proxy.presets.clone();
    let registry = tokio::task::spawn_blocking(move || ProxyPresetRegistry::load(&config))
        .await
        .map_err(|error| {
            AppError::with_message(
                rsp_common::ErrorCode::InternalError,
                "代理镜像预设加载任务失败",
            )
            .with_source(error)
        })??;
    let registry = Arc::new(registry);
    let installed = install_default((*registry).clone());
    tracing::info!(
        source = installed.source().as_str(),
        count = installed.len(),
        "代理镜像预设已注入"
    );
    Ok(state.with_proxy_presets(registry))
}
