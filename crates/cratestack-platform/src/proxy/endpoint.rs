//! 代理端点解析与缓存策略。
//!
//! `ProxyCacheNamespace`、`ProxyCacheEntryState`、
//! `ProxyCachePolicy`、`ProxyCachePolicyResolver`、`ProxyCacheSourceFingerprint` 与
//! `ProxyFetchSupport` 中的超时/重试换算。

use std::path::{Component, Path, PathBuf};

use cratestack_common::{
    AppError, ErrorCode, normalize_platform_relative_path, validate_relative_path,
};
use cratestack_config::ProxyCacheConfig;
use cratestack_infra::entity::{proxy_repository, repository_proxy_binding};
use sha2::{Digest, Sha256};

use super::model::{ProxyEndpointKind, ProxyProtocolSet, ProxyProtocolType};
use super::support;

/// 不可变缓存的 TTL：36500 天，单位毫秒。
const IMMUTABLE_TTL_MS: u64 = 36_500 * 24 * 60 * 60 * 1_000;
/// TTL 未配置时的回退值：5 分钟。
const DEFAULT_TTL_MS: u64 = 300_000;
/// 默认响应超时毫秒。
const DEFAULT_RESPONSE_TIMEOUT_MS: i32 = 30_000;
/// 默认读取超时毫秒。
const DEFAULT_READ_TIMEOUT_MS: i32 = 30_000;
/// 默认重试退避毫秒。
const DEFAULT_RETRY_BACKOFF_MS: i32 = 500;

/// 生效的代理端点。
///
/// 字段顺序`EffectiveProxyEndpoint`；代理仓库缺失、禁用或协议不匹配时，
/// 除 `repository_code`、`endpoint_kind`、`proxy_repository_id` 外全部为空。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveProxyEndpoint {
    /// 本地仓库编码。
    pub repository_code: String,
    /// 代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 代理仓库编码。
    pub proxy_code: Option<String>,
    /// 端点类型稳定 code。
    pub endpoint_kind: i32,
    /// 上游根地址。
    pub upstream_root: Option<String>,
    /// 连接超时毫秒。
    pub connect_timeout_ms: Option<i32>,
    /// 读取超时毫秒。
    pub read_timeout_ms: Option<i32>,
    /// 响应超时毫秒。
    pub response_timeout_ms: Option<i32>,
    /// 下载空闲超时毫秒。
    pub download_idle_timeout_ms: Option<i32>,
    /// 下载总超时毫秒，为空表示不限制。
    pub download_total_timeout_ms: Option<i32>,
    /// 失败重试次数。
    pub retry_count: Option<i32>,
    /// 重试退避毫秒。
    pub retry_backoff_ms: Option<i32>,
    /// 最大重定向次数。
    pub max_redirects: Option<i32>,
    /// 最大并发下载数。
    pub max_concurrent_downloads: Option<i32>,
    /// HTTP 代理地址。
    pub http_proxy_url: Option<String>,
    /// 是否校验 TLS 证书。
    pub tls_verify: Option<bool>,
    /// User-Agent。
    pub user_agent: Option<String>,
    /// 绑定优先级。
    pub binding_priority: Option<i32>,
}

impl EffectiveProxyEndpoint {
    /// 端点类型。
    pub fn kind(&self) -> Option<ProxyEndpointKind> {
        ProxyEndpointKind::from_code(self.endpoint_kind).ok()
    }

    /// 上游根地址（去空白，空串视为未配置）。
    pub fn root(&self) -> Option<&str> {
        self.upstream_root
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// 该端点是否可用于回源。
    pub fn usable(&self) -> bool {
        self.root().is_some()
    }

    /// 响应超时毫秒：取响应超时与读取超时的较小值。
    pub fn response_timeout(&self) -> i32 {
        positive(self.response_timeout_ms, DEFAULT_RESPONSE_TIMEOUT_MS)
            .min(positive(self.read_timeout_ms, DEFAULT_RESPONSE_TIMEOUT_MS))
    }

    /// 读取超时毫秒。
    pub fn read_timeout(&self) -> i32 {
        positive(self.read_timeout_ms, DEFAULT_READ_TIMEOUT_MS)
    }

    /// 下载空闲超时毫秒。
    pub fn download_idle_timeout(&self) -> i32 {
        positive(
            self.download_idle_timeout_ms,
            positive(self.read_timeout_ms, DEFAULT_READ_TIMEOUT_MS),
        )
    }

    /// 下载总超时毫秒，None 表示不限制。
    pub fn download_total_timeout(&self) -> Option<i32> {
        self.download_total_timeout_ms.filter(|value| *value > 0)
    }

    /// 总尝试次数：重试次数 + 1。
    pub fn retry_attempts(&self) -> i32 {
        self.retry_count.unwrap_or(0).max(0) + 1
    }

    /// 单次重试前的退避毫秒。
    pub fn retry_backoff(&self) -> i32 {
        self.retry_backoff_ms
            .unwrap_or(DEFAULT_RETRY_BACKOFF_MS)
            .max(0)
    }

    /// 最大重定向次数。
    pub fn max_redirects(&self) -> i32 {
        self.max_redirects
            .unwrap_or(support::DEFAULT_MAX_REDIRECTS)
            .max(0)
    }

    /// 连接超时毫秒。
    pub fn connect_timeout(&self) -> i32 {
        positive(self.connect_timeout_ms, support::DEFAULT_CONNECT_TIMEOUT_MS)
    }

    /// 端点协议。
    pub fn protocol(&self) -> ProxyProtocolType {
        match ProxyEndpointKind::from_code(self.endpoint_kind) {
            Ok(kind) => kind.protocol(),
            Err(_) => ProxyProtocolType::Cargo,
        }
    }
}

/// 由代理仓库与绑定组装生效端点。
pub fn endpoint_of(
    repository_code: &str,
    kind: ProxyEndpointKind,
    binding: &repository_proxy_binding::Model,
    proxy: Option<&proxy_repository::Model>,
) -> EffectiveProxyEndpoint {
    let mut endpoint = EffectiveProxyEndpoint {
        repository_code: repository_code.to_owned(),
        proxy_repository_id: Some(binding.proxy_repository_id),
        endpoint_kind: kind.code(),
        binding_priority: Some(binding.priority),
        ..Default::default()
    };
    let Some(proxy) = proxy else {
        return endpoint;
    };
    if !proxy.enabled || !ProxyProtocolSet::parse(&proxy.protocol_types).contains(kind.protocol()) {
        return endpoint;
    }
    let Some(root) = support::endpoint_upstream_root(proxy, kind) else {
        return endpoint;
    };
    endpoint.proxy_code = Some(proxy.code.clone());
    endpoint.upstream_root = Some(root);
    endpoint.connect_timeout_ms = proxy.connect_timeout_ms;
    endpoint.read_timeout_ms = proxy.read_timeout_ms;
    endpoint.response_timeout_ms = proxy.response_timeout_ms;
    endpoint.download_idle_timeout_ms = proxy.download_idle_timeout_ms;
    endpoint.download_total_timeout_ms = proxy.download_total_timeout_ms;
    endpoint.retry_count = proxy.retry_count;
    endpoint.retry_backoff_ms = proxy.retry_backoff_ms;
    endpoint.max_redirects = proxy.max_redirects;
    endpoint.max_concurrent_downloads = proxy.max_concurrent_downloads;
    endpoint.http_proxy_url = proxy.http_proxy_url.clone();
    endpoint.tls_verify = proxy.tls_verify;
    // 部分国内镜像对没有 User-Agent 的请求直接返回 403，因此这里统一回落到
    // 默认值，保证所有上游客户端都带上标识。
    endpoint.user_agent = Some(
        proxy
            .user_agent
            .clone()
            .unwrap_or_else(|| support::DEFAULT_USER_AGENT.to_owned()),
    );
    endpoint
}

/// 过滤出可用的端点。
pub fn usable_endpoints(endpoints: &[EffectiveProxyEndpoint]) -> Vec<&EffectiveProxyEndpoint> {
    endpoints.iter().filter(|row| row.usable()).collect()
}

/// 代理缓存命名空间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyCacheNamespace {
    /// 通用缓存。
    Generic,
    /// Cargo sparse index。
    CargoIndex,
    /// Cargo crate 文件。
    CargoCrate,
    /// rustup dist。
    RustupDist,
    /// rustup update。
    RustupUpdate,
    /// rustup manifest。
    RustupManifest,
}

impl ProxyCacheNamespace {
    /// 稳定协议值：generic=1、cargo_index=2、cargo_crate=3、rustup_dist=4、rustup_update=5、rustup_manifest=6。
    pub const fn code(self) -> i32 {
        match self {
            Self::Generic => 1,
            Self::CargoIndex => 2,
            Self::CargoCrate => 3,
            Self::RustupDist => 4,
            Self::RustupUpdate => 5,
            Self::RustupManifest => 6,
        }
    }

    /// 由稳定 code 解析，未知值返回 PROXY_PATH_INVALID。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::Generic),
            2 => Ok(Self::CargoIndex),
            3 => Ok(Self::CargoCrate),
            4 => Ok(Self::RustupDist),
            5 => Ok(Self::RustupUpdate),
            6 => Ok(Self::RustupManifest),
            _ => Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("未知代理缓存命名空间 code: {code}"),
            )),
        }
    }

    /// 命名空间标识，用于缓存键与日志。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::CargoIndex => "cargo-index",
            Self::CargoCrate => "cargo-crate",
            Self::RustupDist => "rustup-dist",
            Self::RustupUpdate => "rustup-update",
            Self::RustupManifest => "rustup-manifest",
        }
    }
}

/// 代理缓存条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyCacheEntryState {
    /// 可用。
    Ready,
    /// 已过期但可降级返回。
    Stale,
    /// 重新验证中。
    Revalidating,
    /// 不可用。
    Invalid,
}

impl ProxyCacheEntryState {
    /// 稳定协议值：ready=1、stale=2、revalidating=3、invalid=4。
    pub const fn code(self) -> i32 {
        match self {
            Self::Ready => 1,
            Self::Stale => 2,
            Self::Revalidating => 3,
            Self::Invalid => 4,
        }
    }

    /// 由稳定 code 解析，未知值返回 None。
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(Self::Ready),
            2 => Some(Self::Stale),
            3 => Some(Self::Revalidating),
            4 => Some(Self::Invalid),
            _ => None,
        }
    }
}

/// 代理缓存策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProxyCachePolicy {
    /// 新鲜期毫秒。
    pub ttl_ms: u64,
    /// 过期后可降级返回的时长毫秒。
    pub stale_ttl_ms: u64,
    /// 是否内容不可变。
    pub immutable: bool,
    /// 是否过期后台刷新并先返回旧内容。
    pub stale_while_revalidate: bool,
    /// 是否绑定上游来源指纹。
    pub source_bound: bool,
}

impl ProxyCachePolicy {
    /// 按命名空间解析策略。
    pub fn resolve(namespace: ProxyCacheNamespace, config: &ProxyCacheConfig) -> Self {
        let swr = config.stale_while_revalidate;
        match namespace {
            ProxyCacheNamespace::CargoIndex => Self {
                ttl_ms: ttl(config.cargo_index_ttl_ms),
                stale_ttl_ms: config.cargo_index_stale_ttl_ms,
                immutable: false,
                stale_while_revalidate: swr,
                source_bound: true,
            },
            ProxyCacheNamespace::CargoCrate => Self::immutable(),
            ProxyCacheNamespace::RustupDist => Self::immutable(),
            ProxyCacheNamespace::RustupUpdate => Self {
                ttl_ms: ttl(config.rustup_update_ttl_ms),
                stale_ttl_ms: config.rustup_update_stale_ttl_ms,
                immutable: false,
                stale_while_revalidate: swr,
                source_bound: true,
            },
            ProxyCacheNamespace::RustupManifest => Self {
                ttl_ms: ttl(config.rustup_manifest_ttl_ms),
                stale_ttl_ms: config.rustup_manifest_stale_ttl_ms,
                immutable: false,
                stale_while_revalidate: swr,
                source_bound: true,
            },
            ProxyCacheNamespace::Generic => Self {
                ttl_ms: ttl(config.generic_ttl_ms),
                stale_ttl_ms: config.generic_stale_ttl_ms,
                immutable: true,
                stale_while_revalidate: false,
                source_bound: false,
            },
        }
    }

    /// 不可变策略。
    const fn immutable() -> Self {
        Self {
            ttl_ms: IMMUTABLE_TTL_MS,
            stale_ttl_ms: 0,
            immutable: true,
            stale_while_revalidate: false,
            source_bound: false,
        }
    }
}

/// 上游来源指纹：端点标识按序拼接后取 SHA-256。
pub fn source_fingerprint(endpoints: &[EffectiveProxyEndpoint]) -> String {
    if endpoints.is_empty() {
        return "empty".to_owned();
    }
    let mut hasher = Sha256::new();
    for endpoint in endpoints {
        let line = format!(
            "{}|{}|{}|{}|{}\n",
            endpoint.proxy_repository_id.unwrap_or_default(),
            endpoint.proxy_code.as_deref().unwrap_or_default(),
            endpoint.endpoint_kind,
            endpoint.binding_priority.unwrap_or_default(),
            endpoint.root().unwrap_or_default(),
        );
        hasher.update(line.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// 代理缓存请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyCacheRequest {
    /// 命名空间。
    pub namespace: ProxyCacheNamespace,
    /// 仓库编码，空白归一为 default。
    pub repository_code: String,
    /// 缓存根目录（相对存储根）。
    pub cache_root: PathBuf,
    /// 缓存相对路径。
    pub cache_path: PathBuf,
    /// 内容类型。
    pub content_type: String,
    /// 期望大小。
    pub expected_size: Option<u64>,
    /// 期望 SHA-256。
    pub expected_sha256: Option<String>,
    /// 上游相对路径覆盖值；为空时按缓存路径推导。
    pub upstream_path: Option<String>,
}

impl ProxyCacheRequest {
    /// 构造请求并规整字段。
    pub fn new(
        namespace: ProxyCacheNamespace,
        repository_code: &str,
        cache_root: impl Into<PathBuf>,
        cache_path: impl Into<PathBuf>,
        content_type: Option<&str>,
    ) -> Result<Self, AppError> {
        let cache_path = cache_path.into();
        if cache_path.as_os_str().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportRegistryLimitExceeded,
                "代理缓存路径不能为空",
            ));
        }
        let cache_path = normalize_relative(&cache_path)?;
        let content_type = content_type
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("application/octet-stream")
            .to_owned();
        Ok(Self {
            namespace,
            repository_code: normalize_repository_code(repository_code),
            cache_root: cache_root.into(),
            cache_path,
            content_type,
            expected_size: None,
            expected_sha256: None,
            upstream_path: None,
        })
    }

    /// 指定上游相对路径，用于缓存路径与上游路径不一致的场景（如 rustup dist）。
    pub fn with_upstream_path(mut self, upstream_path: impl Into<String>) -> Self {
        let value = upstream_path.into();
        let trimmed = value.trim().trim_start_matches('/').to_owned();
        self.upstream_path = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }

    /// 设置期望大小与摘要。
    pub fn with_expectations(mut self, size: Option<u64>, sha256: Option<&str>) -> Self {
        self.expected_size = size;
        self.expected_sha256 = sha256.and_then(normalize_sha256);
        self
    }

    /// 缓存相对路径：缓存根 + 缓存路径。
    pub fn cache_relative_path(&self) -> PathBuf {
        self.cache_root.join(&self.cache_path)
    }

    /// 缓存键：缓存相对路径正斜杠化。
    pub fn cache_key(&self) -> String {
        to_slash(&self.cache_relative_path())
    }

    /// 缓存策略。
    pub fn policy(&self, config: &ProxyCacheConfig) -> ProxyCachePolicy {
        ProxyCachePolicy::resolve(self.namespace, config)
    }
}

/// 规整仓库编码：空白转 default，其余去空白并小写。
pub fn normalize_repository_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "default".to_owned()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

/// 路径正斜杠化。
pub fn to_slash(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// 非正数回退默认值。
pub fn positive(value: Option<i32>, default: i32) -> i32 {
    match value {
        Some(number) if number > 0 => number,
        _ => default,
    }
}

/// TTL 规整：0 回退 5 分钟。
fn ttl(value: u64) -> u64 {
    if value == 0 { DEFAULT_TTL_MS } else { value }
}

/// 归一相对路径：拒绝绝对路径、上级目录引用与空路径。
fn normalize_relative(path: &Path) -> Result<PathBuf, AppError> {
    validate_relative_path(path).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("代理缓存路径不合法: {error}"),
        )
        .with_source(error)
    })?;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        if let Component::Normal(part) = component {
            normalized.push(part);
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            "代理缓存路径不能为空",
        ));
    }
    Ok(normalize_platform_relative_path(&normalized))
}

/// 归一 SHA-256：仅接受 64 位小写十六进制。
fn normalize_sha256(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if hex::decode(&trimmed).is_ok_and(|bytes| bytes.len() == 32) {
        Some(trimmed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(root: &str, code: &str, priority: i32) -> EffectiveProxyEndpoint {
        EffectiveProxyEndpoint {
            repository_code: "hosted".to_owned(),
            proxy_repository_id: Some(1),
            proxy_code: Some(code.to_owned()),
            endpoint_kind: ProxyEndpointKind::CargoIndex.code(),
            upstream_root: Some(root.to_owned()),
            binding_priority: Some(priority),
            ..Default::default()
        }
    }

    #[test]
    fn fingerprint_changes_with_endpoint_order() {
        let first = endpoint("https://a/index", "a", 1);
        let second = endpoint("https://b/index", "b", 2);
        let forward = source_fingerprint(&[first.clone(), second.clone()]);
        let reverse = source_fingerprint(&[second, first]);
        assert_ne!(forward, reverse);
        assert_eq!(source_fingerprint(&[]), "empty");
        assert_eq!(forward.len(), 64);
    }

    #[test]
    fn immutable_namespaces_have_long_ttl() {
        let config = ProxyCacheConfig::default();
        let policy = ProxyCachePolicy::resolve(ProxyCacheNamespace::CargoCrate, &config);
        assert!(policy.immutable);
        assert_eq!(policy.ttl_ms, IMMUTABLE_TTL_MS);
        assert_eq!(policy.stale_ttl_ms, 0);
    }

    #[test]
    fn cargo_index_policy_is_source_bound() {
        let config = ProxyCacheConfig::default();
        let policy = ProxyCachePolicy::resolve(ProxyCacheNamespace::CargoIndex, &config);
        assert!(!policy.immutable);
        assert!(policy.source_bound);
        assert_eq!(policy.ttl_ms, config.cargo_index_ttl_ms);
    }

    #[test]
    fn timeouts_follow_endpoint_values() {
        let mut row = endpoint("https://a/index", "a", 1);
        row.response_timeout_ms = Some(5_000);
        row.read_timeout_ms = Some(3_000);
        row.retry_count = Some(2);
        assert_eq!(row.response_timeout(), 3_000);
        assert_eq!(row.read_timeout(), 3_000);
        assert_eq!(row.retry_attempts(), 3);
        assert_eq!(row.download_total_timeout(), None);
    }

    #[test]
    fn cache_request_normalizes_fields() {
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::CargoIndex,
            " HOSTED ",
            "cargo/proxy-cache/hosted/index",
            "./config.json",
            None,
        )
        .expect("request");
        assert_eq!(request.repository_code, "hosted");
        assert_eq!(request.content_type, "application/octet-stream");
        assert_eq!(
            request.cache_key(),
            "cargo/proxy-cache/hosted/index/config.json"
        );
    }

    #[test]
    fn cache_request_rejects_parent_directory() {
        let error = ProxyCacheRequest::new(
            ProxyCacheNamespace::CargoIndex,
            "hosted",
            "cargo/proxy-cache/hosted/index",
            "../escape",
            None,
        )
        .expect_err("must reject");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn cache_request_rejects_windows_unsafe_segment() {
        for path in [
            "cargo/CON/index",
            "cargo/tail./a",
            "cargo/a:b",
            "cargo\\con",
        ] {
            let error = ProxyCacheRequest::new(
                ProxyCacheNamespace::CargoIndex,
                "hosted",
                "cargo/proxy-cache/hosted/index",
                path,
                None,
            )
            .expect_err("应拒绝 Windows 不安全路径");
            assert_eq!(
                error.code(),
                ErrorCode::CargoExportFileNameInvalid,
                "{path}"
            );
        }
    }

    #[test]
    fn cache_request_normalizes_case_on_windows_only() {
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::RustupDist,
            "hosted",
            "rustup/dist-cache",
            "Dist/Channel-Rust-Stable.TOML",
            None,
        )
        .expect("request")
        .with_upstream_path("Dist/Channel-Rust-Stable.TOML");
        if cfg!(windows) {
            assert_eq!(
                request.cache_path,
                PathBuf::from("dist").join("channel-rust-stable.toml")
            );
            assert_eq!(
                request.cache_key(),
                "rustup/dist-cache/dist/channel-rust-stable.toml"
            );
        } else {
            assert_eq!(
                request.cache_path,
                PathBuf::from("Dist").join("Channel-Rust-Stable.TOML")
            );
            assert_eq!(
                request.cache_key(),
                "rustup/dist-cache/Dist/Channel-Rust-Stable.TOML"
            );
        }
        assert_eq!(
            request.upstream_path.as_deref(),
            Some("Dist/Channel-Rust-Stable.TOML")
        );
    }
}
