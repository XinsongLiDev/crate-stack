//! 上游 HTTP 客户端复用。
//!
//! 连接池由 `ProxyRuntime` 持有，代理路由、代理回源与 rustup 同步下载共用同一份池；
//! 本模块只保留 `ProxyFetcher` 的取用入口。

use cratestack_common::AppError;

use super::ProxyFetcher;

impl ProxyFetcher {
    /// 取端点对应的共享 HTTP 客户端。
    pub(super) fn client(
        &self,
        endpoint: &super::EffectiveProxyEndpoint,
    ) -> Result<reqwest::Client, AppError> {
        self.runtime.client(endpoint)
    }
}
