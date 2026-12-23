//! 代理运行期的进程级共享状态。
//!
//! 这几个对象描述的都是「整个进程只能有一份」的资源：下载并发名额、正在下载的缓存
//! 路径集合、后台重新验证队列、上游预设注册表。把它们的构造集中到本模块，调用方只
//! 表达「我要进程级那一份」，不必各自维护 OnceLock，也避免了重复实现导致的隐性翻倍
//! （历史上下载限流器就曾同时存在两个单例）。
//!
//! 约束：本模块的取值全部依赖进程内 `OnceLock`，首次调用之后不会重新读取配置，
//! 也不会随服务实例变化。因此
//! - 运行期修改 `[proxy.concurrency]`、`[proxy.cache]` 等配置不会改变已初始化的这些
//!   对象；需要生效必须重启进程（`rustup_download.max_concurrent_downloads` 例外，见
//!   `cratestack-rustup` 的按配置值缓存信号量表）。
//! - 多实例部署时每个实例各持一份计数，进程内限流与活跃路径集合不跨实例共享；这是
//!   当前实现的显式边界，不是遗漏。
//! - 服务层若要把这些对象挂到 `AppState` 以支持多实例或测试隔离，需要连同
//!   `cratestack-cargo` / `cratestack-rustup` / `cratestack-api` 的调用点一起改造（领域层目前拿不到
//!   `AppState`），不在本模块可独立完成的范围内。
//!
//! 需要独立实例的场景（例如测试里观察隔离行为）应直接使用
//! ProxyDownloadConcurrencyLimiter::from_config、ActiveCachePaths::new、
//! ProxyRevalidationQueue::from_config 与 ProxyPresetRegistry::builtin，不要走本模块。

use std::sync::{Arc, OnceLock};

use cratestack_config::Config;

use super::concurrency::{ActiveCachePaths, ProxyDownloadConcurrencyLimiter};
use super::preset::ProxyPresetRegistry;
use super::revalidation::ProxyRevalidationQueue;

/// 进程级上游预设注册表；`presets()` 与 `install_presets()` 必须共用同一份。
static PRESET_REGISTRY: OnceLock<Arc<ProxyPresetRegistry>> = OnceLock::new();

/// 进程级下载限流器。
///
/// 并发名额是全局资源，进程内只允许存在一个实例：两套限流器会让实际并发上限翻倍。
/// 首次调用时按传入配置构造，之后不再随配置变化；多实例部署时每个实例各持一份计数
/// （进程内限流不跨实例共享，见模块注释）。
pub fn limiter(config: &Config) -> Arc<ProxyDownloadConcurrencyLimiter> {
    static GLOBAL: OnceLock<Arc<ProxyDownloadConcurrencyLimiter>> = OnceLock::new();
    Arc::clone(
        GLOBAL.get_or_init(|| Arc::new(ProxyDownloadConcurrencyLimiter::from_config(config))),
    )
}

/// 进程级活跃缓存路径集合。
///
/// 下载方登记、清理方避让，两侧必须看到同一份集合，否则清理会把正在写入的缓存
/// 文件当成孤儿删除。该集合只在本进程内可见：多实例部署时另一实例的清理任务看不到
/// 本实例正在写入的路径，需由部署层保证同一存储根只有一个清理方（见模块注释）。
pub fn active_paths() -> Arc<ActiveCachePaths> {
    static ACTIVE: OnceLock<Arc<ActiveCachePaths>> = OnceLock::new();
    Arc::clone(ACTIVE.get_or_init(|| Arc::new(ActiveCachePaths::new())))
}

/// 进程级后台重新验证队列。
///
/// 首次调用时按传入配置构造，之后不再随配置变化（见模块注释）。
pub fn revalidation_queue(config: &Config) -> Arc<ProxyRevalidationQueue> {
    static GLOBAL: OnceLock<Arc<ProxyRevalidationQueue>> = OnceLock::new();
    Arc::clone(GLOBAL.get_or_init(|| Arc::new(ProxyRevalidationQueue::from_config(config))))
}

/// 进程级上游预设注册表。
///
/// 预设由 `cratestack-api` 在启动期按 `[proxy.presets] external_path` 加载一次，之后整个
/// 进程（路由层、领域服务、后台任务）都必须读到同一份数据：领域层拿不到
/// `AppState`，只能通过这里取启动期选定的注册表。未安装时回退内置预设，
/// 保证单独构造领域服务的单元测试仍可运行。
pub fn presets() -> Arc<ProxyPresetRegistry> {
    Arc::clone(PRESET_REGISTRY.get_or_init(|| Arc::new(ProxyPresetRegistry::builtin())))
}

/// 安装进程级上游预设注册表，重复安装只保留首次结果。
///
/// 返回是否由本次调用完成安装；第二次及以后的调用返回 `false` 且不改变已生效的
/// 注册表，调用方可据此发现「进程内出现了两份不同的预设」。
/// `cratestack-api` 启动期加载后还会把同一份注册表注入 `AppState`；两条路径指向同一个
/// `Arc`，但领域层服务若走 `ProxyService::new` 仍会读这里的进程级副本（见模块注释）。
pub fn install_presets(registry: Arc<ProxyPresetRegistry>) -> bool {
    PRESET_REGISTRY.set(registry).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_presets_are_visible_to_runtime_presets() {
        let registry = Arc::new(ProxyPresetRegistry::builtin());
        assert!(install_presets(Arc::clone(&registry)));
        assert!(Arc::ptr_eq(&registry, &presets()));
    }
}
