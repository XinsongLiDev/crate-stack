//! 代理运行期的进程级共享状态。
//!
//! 这三个对象描述的都是「整个进程只能有一份」的资源：下载并发名额、正在下载的缓存
//! 路径集合、后台重新验证队列。把它们的构造集中到本模块，调用方只表达「我要进程级
//! 那一份」，不必各自维护 OnceLock，也避免了重复实现导致的隐性翻倍（历史上
//! 下载限流器就曾同时存在两个单例）。
//!
//! 需要独立实例的场景（例如测试里观察隔离行为）应直接使用
//! ProxyDownloadConcurrencyLimiter::from_config、ActiveCachePaths::new 与
//! ProxyRevalidationQueue::from_config，不要走本模块。

use std::sync::{Arc, OnceLock};

use rsp_config::Config;

use super::concurrency::{ActiveCachePaths, ProxyDownloadConcurrencyLimiter};
use super::preset::ProxyPresetRegistry;
use super::revalidation::ProxyRevalidationQueue;

/// 进程级下载限流器。
///
/// 并发名额是全局资源，进程内只允许存在一个实例：两套限流器会让实际并发上限翻倍。
pub fn limiter(config: &Config) -> Arc<ProxyDownloadConcurrencyLimiter> {
    static GLOBAL: OnceLock<Arc<ProxyDownloadConcurrencyLimiter>> = OnceLock::new();
    Arc::clone(
        GLOBAL.get_or_init(|| Arc::new(ProxyDownloadConcurrencyLimiter::from_config(config))),
    )
}

/// 进程级活跃缓存路径集合。
///
/// 下载方登记、清理方避让，两侧必须看到同一份集合，否则清理会把正在写入的缓存
/// 文件当成孤儿删除。
pub fn active_paths() -> Arc<ActiveCachePaths> {
    static ACTIVE: OnceLock<Arc<ActiveCachePaths>> = OnceLock::new();
    Arc::clone(ACTIVE.get_or_init(|| Arc::new(ActiveCachePaths::new())))
}

/// 进程级后台重新验证队列。
pub fn revalidation_queue(config: &Config) -> Arc<ProxyRevalidationQueue> {
    static GLOBAL: OnceLock<Arc<ProxyRevalidationQueue>> = OnceLock::new();
    Arc::clone(GLOBAL.get_or_init(|| Arc::new(ProxyRevalidationQueue::from_config(config))))
}

/// 进程级上游预设注册表。
///
/// 预设由 `rsp-api` 在启动期按 `[proxy.presets] external_path` 加载一次，之后整个
/// 进程（路由层、领域服务、后台任务）都必须读到同一份数据：领域层拿不到
/// `AppState`，只能通过这里取启动期选定的注册表。未安装时回退内置 11 条预设，
/// 保证单独构造领域服务的单元测试仍可运行。
pub fn presets() -> Arc<ProxyPresetRegistry> {
    static GLOBAL: OnceLock<Arc<ProxyPresetRegistry>> = OnceLock::new();
    Arc::clone(GLOBAL.get_or_init(|| Arc::new(ProxyPresetRegistry::builtin())))
}

/// 安装进程级上游预设注册表，重复安装只保留首次结果。
///
/// 返回是否由本次调用完成安装；第二次及以后的调用返回 `false` 且不改变已生效的
/// 注册表，调用方可据此发现「进程内出现了两份不同的预设」。
pub fn install_presets(registry: Arc<ProxyPresetRegistry>) -> bool {
    static GLOBAL: OnceLock<Arc<ProxyPresetRegistry>> = OnceLock::new();
    GLOBAL.set(registry).is_ok()
}
