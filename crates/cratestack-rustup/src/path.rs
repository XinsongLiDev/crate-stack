//! rustup 代理路径解析。
//!
//! 对应 本仓库 \`ProxyPathValidator\`、\`RustupDistPathResolver\`、\`RustupManifestPathResolver\`：
//! 负责把客户端请求路径规整成安全的相对路径，并在 dist 前缀、缓存路径、manifest 身份之间转换。

use cratestack_common::{
    AppError, ErrorCode, normalize_platform_slash_path, validate_path_segment,
};
use regex::Regex;

use crate::version::{is_exact_version, is_rolling_channel};

/// dist 缓存根目录（相对存储根）。
pub const DIST_CACHE_ROOT: &str = "rustup/dist-cache";
/// dist 文件在缓存根下的目录名。
///
/// 上游 dist 请求路径都带 `dist/` 前缀，因此缓存键恒为 `dist/{rel}`；
/// 落盘文件必须放在 `rustup/dist-cache/dist/` 下才能被代理命中。
pub const DIST_DIRECTORY: &str = "dist";
/// update 缓存根目录（相对存储根）。
pub const UPDATE_CACHE_ROOT: &str = "rustup/update-cache";
/// 客户端重写 manifest 的目录名。
pub const CLIENT_MANIFEST_DIRECTORY: &str = "client-manifests";

/// 规整客户端传入的代理路径。
///
/// 去掉一个前导斜杠，折叠 \`.\`，拒绝 \`..\`、绝对路径与 Windows 非法路径段。
pub fn normalize_proxy_path(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let unified = trimmed.replace('\\', "/");
    let stripped = unified.strip_prefix('/').unwrap_or(&unified);
    if stripped.starts_with('/') {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    let mut segments = Vec::new();
    for segment in stripped.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
            other => {
                validate_path_segment(other).map_err(|error| {
                    AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("rustup 代理路径段不合法: {error}"),
                    )
                    .with_source(error)
                })?;
                segments.push(other);
            }
        }
    }
    if segments.is_empty() {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    Ok(segments.join("/"))
}

/// 去掉路径里的 \`dist/\` 前缀。
pub fn strip_dist_prefix(path: &str) -> String {
    let trimmed = path.trim().trim_start_matches('/');
    if let Some(rest) = trimmed.strip_prefix("dist/") {
        return rest.to_owned();
    }
    if trimmed == "dist" {
        return String::new();
    }
    trimmed.to_owned()
}

/// 规整成 manifest 身份可比较的路径：小写、正斜杠、去掉前导斜杠与 \`dist/\` 前缀。
pub fn normalize_manifest_path(path: &str) -> String {
    let lowered = path.trim().replace('\\', "/").to_ascii_lowercase();
    let stripped = lowered.trim_start_matches('/').to_owned();
    match stripped.rfind("/dist/") {
        Some(index) => stripped[index + "/dist/".len()..].to_owned(),
        None => strip_dist_prefix(&stripped),
    }
}

/// dist 上游根地址是否已经包含 \`dist\` 段。
pub fn upstream_ends_with_dist(upstream_root: &str) -> bool {
    let Ok(parsed) = url::Url::parse(upstream_root.trim()) else {
        return false;
    };
    let path = parsed.path().trim_end_matches('/');
    path.ends_with("/dist") || path == "dist"
}

/// 从请求路径里取出 \`dist/\` 之后的部分。
pub fn dist_request_path(request_path: &str) -> String {
    let raw = request_path.trim();
    let path = url::Url::parse(raw)
        .map(|parsed| parsed.path().to_owned())
        .unwrap_or_else(|_| raw.to_owned());
    let stripped = path.trim_start_matches('/');
    match stripped.rfind("dist/") {
        Some(index) if index == 0 || stripped.as_bytes()[index - 1] == b'/' => {
            stripped[index..].to_owned()
        }
        _ => stripped.to_owned(),
    }
}

/// 由请求路径推导缓存相对路径，保证带 \`dist/\` 前缀。
pub fn dist_relative_path(request_path: &str) -> String {
    let normalized = format!("/{}", dist_request_path(request_path));
    match normalized.rfind("/dist/") {
        Some(index) => normalized[index + 1..].to_owned(),
        None => {
            let trimmed = normalized.trim_start_matches('/');
            if trimmed.starts_with("dist/") {
                trimmed.to_owned()
            } else {
                format!("dist/{trimmed}")
            }
        }
    }
}

/// 由请求路径推导当前平台存储使用的缓存相对路径。
///
/// Windows 下对结果做大小写归一，与 `StorageRelativePath` 和代理缓存键一致；
/// 上游 URL 推导请使用不改变大小写的 [`dist_relative_path`]。
pub fn dist_cache_path(request_path: &str) -> String {
    normalize_platform_slash_path(&dist_relative_path(request_path))
}

/// 由请求路径推导上游相对路径，按上游根是否已含 \`dist\` 段决定是否补前缀。
pub fn dist_upstream_path(upstream_root: &str, request_path: &str) -> String {
    let request = dist_request_path(request_path);
    if upstream_ends_with_dist(upstream_root) {
        strip_dist_prefix(&request)
    } else if request.starts_with("dist/") {
        request
    } else {
        format!("dist/{request}")
    }
}

/// rustup manifest 身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestIdentity {
    /// 滚动 channel：stable / beta / nightly。
    Channel(String),
    /// 日期化 channel：\`stable-2024-01-01\`。
    Dated {
        /// 通道名。
        channel: String,
        /// 日期。
        date: String,
    },
    /// 精确版本：\`1.75.0\`。
    Version(String),
}

impl ManifestIdentity {
    /// 是否日期化身份。
    pub fn is_dated(&self) -> bool {
        matches!(self, Self::Dated { .. })
    }

    /// 滚动 channel 名（仅 Channel 变体）。
    pub fn rolling_channel(&self) -> Option<&str> {
        match self {
            Self::Channel(channel) => Some(channel.as_str()),
            _ => None,
        }
    }
}

/// manifest 身份优先级：数值越小越优先，精确版本 > 滚动 channel > 日期化 channel；
/// 无法识别身份时排在最后。本地 manifest 扫描的各个入口共用这一份规则。
pub fn manifest_identity_priority(identity: Option<&ManifestIdentity>) -> u8 {
    match identity {
        Some(ManifestIdentity::Version(_)) => 0,
        Some(ManifestIdentity::Channel(_)) => 1,
        Some(ManifestIdentity::Dated { .. }) => 2,
        None => 3,
    }
}

impl std::fmt::Display for ManifestIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Channel(channel) => formatter.write_str(channel),
            Self::Dated { channel, date } => write!(formatter, "{channel}-{date}"),
            Self::Version(version) => formatter.write_str(version),
        }
    }
}

/// 规整 manifest 身份文本。
pub fn normalize_identity(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// 规范化可选文本：去空白，空串视为 None。
pub fn trim_to_none(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 规范化可选关键词（与 `trim_to_none` 同一规则）。
pub fn normalize_keyword(keyword: Option<&str>) -> Option<String> {
    trim_to_none(keyword)
}

/// 解析 manifest 身份。
pub fn parse_identity(raw: &str) -> Option<ManifestIdentity> {
    let value = normalize_identity(raw);
    if value.is_empty() {
        return None;
    }
    if let Some(captures) = dated_identity_regex()?.captures(&value) {
        return Some(ManifestIdentity::Dated {
            channel: captures.get(1)?.as_str().to_owned(),
            date: captures.get(2)?.as_str().to_owned(),
        });
    }
    if is_rolling_channel(&value) {
        return Some(ManifestIdentity::Channel(value));
    }
    if is_exact_version(&value) {
        return Some(ManifestIdentity::Version(value));
    }
    None
}

/// 从 manifest 路径解析身份，非 manifest 路径返回 \`None\`。
pub fn identity_from_path(path: &str) -> Option<ManifestIdentity> {
    let normalized = normalize_manifest_path(path);
    let trimmed = normalized
        .strip_suffix(".sha256")
        .unwrap_or(normalized.as_str());
    if let Some(captures) = dated_manifest_regex()?.captures(trimmed) {
        return Some(ManifestIdentity::Dated {
            channel: captures.get(2)?.as_str().to_owned(),
            date: captures.get(1)?.as_str().to_owned(),
        });
    }
    if let Some(captures) = channel_manifest_regex()?.captures(trimmed) {
        return Some(ManifestIdentity::Channel(
            captures.get(1)?.as_str().to_owned(),
        ));
    }
    if let Some(captures) = version_manifest_regex()?.captures(trimmed) {
        let version = captures.get(1)?.as_str();
        // 文件名只是候选：还要过版本规则，避免把 `channel-rust-2024-01-01.toml`
        // 这类带日期的文件名误认成精确版本。
        if is_exact_version(version) {
            return Some(ManifestIdentity::Version(version.to_owned()));
        }
    }
    None
}

/// 身份对应的 manifest 相对路径。
pub fn manifest_path_for(identity: &ManifestIdentity) -> String {
    match identity {
        ManifestIdentity::Dated { channel, date } => {
            format!("{date}/channel-rust-{channel}.toml")
        }
        other => format!("channel-rust-{other}.toml"),
    }
}

/// 身份对应的 manifest 文件名。
pub fn manifest_file_name(identity: &ManifestIdentity) -> String {
    match identity {
        ManifestIdentity::Dated { channel, .. } => format!("channel-rust-{channel}.toml"),
        other => format!("channel-rust-{other}.toml"),
    }
}

fn dated_identity_regex() -> Option<&'static Regex> {
    static REGEX: std::sync::LazyLock<Result<Regex, String>> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(stable|beta|nightly)-(\d{4}-\d{2}-\d{2})$")
            .map_err(|error| format!("dated identity regex: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 日期化身份正则无法编译");
            None
        }
    }
}

fn dated_manifest_regex() -> Option<&'static Regex> {
    static REGEX: std::sync::LazyLock<Result<Regex, String>> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(\d{4}-\d{2}-\d{2})/channel-rust-(stable|beta|nightly)\.toml$")
            .map_err(|error| format!("dated manifest regex: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 日期化 manifest 正则无法编译");
            None
        }
    }
}

fn channel_manifest_regex() -> Option<&'static Regex> {
    static REGEX: std::sync::LazyLock<Result<Regex, String>> = std::sync::LazyLock::new(|| {
        Regex::new(r"^channel-rust-(stable|beta|nightly)\.toml$")
            .map_err(|error| format!("channel manifest regex: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 通道 manifest 正则无法编译");
            None
        }
    }
}

/// manifest 文件名里的版本候选；合法性由 `crate::version::is_exact_version` 判定。
fn version_manifest_regex() -> Option<&'static Regex> {
    static REGEX: std::sync::LazyLock<Result<Regex, String>> = std::sync::LazyLock::new(|| {
        Regex::new(r"^channel-rust-([0-9][0-9A-Za-z._+-]*)\.toml$")
            .map_err(|error| format!("version manifest regex: {error}"))
    });
    match &*REGEX {
        Ok(regex) => Some(regex),
        Err(error) => {
            tracing::error!(error = %error, "Rust 版本 manifest 正则无法编译");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_path_rejects_empty_and_escape() {
        assert_eq!(
            normalize_proxy_path("  ").unwrap_err().code(),
            ErrorCode::CargoExportRegistryLimitExceeded
        );
        assert_eq!(
            normalize_proxy_path("../etc/passwd").unwrap_err().code(),
            ErrorCode::CargoExportFileNameInvalid
        );
        assert_eq!(
            normalize_proxy_path("dist/channel-rust-stable.toml").unwrap(),
            "dist/channel-rust-stable.toml"
        );
        assert!(normalize_proxy_path("dist\\..\\secret").is_err());
        assert!(normalize_proxy_path("//dist/a").is_err());
        assert_eq!(normalize_proxy_path("dist//a/./b/").unwrap(), "dist/a/b");
        assert_eq!(
            normalize_proxy_path("dist/CON/channel.toml")
                .unwrap_err()
                .code(),
            ErrorCode::CargoExportFileNameInvalid
        );
        assert!(normalize_proxy_path("dist/aux").is_err());
        assert!(normalize_proxy_path("dist/tail./a").is_err());
        assert!(normalize_proxy_path("dist/a:b").is_err());
    }

    #[test]
    fn dist_paths_handle_prefix() {
        assert_eq!(
            dist_cache_path("/api/rustup/dist/dist/channel-rust-stable.toml"),
            "dist/channel-rust-stable.toml"
        );
        assert_eq!(
            dist_upstream_path("https://rsproxy.cn", "dist/channel-rust-stable.toml"),
            "dist/channel-rust-stable.toml"
        );
        assert_eq!(
            dist_upstream_path("https://example.com/dist", "dist/channel-rust-stable.toml"),
            "channel-rust-stable.toml"
        );
        let mixed_case = dist_cache_path("/api/rustup/dist/dist/Channel-Rust-Stable.TOML");
        if cfg!(windows) {
            assert_eq!(mixed_case, "dist/channel-rust-stable.toml");
        } else {
            assert_eq!(mixed_case, "dist/Channel-Rust-Stable.TOML");
        }
    }

    #[test]
    fn identity_parsing_covers_three_shapes() {
        assert_eq!(
            identity_from_path("dist/channel-rust-stable.toml"),
            Some(ManifestIdentity::Channel("stable".to_owned()))
        );
        assert_eq!(
            identity_from_path("dist/2024-01-01/channel-rust-beta.toml.sha256"),
            Some(ManifestIdentity::Dated {
                channel: "beta".to_owned(),
                date: "2024-01-01".to_owned(),
            })
        );
        assert_eq!(
            identity_from_path("dist/channel-rust-1.75.0.toml"),
            Some(ManifestIdentity::Version("1.75.0".to_owned()))
        );
        assert_eq!(identity_from_path("dist/rustup-init.exe"), None);
    }

    #[test]
    fn manifest_file_name_uses_channel_for_dated() {
        let identity = ManifestIdentity::Dated {
            channel: "stable".to_owned(),
            date: "2024-01-01".to_owned(),
        };
        assert_eq!(manifest_file_name(&identity), "channel-rust-stable.toml");
        assert_eq!(
            manifest_path_for(&identity),
            "2024-01-01/channel-rust-stable.toml"
        );
    }

    #[test]
    fn manifest_identity_priority_orders_exact_channel_dated() {
        let exact = parse_identity("1.88.0").expect("解析精确版本");
        let channel = parse_identity("stable").expect("解析滚动 channel");
        let dated = parse_identity("stable-2025-04-17").expect("解析日期化 channel");
        assert_eq!(manifest_identity_priority(Some(&exact)), 0);
        assert_eq!(manifest_identity_priority(Some(&channel)), 1);
        assert_eq!(manifest_identity_priority(Some(&dated)), 2);
        assert_eq!(manifest_identity_priority(None), 3);
        assert!(
            manifest_identity_priority(Some(&exact)) < manifest_identity_priority(Some(&channel))
        );
        assert!(
            manifest_identity_priority(Some(&channel)) < manifest_identity_priority(Some(&dated))
        );
    }

    #[test]
    fn version_identity_goes_through_unified_rule() {
        assert_eq!(
            identity_from_path("dist/channel-rust-1.99.0-nightly.toml"),
            Some(ManifestIdentity::Version("1.99.0-nightly".to_owned()))
        );
        // 日期化写法不能因为字符集合法就被当成精确版本。
        assert_eq!(
            identity_from_path("dist/channel-rust-2024-01-01.toml"),
            None
        );
        assert_eq!(
            parse_identity(" 1.99.0 "),
            Some(ManifestIdentity::Version("1.99.0".to_owned()))
        );
        assert_eq!(
            parse_identity("BETA"),
            Some(ManifestIdentity::Channel("beta".to_owned()))
        );
        assert_eq!(parse_identity("nightly-x86"), None);
        assert_eq!(parse_identity(""), None);
    }
}
