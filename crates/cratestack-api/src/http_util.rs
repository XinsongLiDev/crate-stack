//! 请求头读取与对外根地址推导的共用实现。
//!
//! 本模块只做一件事：把此前在每个路由模块里各抄一份的两类小工具收敛成单一实现。
//!
//! - [`header_str`]：认证、文件响应与 Cargo 配置视图都要读请求头，读法必须一致
//!   （缺失与非 UTF-8 一律视为没有该头）。
//! - [`public_base_url`] 及其派生：`cratestack_cargo::resolve_public_base_url` 需要五个入参，
//!   拼装顺序一旦分叉，同一个部署在不同端点就会得到不同的对外地址。

use axum::http::{HeaderMap, HeaderName, header};
use cratestack_common::AppError;
use cratestack_config::Config;

use crate::state::AppState;

/// 读取请求头为字符串；头缺失、非法头名或非 UTF-8 时返回 `None`。
///
/// 头名以 `&str` 传入，调用方既能用 `header::HOST.as_str()` 这类常量，
/// 也能直接用字面量，无需在每个模块里各写一遍 `HeaderName::from_static`。
pub fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// 由配置与请求头解析对外根地址。
///
/// 优先采用 `server.public_base_url`；未配置时按 `server.forward_headers`
/// 决定是否信任 `X-Forwarded-Proto` / `X-Forwarded-Host`，最后回落到 `Host`。
/// 地址非法（非 http/https、无 host）时返回错误，由调用方决定传播还是兜底。
pub fn resolve_base_url(config: &Config, headers: &HeaderMap) -> Result<String, AppError> {
    cratestack_cargo::resolve_public_base_url(
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        config.server.forward_headers,
        header_str(headers, header::HOST.as_str()),
        header_str(headers, "x-forwarded-proto"),
        header_str(headers, "x-forwarded-host"),
    )
}

/// 由应用状态与请求头解析对外根地址。
pub fn public_base_url(state: &AppState, headers: &HeaderMap) -> Result<String, AppError> {
    resolve_base_url(state.config(), headers)
}

/// 由请求头推断对外根地址；解析失败时返回 `None`。
///
/// 用于「推断只是可选增强」的场景（例如 rustup 客户端地址重写），
/// 失败时由下游回落到本机地址，不阻断请求。
pub fn inferred_base_url(state: &AppState, headers: &HeaderMap) -> Option<String> {
    public_base_url(state, headers).ok()
}

/// 永不失败的对外根地址，用于必须给出地址但不应因此报错的响应头。
///
/// Cargo 认证挑战里的 `login_url` 只是给客户端的登录提示：解析失败时宁可给出
/// 一个可能不准确的地址，也不能把本该是 401 的响应变成 500，因此这里兜底为
/// 请求头拼接（缺头时用 `http://localhost`），并记录告警。
pub fn fallback_base_url(config: &Config, headers: &HeaderMap) -> String {
    match resolve_base_url(config, headers) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error, "解析对外根地址失败，登录提示回落到请求头拼接");
            let scheme = header_str(headers, "x-forwarded-proto")
                .unwrap_or("http")
                .trim();
            let host = header_str(headers, "x-forwarded-host")
                .or_else(|| header_str(headers, "host"))
                .unwrap_or("localhost")
                .trim();
            format!("{scheme}://{host}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                HeaderName::from_bytes(name.as_bytes()).expect("测试头名必须合法"),
                (*value).parse().expect("测试头值必须合法"),
            );
        }
        headers
    }

    #[test]
    fn header_str_reads_value_and_rejects_unknown_name() {
        let headers = headers(&[("host", "mirror.example.com")]);
        assert_eq!(header_str(&headers, "host"), Some("mirror.example.com"));
        assert_eq!(header_str(&headers, "x-missing"), None);
        assert_eq!(header_str(&headers, "not a header name"), None);
    }

    #[test]
    fn header_str_ignores_non_utf8_value() {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("x-forwarded-host"),
            axum::http::HeaderValue::from_bytes(&[0xff, 0xfe]).expect("字节序列作为头值合法"),
        );
        assert_eq!(header_str(&headers, "x-forwarded-host"), None);
    }

    #[test]
    fn public_base_url_prefers_configured_value() {
        let mut config = Config::default();
        config.server.public_base_url = Some("https://mirror.example.com/".to_owned());
        let headers = headers(&[("host", "internal.local:8080")]);
        assert_eq!(
            public_base_url_with(&config, &headers),
            "https://mirror.example.com"
        );
    }

    #[test]
    fn public_base_url_ignores_forwarded_headers_when_disabled() {
        let mut config = Config::default();
        config.server.forward_headers = false;
        let headers = headers(&[
            ("host", "internal.local:8080"),
            ("x-forwarded-host", "public.example.com"),
            ("x-forwarded-proto", "https"),
        ]);
        assert_eq!(
            public_base_url_with(&config, &headers),
            "http://internal.local:8080"
        );
    }

    #[test]
    fn public_base_url_uses_forwarded_headers_when_enabled() {
        let mut config = Config::default();
        config.server.forward_headers = true;
        let headers = headers(&[
            ("host", "internal.local:8080"),
            ("x-forwarded-host", "public.example.com"),
            ("x-forwarded-proto", "https"),
        ]);
        assert_eq!(
            public_base_url_with(&config, &headers),
            "https://public.example.com"
        );
    }

    #[test]
    fn public_base_url_reports_missing_host() {
        let config = Config::default();
        assert!(resolve_base_url(&config, &HeaderMap::new()).is_err());
    }

    #[test]
    fn fallback_base_url_never_fails() {
        let config = Config::default();
        assert_eq!(
            fallback_base_url(&config, &HeaderMap::new()),
            "http://localhost"
        );
        let headers = headers(&[("host", "internal.local:8080")]);
        assert_eq!(
            fallback_base_url(&config, &headers),
            "http://internal.local:8080"
        );
    }

    #[test]
    fn inferred_base_url_is_none_when_unresolvable() {
        let state = AppState::new(Config::default());
        assert_eq!(inferred_base_url(&state, &HeaderMap::new()), None);
        let headers = headers(&[("host", "localhost")]);
        assert_eq!(
            inferred_base_url(&state, &headers).as_deref(),
            Some("http://localhost")
        );
    }

    /// 测试里直接调 `resolve_base_url` 并断言成功值。
    fn public_base_url_with(config: &Config, headers: &HeaderMap) -> String {
        resolve_base_url(config, headers).expect("测试期望地址可解析")
    }
}
