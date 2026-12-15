//! rustup 代理路径解析。
//!
//! 对应 本仓库 \`ProxyPathValidator\`、\`RustupDistPathResolver\`、\`RustupManifestPathResolver\`：
//! 负责把客户端请求路径规整成安全的相对路径，并在 dist 前缀、缓存路径、manifest 身份之间转换。

use std::path::Path;

use regex::Regex;
use rsp_common::{AppError, ErrorCode};

use crate::version::{is_exact_version, is_rolling_channel};

/// 版本规整的唯一实现在 `crate::version`。
///
/// 这里转导出而不另写一份：`crate::sync_task` 与若干子模块沿用
/// `path::normalize_version` 的导入路径，实现只有一个。
pub use crate::version::normalize_version;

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
/// 去掉一个前导斜杠，折叠 \`.\` 与 \`..\`，拒绝越界与绝对路径。
pub fn normalize_proxy_path(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
    }
    let stripped = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let normalized = Path::new(stripped)
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
        .replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with("..")
        || normalized.contains("/../")
        || normalized.ends_with("/..")
        || normalized.starts_with('/')
    {
        return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
    }
    Ok(normalized)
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
pub fn dist_cache_path(request_path: &str) -> String {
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
    /// 身份文本。
    pub fn as_str(&self) -> String {
        match self {
            Self::Channel(channel) => channel.clone(),
            Self::Dated { channel, date } => format!("{channel}-{date}"),
            Self::Version(version) => version.clone(),
        }
    }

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

/// 规整 manifest 身份文本。
pub fn normalize_identity(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// 解析 manifest 身份。
pub fn parse_identity(raw: &str) -> Option<ManifestIdentity> {
    let value = normalize_identity(raw);
    if value.is_empty() {
        return None;
    }
    if let Some(captures) = dated_identity_regex().captures(&value) {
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
    if let Some(captures) = dated_manifest_regex().captures(trimmed) {
        return Some(ManifestIdentity::Dated {
            channel: captures.get(2)?.as_str().to_owned(),
            date: captures.get(1)?.as_str().to_owned(),
        });
    }
    if let Some(captures) = channel_manifest_regex().captures(trimmed) {
        return Some(ManifestIdentity::Channel(
            captures.get(1)?.as_str().to_owned(),
        ));
    }
    if let Some(captures) = version_manifest_regex().captures(trimmed) {
        let version = captures.get(1)?.as_str();
        // 文件名只是候选：还要过版本规则，避免把 `channel-rust-2024-01-01.toml`
        // 这类带日期的文件名误认成精确版本。
        if is_exact_version(version) {
            return Some(ManifestIdentity::Version(version.to_owned()));
        }
    }
    None
}

/// 是否为 rustup v1 清单路径（无 `.toml` 后缀的历史清单）。
///
/// 旧版客户端与部分镜像仍会请求 `dist/channel-rust-stable` 这类路径，
/// 它同样是「会随上游换代的清单」而不是不可变制品，必须按 manifest 的
/// TTL 缓存，否则会被永久缓存后再也不刷新。
pub fn is_v1_manifest_path(path: &str) -> bool {
    let normalized = normalize_manifest_path(path);
    let trimmed = normalized
        .strip_suffix(".sha256")
        .unwrap_or(normalized.as_str());
    dated_v1_manifest_regex().is_match(trimmed) || channel_v1_manifest_regex().is_match(trimmed)
}

/// 身份对应的 manifest 相对路径。
pub fn manifest_path_for(identity: &ManifestIdentity) -> String {
    match identity {
        ManifestIdentity::Dated { channel, date } => {
            format!("{date}/channel-rust-{channel}.toml")
        }
        other => format!("channel-rust-{}.toml", other.as_str()),
    }
}

/// 身份对应的 manifest 文件名。
pub fn manifest_file_name(identity: &ManifestIdentity) -> String {
    match identity {
        ManifestIdentity::Dated { channel, .. } => format!("channel-rust-{channel}.toml"),
        other => format!("channel-rust-{}.toml", other.as_str()),
    }
}

fn dated_identity_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(stable|beta|nightly)-(\d{4}-\d{2}-\d{2})$").expect("dated identity regex")
    })
}

fn dated_manifest_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(\d{4}-\d{2}-\d{2})/channel-rust-(stable|beta|nightly)\.toml$")
            .expect("dated manifest regex")
    })
}

fn channel_manifest_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^channel-rust-(stable|beta|nightly)\.toml$").expect("channel manifest regex")
    })
}

fn dated_v1_manifest_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(\d{4}-\d{2}-\d{2})/channel-rust-(stable|beta|nightly)$")
            .expect("dated v1 manifest regex")
    })
}

fn channel_v1_manifest_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^channel-rust-(stable|beta|nightly)$").expect("channel v1 manifest regex")
    })
}

/// manifest 文件名里的版本候选；合法性由 `crate::version::is_exact_version` 判定。
fn version_manifest_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^channel-rust-([0-9][0-9A-Za-z._+-]*)\.toml$").expect("version manifest regex")
    })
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
    }

    #[test]
    fn v1_manifest_paths_are_recognized() {
        assert!(is_v1_manifest_path("dist/channel-rust-stable"));
        assert!(is_v1_manifest_path(
            "/api/rustup/dist/channel-rust-nightly.sha256"
        ));
        assert!(is_v1_manifest_path("dist/2016-04-14/channel-rust-beta"));
        // v2 清单有 `.toml` 后缀，由 identity_from_path 处理。
        assert!(!is_v1_manifest_path("dist/channel-rust-stable.toml"));
        // 普通制品不能被当成清单。
        assert!(!is_v1_manifest_path(
            "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"
        ));
        assert!(!is_v1_manifest_path("dist/rustup-init.exe"));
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
