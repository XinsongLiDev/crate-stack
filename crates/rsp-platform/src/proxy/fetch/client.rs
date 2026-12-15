//! 上游 HTTP 客户端构建与按连接参数复用。

use std::collections::HashMap;
use std::time::Duration;

use rsp_common::{AppError, ErrorCode};

use super::ProxyFetcher;

impl ProxyFetcher {
    /// 取端点对应的 HTTP 客户端，相同连接参数复用同一实例。
    ///
    /// 超时语义在这里拆成两段：`read_timeout` 由 reqwest 按「单次读操作」计时，负责
    /// 掐断长时间没有字节到达的连接；总时长上限由 [`DeadlineReader`] 在响应体落盘循环
    /// 里检查。不能沿用 `ClientBuilder::timeout`——它计时覆盖整个请求（含响应体），
    /// 用它当「响应超时」会让大文件下载在传输中途被直接掐断。
    pub(super) fn client(
        &self,
        endpoint: &super::EffectiveProxyEndpoint,
    ) -> Result<reqwest::Client, AppError> {
        let identity = EndpointIdentity::of(endpoint);
        if let Some(client) = self.cached_client(&identity) {
            return Ok(client);
        }
        let built = self.build_client(endpoint)?;
        let mut clients = self.lock_clients();
        Ok(clients.entry(identity).or_insert(built).clone())
    }

    fn cached_client(&self, identity: &EndpointIdentity) -> Option<reqwest::Client> {
        self.lock_clients().get(identity).cloned()
    }

    fn lock_clients(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<EndpointIdentity, reqwest::Client>> {
        match self.clients.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn build_client(
        &self,
        endpoint: &super::EffectiveProxyEndpoint,
    ) -> Result<reqwest::Client, AppError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(endpoint.connect_timeout() as u64))
            .read_timeout(Duration::from_millis(
                endpoint.download_idle_timeout() as u64
            ))
            .redirect(reqwest::redirect::Policy::limited(
                endpoint.max_redirects() as usize
            ))
            .danger_accept_invalid_certs(!endpoint.tls_verify.unwrap_or(true));
        let agent = endpoint
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(super::super::support::DEFAULT_USER_AGENT);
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
            tracing::error!(error = %error, "构建代理上游 HTTP 客户端失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })
    }
}

/// 上游连接标识：决定 reqwest 客户端能否复用。
///
/// 只包含影响连接行为的字段。上游根地址与路径不参与——同一客户端可以访问任意 URL，
/// 而把根地址算进来会让「同一代理下换上游地址」白白多建一个连接池。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct EndpointIdentity {
    endpoint_kind: i32,
    connect_timeout_ms: i32,
    read_timeout_ms: i32,
    max_redirects: i32,
    tls_verify: bool,
    user_agent: Option<String>,
    http_proxy_url: Option<String>,
}

impl EndpointIdentity {
    fn of(endpoint: &super::EffectiveProxyEndpoint) -> Self {
        let text = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Self {
            endpoint_kind: endpoint.endpoint_kind,
            connect_timeout_ms: endpoint.connect_timeout(),
            read_timeout_ms: endpoint.download_idle_timeout(),
            max_redirects: endpoint.max_redirects(),
            tls_verify: endpoint.tls_verify.unwrap_or(true),
            user_agent: text(endpoint.user_agent.as_deref()),
            http_proxy_url: text(endpoint.http_proxy_url.as_deref()),
        }
    }
}
