//! 内置代理与默认仓库的启动期播种。
//!
//! 全新部署不应要求用户先手工建 13 个代理仓库再逐个绑定到本地仓库。启动时按
//! 内置预设补齐代理仓库，并把两个默认本地仓库（`hosted`、`rustup`）与全部同协议
//! 代理绑定好。播种只补缺失项，不覆盖已有配置。

use std::sync::Arc;

use cratestack_common::AppError;
use cratestack_platform::seed::ensure_builtin;

use crate::state::AppState;

/// 补齐内置代理仓库、默认本地仓库与它们的绑定。
///
/// 返回新建数量统计；数据库不可用时直接返回空统计。失败由调用方决定是否中止启动。
pub async fn ensure_builtin_repositories(
    state: &AppState,
) -> Result<cratestack_platform::SeedReport, AppError> {
    let Some(database) = state.database() else {
        return Ok(cratestack_platform::SeedReport::default());
    };
    let presets = Arc::clone(state.proxy_presets());
    let report = ensure_builtin(database, &presets).await?;
    if !report.is_empty() {
        tracing::info!(
            proxies = report.proxies_created,
            repositories = report.repositories_created,
            bindings = report.bindings_created,
            "内置代理与默认仓库已补齐"
        );
    }
    Ok(report)
}
