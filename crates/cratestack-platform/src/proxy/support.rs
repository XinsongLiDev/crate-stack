//! 代理域支撑逻辑：默认值、URL 校验、端点映射与上游地址拼接。
//!
//! 语义 与 ProxyUrlCredentials。

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use percent_encoding::percent_decode_str;
use url::Url;

use super::discovery;
use super::model::{ProxyEndpointKind, ProxyFields, ProxyProtocolSet, ProxyProtocolType};

/// 默认连接超时毫秒。
pub const DEFAULT_CONNECT_TIMEOUT_MS: i32 = 10_000;
/// 默认响应超时毫秒。
pub const DEFAULT_RESPONSE_TIMEOUT_MS: i32 = 30_000;
/// 默认读取超时毫秒。
pub const DEFAULT_READ_TIMEOUT_MS: i32 = 30_000;
/// 默认下载空闲超时毫秒。
pub const DEFAULT_DOWNLOAD_IDLE_TIMEOUT_MS: i32 = 60_000;
/// 默认下载总超时毫秒；0 表示不限制单文件总时长，仅由读取空闲超时兜底。
pub const DEFAULT_DOWNLOAD_TOTAL_TIMEOUT_MS: i32 = 0;
/// 默认失败重试次数。
///
/// 语义是「同一个代理失败后再试几次」，配合 `retry_attempts()` 得到每个代理最多
/// `DEFAULT_RETRY_COUNT + 1 = 2` 次尝试，尽快切换到下一个代理以提高命中率；
/// 跨代理的轮询由调用方遍历端点负责。
pub const DEFAULT_RETRY_COUNT: i32 = 1;
/// 默认重试退避毫秒。
pub const DEFAULT_RETRY_BACKOFF_MS: i32 = 500;
/// 默认最大重定向次数。
pub const DEFAULT_MAX_REDIRECTS: i32 = 10;
/// 默认最大并发下载数。
pub const DEFAULT_MAX_CONCURRENT_DOWNLOADS: i32 = 64;
/// 默认 User-Agent。
///
/// 部分国内镜像（如 aliyun、cernet）对没有 User-Agent 的请求直接返回 403，
/// 因此所有访问上游的客户端都必须显式带上它，而不是依赖 reqwest 的默认行为
/// （reqwest 默认不发送 User-Agent）。
pub const DEFAULT_USER_AGENT: &str = concat!("cratestack/", env!("CARGO_PKG_VERSION"));

/// 超时字段上界。
const TIMEOUT_MAX_MS: i32 = 3_600_000;
/// 下载总超时上界。
const DOWNLOAD_TOTAL_MAX_MS: i32 = 86_400_000;
/// 重试次数上界。
const RETRY_COUNT_MAX: i32 = 10;
/// 重试退避上界。
const RETRY_BACKOFF_MAX_MS: i32 = 60_000;
/// 重定向上界。
const MAX_REDIRECTS_MAX: i32 = 20;
/// 并发下载上界。
const MAX_CONCURRENT_MAX: i32 = 128;
/// URL 字段最大长度。
pub const URL_MAX_LEN: usize = 1024;
/// User-Agent 最大长度。
pub const USER_AGENT_MAX_LEN: usize = 256;

/// Cargo crate 下载根地址以该后缀结尾时按 API 方式拼接。
const API_CRATES_SUFFIX: &str = "/api/v1/crates";
/// rustup dist 相对路径前缀。
const DIST_PREFIX: &str = "dist/";

/// 应用网络默认值：空白文本转 None，超时与重试缺省填默认值。
pub fn apply_network_defaults(fields: &mut ProxyFields) {
    fields.upstream_base_url = normalize(fields.upstream_base_url.as_deref());
    fields.cargo_index_url = normalize(fields.cargo_index_url.as_deref());
    fields.cargo_crates_url = normalize(fields.cargo_crates_url.as_deref())
        .map(|value| canonical_cargo_crates_url(&value));
    fields.rustup_dist_url = normalize(fields.rustup_dist_url.as_deref());
    fields.rustup_update_url = normalize(fields.rustup_update_url.as_deref());
    fields.http_proxy_url = normalize(fields.http_proxy_url.as_deref());
    fields.user_agent = Some(
        normalize(fields.user_agent.as_deref()).unwrap_or_else(|| DEFAULT_USER_AGENT.to_owned()),
    );
    fields.connect_timeout_ms = Some(
        fields
            .connect_timeout_ms
            .unwrap_or(DEFAULT_CONNECT_TIMEOUT_MS),
    );
    fields.read_timeout_ms = Some(fields.read_timeout_ms.unwrap_or(DEFAULT_READ_TIMEOUT_MS));
    fields.response_timeout_ms = Some(
        fields
            .response_timeout_ms
            .unwrap_or(DEFAULT_RESPONSE_TIMEOUT_MS),
    );
    fields.download_idle_timeout_ms = Some(
        fields
            .download_idle_timeout_ms
            .unwrap_or(DEFAULT_DOWNLOAD_IDLE_TIMEOUT_MS),
    );
    fields.download_total_timeout_ms = Some(
        fields
            .download_total_timeout_ms
            .unwrap_or(DEFAULT_DOWNLOAD_TOTAL_TIMEOUT_MS),
    );
    fields.retry_count = Some(fields.retry_count.unwrap_or(DEFAULT_RETRY_COUNT));
    fields.retry_backoff_ms = Some(fields.retry_backoff_ms.unwrap_or(DEFAULT_RETRY_BACKOFF_MS));
    fields.max_redirects = Some(fields.max_redirects.unwrap_or(DEFAULT_MAX_REDIRECTS));
    fields.max_concurrent_downloads = Some(
        fields
            .max_concurrent_downloads
            .unwrap_or(DEFAULT_MAX_CONCURRENT_DOWNLOADS),
    );
    fields.tls_verify = Some(fields.tls_verify.unwrap_or(true));
}

/// 校验代理字段的取值范围与长度。
pub fn validate_fields(fields: &ProxyFields) -> Result<(), AppError> {
    let name = fields.name.trim();
    if name.is_empty() {
        return Err(validation("代理仓库名称不能为空"));
    }
    if name.chars().count() > 256 {
        return Err(validation("代理仓库名称长度不能超过 256"));
    }
    for value in [
        fields.upstream_base_url.as_deref(),
        fields.cargo_index_url.as_deref(),
        fields.cargo_crates_url.as_deref(),
        fields.rustup_dist_url.as_deref(),
        fields.rustup_update_url.as_deref(),
        fields.http_proxy_url.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if value.chars().count() > URL_MAX_LEN {
            return Err(validation(format!(
                "代理仓库地址长度不能超过 {URL_MAX_LEN}"
            )));
        }
    }
    if let Some(agent) = fields.user_agent.as_deref()
        && agent.chars().count() > USER_AGENT_MAX_LEN
    {
        return Err(validation(format!(
            "User-Agent 长度不能超过 {USER_AGENT_MAX_LEN}"
        )));
    }
    for (label, value) in [
        ("连接超时", fields.connect_timeout_ms),
        ("读取超时", fields.read_timeout_ms),
        ("响应超时", fields.response_timeout_ms),
        ("下载空闲超时", fields.download_idle_timeout_ms),
    ] {
        check_range(label, value, 1, TIMEOUT_MAX_MS)?;
    }
    check_range(
        "下载总超时",
        fields.download_total_timeout_ms,
        0,
        DOWNLOAD_TOTAL_MAX_MS,
    )?;
    check_range("失败重试次数", fields.retry_count, 0, RETRY_COUNT_MAX)?;
    check_range(
        "重试退避毫秒",
        fields.retry_backoff_ms,
        0,
        RETRY_BACKOFF_MAX_MS,
    )?;
    check_range("最大重定向次数", fields.max_redirects, 0, MAX_REDIRECTS_MAX)?;
    check_range(
        "最大并发下载数",
        fields.max_concurrent_downloads,
        1,
        MAX_CONCURRENT_MAX,
    )?;
    Ok(())
}

/// 把受支持的 crate 下载模板收敛为下载根地址，无法识别时原样返回。
///
/// 两种模板后缀（`/{crate}/{version}/download` 与 `/{crate}/{crate}-{version}.crate`）
/// 与下载根地址拼接规则等价，统一存根地址可以让缓存键与上游探测共用一套拼接逻辑。
pub fn canonical_cargo_crates_url(value: &str) -> String {
    discovery::normalize_cargo_crates_url(value).unwrap_or_else(|| value.to_owned())
}

/// 校验协议端点：不允许模板占位符，且每个声明的协议至少配置一个上游地址。
pub fn validate_protocol_urls(
    protocols: ProxyProtocolSet,
    cargo_index_url: Option<&str>,
    cargo_crates_url: Option<&str>,
    rustup_dist_url: Option<&str>,
    rustup_update_url: Option<&str>,
) -> Result<(), AppError> {
    for value in [cargo_index_url, cargo_crates_url].into_iter().flatten() {
        if value.contains('{') || value.contains('}') {
            return Err(AppError::with_message(
                ErrorCode::ProxyRepositoryUrlTemplateUnsupported,
                "Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板",
            ));
        }
    }
    if protocols.contains(ProxyProtocolType::Cargo)
        && is_blank(cargo_index_url)
        && is_blank(cargo_crates_url)
    {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "Cargo 代理仓库至少需要一个上游地址",
        ));
    }
    if protocols.contains(ProxyProtocolType::Rustup)
        && is_blank(rustup_dist_url)
        && is_blank(rustup_update_url)
    {
        return Err(AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "rustup 代理仓库至少需要一个上游地址",
        ));
    }
    Ok(())
}

/// 校验 HTTP 代理地址格式。
pub fn validate_http_proxy_url(raw: Option<&str>) -> Result<(), AppError> {
    let Some(value) = normalize(raw) else {
        return Ok(());
    };
    let parsed = parse_http_url(&value)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().unwrap_or_default().is_empty()
    {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "HTTP 代理地址必须使用 http/https 且包含主机",
        ));
    }
    if !parsed.username().is_empty() && parsed.password().is_none() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "HTTP 代理认证信息必须使用 username:password 格式",
        ));
    }
    Ok(())
}

/// 保留脱敏凭据：请求中的掩码部分用现有配置回填。
pub fn preserve_masked_credentials(
    requested: Option<&str>,
    existing: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Some(value) = normalize(requested) else {
        return Ok(None);
    };
    let parsed = parse_http_url(&value)?;
    let username = parsed.username().to_owned();
    let password = parsed.password().unwrap_or_default().to_owned();
    if username.is_empty() && password.is_empty() {
        return Ok(Some(value));
    }
    let mask = crate::repository::model::PROXY_URL_MASK;
    if username != mask && password != mask {
        return Ok(Some(value));
    }
    let Some(existing_url) = normalize(existing) else {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据",
        ));
    };
    let existing_parsed = parse_http_url(&existing_url)?;
    let existing_user = existing_parsed.username().to_owned();
    let existing_pass = existing_parsed.password().unwrap_or_default().to_owned();
    if existing_user.is_empty() && existing_pass.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据",
        ));
    }
    let final_user = if username == mask {
        existing_user
    } else {
        username
    };
    let final_pass = if password == mask {
        existing_pass
    } else {
        password
    };
    let decode = |value: &str| percent_decode_str(value).decode_utf8_lossy().into_owned();
    let mut target = parsed;
    target.set_username(&decode(&final_user)).map_err(|()| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "HTTP 代理地址格式不合法",
        )
    })?;
    let decoded_password = decode(&final_pass);
    if decoded_password.is_empty() {
        target.set_password(None).map_err(|()| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "HTTP 代理地址格式不合法",
            )
        })?;
    } else {
        target.set_password(Some(&decoded_password)).map_err(|()| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "HTTP 代理地址格式不合法",
            )
        })?;
    }
    Ok(Some(strip_root_slash_if_bare(&target)))
}

/// 该协议包含的端点类型。
pub const fn endpoint_kinds(protocol: ProxyProtocolType) -> [ProxyEndpointKind; 2] {
    match protocol {
        ProxyProtocolType::Cargo => [
            ProxyEndpointKind::CargoIndex,
            ProxyEndpointKind::CargoCrates,
        ],
        ProxyProtocolType::Rustup => [
            ProxyEndpointKind::RustupDist,
            ProxyEndpointKind::RustupUpdate,
        ],
    }
}

/// 代理是否支持指定端点。
pub const fn supports_endpoint_kind(protocol: ProxyProtocolType, kind: ProxyEndpointKind) -> bool {
    kind.protocol().code() == protocol.code()
}

/// 端点对应的上游根地址。
pub fn endpoint_upstream_root(
    model: &cratestack_infra::entity::proxy_repository::Model,
    kind: ProxyEndpointKind,
) -> Option<String> {
    let raw = match kind {
        ProxyEndpointKind::CargoIndex => model.cargo_index_url.as_deref(),
        ProxyEndpointKind::CargoCrates => model.cargo_crates_url.as_deref(),
        ProxyEndpointKind::RustupDist => model.rustup_dist_url.as_deref(),
        ProxyEndpointKind::RustupUpdate => model.rustup_update_url.as_deref(),
    };
    normalize(raw)
}

/// 拼接上游请求地址：根地址保持不变，相对路径逐段编码并限制在根路径之下。
pub fn build_upstream_uri(root: &str, relative: &str) -> Result<String, AppError> {
    let invalid =
        || AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "上游地址不合法");
    let mut parsed = Url::parse(root.trim()).map_err(|_| invalid())?;
    if parsed.cannot_be_a_base() {
        return Err(invalid());
    }
    if !parsed.path().ends_with('/') {
        let path = format!("{}/", parsed.path());
        parsed.set_path(&path);
    }
    let relative = relative.trim();
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains('\\')
        || relative.contains('?')
        || relative.contains('#')
    {
        return Err(invalid());
    }
    let trailing_slash = relative.ends_with('/');
    let relative = if trailing_slash {
        &relative[..relative.len() - 1]
    } else {
        relative
    };
    {
        let mut segments = parsed.path_segments_mut().map_err(|_| invalid())?;
        segments.pop_if_empty();
        for segment in relative.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err(invalid());
            }
            segments.push(segment);
        }
        if trailing_slash {
            segments.push("");
        }
    }
    Ok(parsed.to_string())
}

/// Cargo crate 下载的上游相对路径。
pub fn cargo_crate_download_path(upstream_root: &str, crate_name: &str, version: &str) -> String {
    if upstream_root_uses_api_download(upstream_root) {
        return format!("{crate_name}/{version}/download");
    }
    format!("{crate_name}/{crate_name}-{version}.crate")
}

/// rustup dist 的上游相对路径。
pub fn rustup_dist_path(upstream_root: &str, request_path: &str) -> String {
    let normalized = rustup_request_path(request_path);
    if upstream_ends_with_dist(upstream_root) {
        return normalized
            .strip_prefix(DIST_PREFIX)
            .map(str::to_owned)
            .unwrap_or(normalized);
    }
    if normalized.starts_with(DIST_PREFIX) {
        normalized
    } else {
        format!("{DIST_PREFIX}{normalized}")
    }
}

/// 规整 rustup 请求路径，统一以 dist/ 开头。
pub fn rustup_request_path(request_path: &str) -> String {
    let extracted = extract_path(request_path);
    let trimmed = extracted.trim_start_matches('/');
    match last_dist_index(trimmed) {
        Some(index) => trimmed[index..].to_owned(),
        None => trimmed.to_owned(),
    }
}

/// 校验当前部署模式是否允许该端点出网。
pub fn ensure_capability_allowed(config: &Config, kind: ProxyEndpointKind) -> Result<(), AppError> {
    match kind.protocol() {
        ProxyProtocolType::Rustup => {
            if !config.deployment.online_rustup_enabled {
                return Err(AppError::with_message(
                    ErrorCode::DefaultProxyBindingDeleteDenied,
                    "当前部署模式禁止在线 rustup 同步或下载，请通过离线包导入",
                ));
            }
        }
        ProxyProtocolType::Cargo => {
            if !config.deployment.cargo_proxy_fetch_enabled {
                return Err(AppError::with_message(
                    ErrorCode::DefaultProxyBindingDeleteDenied,
                    "当前部署模式禁止从上游拉取缺失缓存，请先导入离线包",
                ));
            }
        }
    }
    Ok(())
}

/// 规整可选文本。
fn normalize(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 判断空白。
fn is_blank(value: Option<&str>) -> bool {
    value.map(str::trim).unwrap_or_default().is_empty()
}

/// 校验数值范围。
fn check_range(label: &str, value: Option<i32>, min: i32, max: i32) -> Result<(), AppError> {
    let Some(number) = value else {
        return Ok(());
    };
    if number < min || number > max {
        return Err(validation(format!("{label} 必须在 {min} 到 {max} 之间")));
    }
    Ok(())
}

/// 构造校验失败错误。
fn validation(message: impl Into<String>) -> AppError {
    AppError::with_message(ErrorCode::ValidationFailed, message)
}

/// 序列化 URL；仅路径为根且无查询/片段时去掉末尾斜杠，保持代理地址既有写法。
pub fn strip_root_slash_if_bare(url: &Url) -> String {
    let rendered = url.to_string();
    if url.path() == "/" && url.query().is_none() && url.fragment().is_none() {
        rendered.trim_end_matches('/').to_owned()
    } else {
        rendered
    }
}

/// 解析 HTTP 地址，缺省补 http://。
fn parse_http_url(raw: &str) -> Result<Url, AppError> {
    let trimmed = raw.trim();
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    Url::parse(&candidate).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "HTTP 代理地址格式不合法",
        )
    })
}

/// 判断 Cargo 下载根地址是否为 API 形式。
fn upstream_root_uses_api_download(upstream_root: &str) -> bool {
    let trimmed = upstream_root.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    let path = parsed.path().trim_end_matches('/');
    path.ends_with(API_CRATES_SUFFIX)
}

/// 判断 rustup 根地址是否已包含 dist 段。
fn upstream_ends_with_dist(upstream_root: &str) -> bool {
    let trimmed = upstream_root.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    let path = parsed.path().trim_end_matches('/');
    path.ends_with("/dist") || path == "dist"
}

/// 提取路径部分，无法解析时返回原值。
fn extract_path(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match Url::parse(trimmed) {
        Ok(parsed) => parsed.path().to_owned(),
        Err(_) => trimmed.to_owned(),
    }
}

/// 查找最后一个独立 dist/ 段的起始下标。
fn last_dist_index(path: &str) -> Option<usize> {
    let mut index = path.rfind(DIST_PREFIX);
    while let Some(found) = index {
        if found == 0 || path.as_bytes().get(found - 1) == Some(&b'/') {
            return Some(found);
        }
        index = path[..found].rfind(DIST_PREFIX);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_upstream_uri_encodes_segments_under_root() {
        assert_eq!(
            build_upstream_uri(
                "https://mirror.example/rustup",
                "dist/2026-10-15/cargo.tar.xz"
            )
            .ok()
            .as_deref(),
            Some("https://mirror.example/rustup/dist/2026-10-15/cargo.tar.xz")
        );
        assert_eq!(
            build_upstream_uri("https://mirror.example/root/", "crates/foo bar/1.0")
                .ok()
                .as_deref(),
            Some("https://mirror.example/root/crates/foo%20bar/1.0")
        );
    }

    #[test]
    fn build_upstream_uri_preserves_trailing_slash_only() {
        assert_eq!(
            build_upstream_uri("https://blog.rust-lang.org", "releases/")
                .ok()
                .as_deref(),
            Some("https://blog.rust-lang.org/releases/")
        );
        assert_eq!(
            build_upstream_uri("https://mirror.example/root/", "releases//")
                .ok()
                .as_deref(),
            None
        );
    }

    #[test]
    fn build_upstream_uri_rejects_path_escape() {
        for relative in [
            "",
            "/absolute",
            "../secret",
            "dist/../../secret",
            "dist//file",
            "./file",
            "dist\\..\\secret",
            "dist/file?x=1",
            "dist/file#frag",
            "https://evil.example/file",
        ] {
            assert!(
                build_upstream_uri("https://mirror.example/rustup", relative).is_err(),
                "应拒绝 {relative}"
            );
        }
    }

    #[test]
    fn cargo_path_uses_api_form_for_api_root() {
        assert_eq!(
            cargo_crate_download_path("https://rsproxy.cn/api/v1/crates", "cfg-if", "1.0.0"),
            "cfg-if/1.0.0/download"
        );
        assert_eq!(
            cargo_crate_download_path("https://static.crates.io/crates", "cfg-if", "1.0.0"),
            "cfg-if/cfg-if-1.0.0.crate"
        );
    }

    #[test]
    fn rustup_path_strips_or_prefixes_dist() {
        assert_eq!(
            rustup_dist_path(
                "https://mirrors.nju.edu.cn/rustup",
                "dist/channel-rust-stable.toml"
            ),
            "dist/channel-rust-stable.toml"
        );
        assert_eq!(
            rustup_dist_path(
                "https://mirror/rustup/dist",
                "dist/channel-rust-stable.toml"
            ),
            "channel-rust-stable.toml"
        );
        assert_eq!(
            rustup_dist_path(
                "https://mirror/rustup",
                "https://mirrors.nju.edu.cn/rustup/dist/2026-10-15/cargo.tar.xz"
            ),
            "dist/2026-10-15/cargo.tar.xz"
        );
    }

    #[test]
    fn masked_credentials_are_preserved() {
        let result = preserve_masked_credentials(
            Some("http://********:********@proxy.local:3128"),
            Some("http://user:pass@proxy.local:3128"),
        );
        assert_eq!(
            result.ok().flatten().as_deref(),
            Some("http://user:pass@proxy.local:3128")
        );
        assert!(preserve_masked_credentials(Some("http://********:********@p:1"), None).is_err());
    }

    #[test]
    fn masked_credentials_keep_query_and_percent_encoding() {
        let result = preserve_masked_credentials(
            Some("http://********:********@proxy.local:3128/base?x=1#frag"),
            Some("http://u%40x:p%3Ass@proxy.local:3128"),
        )
        .ok()
        .flatten();
        assert_eq!(
            result.as_deref(),
            Some("http://u%40x:p%3Ass@proxy.local:3128/base?x=1#frag")
        );
    }

    #[test]
    fn network_defaults_enable_retry() {
        assert_eq!(DEFAULT_RETRY_COUNT, 1);

        let mut defaults = ProxyFields::default();
        apply_network_defaults(&mut defaults);
        assert_eq!(defaults.retry_count, Some(DEFAULT_RETRY_COUNT));

        let mut explicit = ProxyFields {
            retry_count: Some(0),
            ..ProxyFields::default()
        };
        apply_network_defaults(&mut explicit);
        assert_eq!(explicit.retry_count, Some(0));
    }

    #[test]
    fn network_defaults_fill_user_agent() {
        // aliyun / cernet 等镜像对缺少 User-Agent 的请求返回 403，默认值必须非空。
        assert!(DEFAULT_USER_AGENT.starts_with("cratestack/"));

        let mut defaults = ProxyFields::default();
        apply_network_defaults(&mut defaults);
        assert_eq!(defaults.user_agent.as_deref(), Some(DEFAULT_USER_AGENT));

        let mut blank = ProxyFields {
            user_agent: Some("   ".to_owned()),
            ..ProxyFields::default()
        };
        apply_network_defaults(&mut blank);
        assert_eq!(blank.user_agent.as_deref(), Some(DEFAULT_USER_AGENT));

        let mut explicit = ProxyFields {
            user_agent: Some("custom-agent".to_owned()),
            ..ProxyFields::default()
        };
        apply_network_defaults(&mut explicit);
        assert_eq!(explicit.user_agent.as_deref(), Some("custom-agent"));
    }

    #[test]
    fn http_proxy_url_validation_rejects_ftp() {
        assert!(validate_http_proxy_url(Some("ftp://proxy.local:21")).is_err());
        assert!(validate_http_proxy_url(Some("http://proxy.local:3128")).is_ok());
        assert!(validate_http_proxy_url(None).is_ok());
    }
}
