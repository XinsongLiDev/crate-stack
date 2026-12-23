//! 代理镜像预设的启动期初始化。
//!
//! 读取 `[proxy.presets] external_path` 指向的 TOML 文件：文件存在时整体替换内置
//! 预设，不存在时回退 `crates/cratestack-platform/src/proxy/preset.rs` 的编译期常量。
//! 加载结果以 `Arc` 形式注入 `AppState`，发现、服务与路由都从 `AppState::proxy_presets()`
//! 取同一份数据，不再维护第二份进程级副本。

use std::sync::Arc;

use cratestack_common::AppError;
use cratestack_platform::proxy::ProxyPresetRegistry;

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
                cratestack_common::ErrorCode::InternalError,
                "代理镜像预设加载任务失败",
            )
            .with_source(error)
        })??;
    let registry = Arc::new(registry);
    if !cratestack_platform::proxy::install_presets(Arc::clone(&registry)) {
        tracing::warn!("代理镜像预设已存在，本次加载结果不覆盖进程级注册表");
    }
    tracing::info!(
        source = registry.source().as_str(),
        count = registry.len(),
        "代理镜像预设已注入"
    );
    Ok(state.with_proxy_presets(registry))
}
