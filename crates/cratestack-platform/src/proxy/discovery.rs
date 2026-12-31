//! 代理上游发现：地址归一化与端点推断。
//!
//! 语义：先按内置预设匹配主机，
//! 未命中则读取 Cargo sparse index 的 config.json 推导，最后回退到通用路径约定。

use std::sync::Arc;
use std::time::Duration;

use cratestack_common::{AppError, ErrorCode};
use url::Url;

use super::model::{
    ProxyDiscoveryConfidence, ProxyDiscoverySource, ProxyUpstreamDiscoveryView,
    ProxyUpstreamEndpointView,
};
use super::preset::{ProxyPresetRegistry, ProxyUpstreamPreset};

/// Cargo sparse index 配置文件名。
const CARGO_CONFIG_PATH: &str = "config.json";
/// 读取 config.json 的字节上限。
const MAX_CONFIG_BYTES: usize = 64 * 1024;
/// 发现请求的连接超时。
const DISCOVERY_CONNECT_TIMEOUT_MS: u64 = 3_000;
/// 发现请求的总超时。
const DISCOVERY_TIMEOUT_MS: u64 = 5_000;
/// 发现请求的 User-Agent。
const DISCOVERY_USER_AGENT: &str = "cratestack-discovery";

/// 端点后缀，按长度降序匹配。
const ENDPOINT_SUFFIXES: &[&str] = &[
    "/repository/rust/crates.io-index",
    "/crates.io/api/v1/crates",
    "/crates/api/v1/crates",
    "/crates.io-index",
    "/rust-static",
    "/api/v1/crates",
    "/config.json",
    "/index",
];

/// 尝试读取 Cargo index 配置的相对路径。
const CARGO_INDEX_PATHS: &[&str] = &["index/", "crates.io-index/"];

/// Cargo crate 下载模板后缀白名单。
const CRATE_TEMPLATE_SUFFIXES: &[&str] = &[
    "/{crate}/{version}/download",
    "/{crate}/{crate}-{version}.crate",
];

/// 上游发现器。
#[derive(Debug, Clone)]
pub struct UpstreamDiscovery {
    client: reqwest::Client,
    presets: Arc<ProxyPresetRegistry>,
}

impl UpstreamDiscovery {
    /// 构造发现器，使用进程级默认预设注册表。
    pub fn new() -> Result<Self, AppError> {
        Self::with_presets(Arc::new(ProxyPresetRegistry::builtin()))
    }

    /// 构造发现器，使用指定预设注册表。
    pub fn with_presets(presets: Arc<ProxyPresetRegistry>) -> Result<Self, AppError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(DISCOVERY_CONNECT_TIMEOUT_MS))
            .timeout(Duration::from_millis(DISCOVERY_TIMEOUT_MS))
            .redirect(reqwest::redirect::Policy::limited(3))
            .user_agent(DISCOVERY_USER_AGENT)
            .build()
            .map_err(|error| {
                AppError::with_message(ErrorCode::InternalError, "构造上游发现客户端失败")
                    .with_source(error)
            })?;
        Ok(Self { client, presets })
    }

    /// 发现上游端点。
    pub async fn discover(&self, raw_url: &str) -> Result<ProxyUpstreamDiscoveryView, AppError> {
        let base_url = normalize_base_url(raw_url)?;
        let parsed = Url::parse(&base_url).map_err(|_| {
            AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "代理上游 URL 不合法")
        })?;
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let origin = origin_of(&parsed);
        match self.presets.find(&host) {
            Some(found) => Ok(preset_result(found, &origin)),
            None => Ok(self.conventional_result(&base_url).await),
        }
    }

    /// 通用路径推断：尝试读取 config.json，失败则回退约定路径。
    async fn conventional_result(&self, base_url: &str) -> ProxyUpstreamDiscoveryView {
        let mut warnings: Vec<String> = Vec::new();
        let mut verified = false;
        let mut index_url = format!("{}/index/", base_url.trim_end_matches('/'));
        let mut crates_url = format!("{}/api/v1/crates", base_url.trim_end_matches('/'));

        for path in CARGO_INDEX_PATHS {
            let candidate = format!("{}/{}", base_url.trim_end_matches('/'), path);
            if let Some(download) = self.read_cargo_download_url(&candidate).await {
                index_url = candidate;
                crates_url = download;
                verified = true;
                break;
            }
        }
        if !verified {
            warnings
                .push("无法读取 Cargo index config.json，Cargo 包地址按通用路径推断".to_owned());
        }
        warnings.push("rustup 端点按通用路径推断，请在保存前确认上游目录结构".to_owned());

        let endpoints = vec![
            endpoint(1, &index_url),
            endpoint(2, &crates_url),
            endpoint(3, base_url),
            endpoint(4, &format!("{}/rustup", base_url.trim_end_matches('/'))),
        ];
        let (source, confidence) = if verified {
            (
                ProxyDiscoverySource::CargoConfig,
                ProxyDiscoveryConfidence::Medium,
            )
        } else {
            (
                ProxyDiscoverySource::Convention,
                ProxyDiscoveryConfidence::Low,
            )
        };
        ProxyUpstreamDiscoveryView {
            upstream_base_url: base_url.to_owned(),
            source: source as i32,
            confidence: confidence as i32,
            endpoints,
            warnings,
        }
    }

    /// 读取 Cargo index 的 config.json 并归一化 dl 字段。
    async fn read_cargo_download_url(&self, index_url: &str) -> Option<String> {
        let config_url = format!("{}/{}", index_url.trim_end_matches('/'), CARGO_CONFIG_PATH);
        let response = self.client.get(&config_url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let mut buffer: Vec<u8> = Vec::new();
        let mut response = response;
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => return None,
            };
            if buffer.len() + chunk.len() > MAX_CONFIG_BYTES {
                return None;
            }
            buffer.extend_from_slice(&chunk);
        }
        let template = parse_cargo_download_template(&buffer)?;
        normalize_cargo_download_url(&config_url, &template)
    }
}

/// Cargo sparse index config.json 中本模块关心的字段；未知字段保持忽略。
#[derive(serde::Deserialize)]
struct CargoIndexConfig {
    dl: Option<String>,
}

/// 从 Cargo sparse index 的 config.json 正文提取非空下载模板。
fn parse_cargo_download_template(body: &[u8]) -> Option<String> {
    let parsed: CargoIndexConfig = serde_json::from_slice(body).ok()?;
    let template = parsed.dl?.trim().to_owned();
    if template.is_empty() {
        None
    } else {
        Some(template)
    }
}

/// 预设命中结果。
fn preset_result(found: &ProxyUpstreamPreset, origin: &str) -> ProxyUpstreamDiscoveryView {
    let mut warnings: Vec<String> = found
        .warnings
        .iter()
        .map(|item| (*item).to_owned())
        .collect();
    let mut endpoints: Vec<ProxyUpstreamEndpointView> = Vec::with_capacity(4);

    for (kind, template) in [
        (1, found.cargo_index_url.as_str()),
        (3, found.rustup_dist_url.as_str()),
        (4, found.rustup_update_url.as_str()),
    ] {
        if template.is_empty() {
            continue;
        }
        endpoints.push(endpoint(kind, &template.replace("{origin}", origin)));
    }
    if !found.cargo_crates_url.is_empty() {
        let replaced = found.cargo_crates_url.replace("{origin}", origin);
        match normalize_cargo_crates_url(&replaced) {
            Some(url) => endpoints.push(endpoint(2, &url)),
            None => warnings
                .push("预设的 Cargo crate 下载模板不受支持，请手动填写下载根地址".to_owned()),
        }
    }
    endpoints.sort_by_key(|item| item.kind);

    ProxyUpstreamDiscoveryView {
        upstream_base_url: origin.to_owned(),
        source: ProxyDiscoverySource::Preset as i32,
        confidence: ProxyDiscoveryConfidence::High as i32,
        endpoints,
        warnings,
    }
}

/// 构造端点视图。
fn endpoint(kind: i32, url: &str) -> ProxyUpstreamEndpointView {
    ProxyUpstreamEndpointView {
        kind,
        url: url.to_owned(),
    }
}

/// 归一化镜像基础地址：去 sparse+ 前缀、补协议、剥离端点后缀。
pub fn normalize_base_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "镜像地址不能为空",
        ));
    }
    let without_prefix = strip_sparse_prefix(trimmed);
    let candidate = if without_prefix.contains("://") {
        without_prefix.to_owned()
    } else {
        format!("https://{without_prefix}")
    };
    let parsed = Url::parse(&candidate).map_err(invalid_upstream)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().unwrap_or_default().is_empty()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid_upstream(()));
    }
    let stripped = strip_endpoint_suffixes(parsed.path());
    let path = strip_trailing_slashes(&stripped);
    let path = if path == "/" { "" } else { &path };
    Ok(format!("{}{}", origin_of(&parsed), path))
}

/// 归一化 Cargo crate 下载根地址。
pub fn normalize_cargo_crates_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let template_start = template_start_index(trimmed);
    let prefix = match template_start {
        Some(index) => &trimmed[..index],
        None => trimmed,
    };
    if let Some(index) = template_start {
        let suffix = &trimmed[index..];
        if !CRATE_TEMPLATE_SUFFIXES.contains(&suffix) {
            return None;
        }
    }
    let parsed = Url::parse(prefix).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().unwrap_or_default().is_empty()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    Some(trimmed.trim_end_matches('/').to_owned())
}

/// 由 config.json 的 dl 模板推导 crate 下载根地址。
pub fn normalize_cargo_download_url(config_url: &str, template: &str) -> Option<String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return None;
    }
    let template_start = template_start_index(trimmed)?;
    let prefix = &trimmed[..template_start];
    let suffix = &trimmed[template_start..];
    let absolute = if prefix.starts_with("http://") || prefix.starts_with("https://") {
        prefix.to_owned()
    } else {
        let base = Url::parse(config_url).ok()?;
        base.join(prefix).ok()?.to_string()
    };
    normalize_cargo_crates_url(&format!("{absolute}{suffix}"))
}

/// 模板起点：首个左花括号位置；若其前一位是斜杠则前移一位，以保留路径分隔符。
fn template_start_index(raw: &str) -> Option<usize> {
    let index = raw.find('{')?;
    if index > 0 && raw.as_bytes().get(index - 1) == Some(&b'/') {
        Some(index - 1)
    } else {
        Some(index)
    }
}

/// 取源站根：协议 + 主机（含端口，由 url 库处理 IPv6 与默认端口）。
pub fn origin_of(parsed: &Url) -> String {
    parsed.origin().ascii_serialization()
}

/// 去掉大小写不敏感的 sparse+ 前缀。
fn strip_sparse_prefix(raw: &str) -> &str {
    raw.get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("sparse+"))
        .map_or(raw, |_| &raw[7..])
}

/// 剥离已知端点后缀。
fn strip_endpoint_suffixes(path: &str) -> String {
    let mut current = strip_trailing_slashes(path);
    loop {
        let mut changed = false;
        for suffix in ENDPOINT_SUFFIXES {
            if current.ends_with(suffix) {
                current.truncate(current.len() - suffix.len());
                current = strip_trailing_slashes(&current);
                changed = true;
                break;
            }
        }
        if !changed {
            return current;
        }
    }
}

/// 去尾部斜杠，保留根路径。
fn strip_trailing_slashes(path: &str) -> String {
    if path.len() <= 1 {
        return path.to_owned();
    }
    path.trim_end_matches('/').to_owned()
}

/// 构造上游地址非法错误。
fn invalid_upstream<T>(_: T) -> AppError {
    AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "代理上游 URL 不合法")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_strips_endpoint_suffixes() {
        assert_eq!(
            normalize_base_url("https://rsproxy.cn/index/")
                .ok()
                .as_deref(),
            Some("https://rsproxy.cn")
        );
        assert_eq!(
            normalize_base_url("sparse+https://index.crates.io/config.json")
                .ok()
                .as_deref(),
            Some("https://index.crates.io")
        );
        assert_eq!(
            normalize_base_url("mirrors.tuna.tsinghua.edu.cn/crates.io-index/")
                .ok()
                .as_deref(),
            Some("https://mirrors.tuna.tsinghua.edu.cn")
        );
    }

    #[test]
    fn sparse_prefix_strips_without_splitting_utf8() {
        assert_eq!(strip_sparse_prefix("中文前缀"), "中文前缀");
        assert_eq!(
            strip_sparse_prefix("SPARSE+https://mirror.local/index"),
            "https://mirror.local/index"
        );
        assert_eq!(strip_sparse_prefix("sparse+"), "");
    }

    #[test]
    fn origin_serializes_ipv6_and_port_via_url_crate() {
        let parsed = Url::parse("https://[::1]:8443/mirror/").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(origin_of(&parsed), "https://[::1]:8443");
        assert_eq!(
            normalize_base_url("http://mirror.local:8080/index/")
                .ok()
                .as_deref(),
            Some("http://mirror.local:8080")
        );
    }

    #[test]
    fn base_url_rejects_credentials_and_query() {
        assert!(normalize_base_url("https://user:pass@mirror.local").is_err());
        assert!(normalize_base_url("https://mirror.local/?a=1").is_err());
        assert!(normalize_base_url("   ").is_err());
    }

    #[test]
    fn cargo_crates_url_accepts_only_supported_templates() {
        assert_eq!(
            normalize_cargo_crates_url(
                "https://mirror.local/crates/{crate}/{crate}-{version}.crate"
            )
            .as_deref(),
            Some("https://mirror.local/crates/{crate}/{crate}-{version}.crate")
        );
        assert!(normalize_cargo_crates_url("https://mirror.local/crates/{crate}/bad").is_none());
        assert_eq!(
            normalize_cargo_crates_url("https://mirror.local/api/v1/crates/").as_deref(),
            Some("https://mirror.local/api/v1/crates")
        );
    }

    #[test]
    fn download_template_resolves_relative_prefix() {
        assert_eq!(
            normalize_cargo_download_url(
                "https://mirror.local/index/config.json",
                "api/v1/crates/{crate}/{version}/download"
            )
            .as_deref(),
            Some("https://mirror.local/index/api/v1/crates/{crate}/{version}/download")
        );
    }

    #[test]
    fn config_parser_reads_dl_and_ignores_unknown_fields() {
        assert_eq!(
            parse_cargo_download_template(
                br#"{"dl":" https://mirror.local/api/v1/crates ","api":null}"#
            )
            .as_deref(),
            Some("https://mirror.local/api/v1/crates")
        );
        assert!(parse_cargo_download_template(br#"{"dl":""}"#).is_none());
        assert!(parse_cargo_download_template(br#"{"api":null}"#).is_none());
        assert!(parse_cargo_download_template(b"{not-json").is_none());
    }
}
