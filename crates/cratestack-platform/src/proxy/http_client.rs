//! 上游 HTTP 客户端按连接参数在运行期实例内复用。
//!
//! 代理路由、代理回源和 rustup 同步下载都从同一个池里取客户端，才能让同端点下的
//! 不同请求共享连接池与 TLS 会话。首次建连的握手成本（实测 index.crates.io
//! 约 0.35–0.42 秒）只在真正的新连接上支付，而不是每个请求都支付。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use cratestack_common::{AppError, ErrorCode};

use super::EffectiveProxyEndpoint;
use super::support::DEFAULT_USER_AGENT;

/// 上游连接标识：决定 reqwest 客户端能否复用。
///
/// 只包含影响连接行为的字段。上游根地址与路径不参与——同一客户端可以访问任意 URL，
/// 而把根地址算进来会让「同一代理下换上游地址」白白多建一个连接池。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HttpClientIdentity {
    connect_timeout_ms: i32,
    read_timeout_ms: i32,
    response_timeout_ms: Option<i32>,
    max_redirects: i32,
    tls_verify: bool,
    user_agent: Option<String>,
    http_proxy_url: Option<String>,
}

impl HttpClientIdentity {
    /// 按端点配置生成连接标识。
    ///
    /// 普通回源使用 `total_timeout_ms = None`；需要约束单次请求总时长的探测
    /// （例如 rustup 元数据预检）显式传入超时，避免与普通下载共用被短超时约束的客户端。
    pub fn of(endpoint: &EffectiveProxyEndpoint, total_timeout_ms: Option<i32>) -> Self {
        let text = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Self {
            connect_timeout_ms: endpoint.connect_timeout(),
            read_timeout_ms: endpoint.download_idle_timeout(),
            response_timeout_ms: total_timeout_ms,
            max_redirects: endpoint.max_redirects(),
            tls_verify: endpoint.tls_verify.unwrap_or(true),
            user_agent: text(endpoint.user_agent.as_deref()),
            http_proxy_url: text(endpoint.http_proxy_url.as_deref()),
        }
    }
}

/// 运行期内的上游 HTTP 客户端池。
#[derive(Debug, Default)]
pub struct HttpClientPool {
    clients: Mutex<HashMap<HttpClientIdentity, reqwest::Client>>,
}

impl HttpClientPool {
    /// 构造空客户端池。
    pub fn new() -> Self {
        Self::default()
    }

    /// 取端点对应的共享 HTTP 客户端（不设总请求时长上限）。
    ///
    /// 大文件下载由读取空闲超时与下载循环自行约束，不能沿用
    /// `ClientBuilder::timeout`：它覆盖整个请求（含响应体），会在传输中途掐断大文件。
    pub fn client(&self, endpoint: &EffectiveProxyEndpoint) -> Result<reqwest::Client, AppError> {
        self.client_with_total_timeout(endpoint, None)
    }

    /// 取端点对应的共享 HTTP 客户端，并可选设置总请求时长上限。
    ///
    /// 总时长上限用于探测类请求（元数据预检等）；文件下载传 `None`。
    pub fn client_with_total_timeout(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        total_timeout_ms: Option<i32>,
    ) -> Result<reqwest::Client, AppError> {
        let identity = HttpClientIdentity::of(endpoint, total_timeout_ms);
        {
            let clients = self.lock_clients();
            if let Some(client) = clients.get(&identity) {
                return Ok(client.clone());
            }
        }
        let built = build_client(endpoint, total_timeout_ms)?;
        let mut clients = self.lock_clients();
        Ok(clients.entry(identity).or_insert(built).clone())
    }

    fn lock_clients(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<HttpClientIdentity, reqwest::Client>> {
        match self.clients.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 按端点配置构建 HTTP 客户端。
///
/// 连接超时与读取空闲超时沿用端点配置；总时长只在使用方要求时设置。
pub fn build_client(
    endpoint: &EffectiveProxyEndpoint,
    total_timeout_ms: Option<i32>,
) -> Result<reqwest::Client, AppError> {
    let connect_timeout = u64::try_from(endpoint.connect_timeout()).unwrap_or(0);
    let idle_timeout = u64::try_from(endpoint.download_idle_timeout()).unwrap_or(0);
    let max_redirects = usize::try_from(endpoint.max_redirects()).unwrap_or(0);
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(connect_timeout))
        .read_timeout(Duration::from_millis(idle_timeout))
        .redirect(reqwest::redirect::Policy::limited(max_redirects))
        .danger_accept_invalid_certs(!endpoint.tls_verify.unwrap_or(true));
    if let Some(total_timeout_ms) = total_timeout_ms.and_then(|value| u64::try_from(value).ok()) {
        builder = builder.timeout(Duration::from_millis(total_timeout_ms));
    }
    let agent = endpoint
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    builder = builder.user_agent(agent);
    if let Some(proxy_url) = endpoint.http_proxy_url.as_deref()
        && !proxy_url.trim().is_empty()
    {
        let proxy = reqwest::Proxy::all(proxy_url.trim()).map_err(|error| {
            AppError::with_message(ErrorCode::ProxyUpstreamInvalid, "HTTP 代理地址不合法")
                .with_source(error)
        })?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|error| {
        tracing::error!(error = %error, "构建上游 HTTP 客户端失败");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(root: &str, connect_timeout_ms: i32) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            endpoint_kind: 1,
            upstream_root: Some(root.to_owned()),
            connect_timeout_ms: Some(connect_timeout_ms),
            ..Default::default()
        }
    }

    #[test]
    fn identity_ignores_upstream_root() {
        let left = HttpClientIdentity::of(&endpoint("https://a.example", 5000), None);
        let right = HttpClientIdentity::of(&endpoint("https://b.example", 5000), None);
        assert_eq!(left, right, "上游根地址不应触发新建连接池");
    }

    #[test]
    fn identity_is_shared_across_endpoint_kinds() {
        let cargo = endpoint("https://a.example", 5000);
        let mut rustup = endpoint("https://a.example", 5000);
        rustup.endpoint_kind = 2;
        assert_eq!(
            HttpClientIdentity::of(&cargo, None),
            HttpClientIdentity::of(&rustup, None),
            "Cargo 与 rustup 端点连接参数相同时应共用连接池"
        );
    }

    #[test]
    fn identity_splits_by_timeout_and_connection_options() {
        let baseline = HttpClientIdentity::of(&endpoint("https://a.example", 5000), None);
        let total_timeout =
            HttpClientIdentity::of(&endpoint("https://a.example", 5000), Some(3000));
        let connect_timeout = HttpClientIdentity::of(&endpoint("https://a.example", 6000), None);
        assert_ne!(baseline, total_timeout);
        assert_ne!(baseline, connect_timeout);
    }
}
