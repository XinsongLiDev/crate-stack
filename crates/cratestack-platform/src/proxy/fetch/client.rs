//! 上游 HTTP 客户端复用。
//!
//! 连接池由 `cratestack_platform::proxy::http_client` 在进程级持有，代理路由、代理回源与
//! rustup 同步下载共用同一份池；本模块只保留 `ProxyFetcher` 的取用入口。

use cratestack_common::AppError;

use super::ProxyFetcher;

impl ProxyFetcher {
    /// 取端点对应的进程级共享 HTTP 客户端。
    pub(super) fn client(
        &self,
        endpoint: &super::EffectiveProxyEndpoint,
    ) -> Result<reqwest::Client, AppError> {
        super::super::http_client::client(endpoint)
    }
}
