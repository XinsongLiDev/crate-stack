//! 客户端 manifest 重写。
//!
//! 对应 Java 版 RustupClientManifestService：把上游 channel manifest 中的下载地址
//! 改写成当前服务的 dist 代理地址，并生成配套的 .sha256 校验文件。

use std::path::{Path, PathBuf};

use regex::Regex;
use rsp_common::{AppError, ErrorCode};

use crate::path::{dist_cache_path, strip_dist_prefix};

/// 允许重写的下载地址字段。
const FILE_URL_FIELD_PATTERN: &str =
    r#"(?m)(^[\t ]*(?:url|xz_url|zst_url)[\t ]*=\s*)("[^"]*"|'[^']*')"#;

/// 客户端 dist 服务根地址。
///
/// 优先使用显式配置（`[proxy.rustup].client_dist_server`），其次由对外基地址
/// （`server.public_base_url` 或请求头推断结果）追加 `/api/rustup`，
/// 最后回退到本机 `http://localhost:{port}/api/rustup`。
pub fn resolve_dist_server(
    explicit: Option<&str>,
    public_base_url: Option<&str>,
    port: u16,
) -> Result<String, AppError> {
    let candidate = explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            public_base_url
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| format!("{}/api/rustup", value.trim_end_matches('/')))
        })
        .unwrap_or_else(|| format!("http://localhost:{port}/api/rustup"));
    let parsed = url::Url::parse(&candidate).map_err(|error| {
        AppError::with_message(
            ErrorCode::RustupClientDistServerInvalid,
            "rust-rsp.rustup-client.dist-server 不是合法 URL",
        )
        .with_source(error)
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::with_message(
            ErrorCode::RustupClientDistServerInvalid,
            "rust-rsp.rustup-client.dist-server 必须是带 host 的 http/https 站点根地址",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AppError::with_message(
            ErrorCode::RustupClientDistServerInvalid,
            "rust-rsp.rustup-client.dist-server 必须是带 host 的 http/https 站点根地址",
        ));
    }
    let path = parsed.path().trim_end_matches('/');
    if path.ends_with("/dist") || path == "dist" {
        return Err(AppError::with_message(
            ErrorCode::RustupClientDistServerInvalid,
            "rust-rsp.rustup-client.dist-server 不能指向 /dist，rustup 客户端会自动追加该路径",
        ));
    }
    Ok(candidate.trim_end_matches('/').to_owned())
}

/// 在阻塞线程池中执行 manifest 具体化，避免 async 热路径直接读盘与原子写盘。
pub async fn materialize_async(
    source_manifest: PathBuf,
    target_directory: PathBuf,
    target_file_name: String,
    dist_server: String,
) -> Result<PathBuf, AppError> {
    tokio::task::spawn_blocking(move || {
        materialize(
            &source_manifest,
            &target_directory,
            &target_file_name,
            &dist_server,
        )
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "manifest 具体化任务被取消");
        AppError::new(ErrorCode::InternalError)
    })?
}

/// 在阻塞线程池中生成 manifest 校验文件。
pub async fn ensure_checksum_async(manifest_file: PathBuf) -> Result<PathBuf, AppError> {
    tokio::task::spawn_blocking(move || ensure_checksum(&manifest_file))
        .await
        .map_err(|error| {
            tracing::error!(%error, "manifest 校验文件任务被取消");
            AppError::new(ErrorCode::InternalError)
        })?
}

/// 把 manifest 中的上游下载地址重写为本地 dist 代理地址，返回目标文件路径。
pub fn materialize(
    source_manifest: &Path,
    target_directory: &Path,
    target_file_name: &str,
    dist_server: &str,
) -> Result<PathBuf, AppError> {
    let text = std::fs::read_to_string(source_manifest).map_err(|error| {
        tracing::error!(path = %source_manifest.display(), error = %error, "读取上游 manifest 失败");
        AppError::with_message(ErrorCode::RustupManifestInvalid, "无法读取上游 rustup manifest")
            .with_source(error)
    })?;
    let rewritten = rewrite_urls(&text, dist_server)?;
    let target = target_directory.join(target_file_name);
    write_atomically(&target, rewritten.as_bytes())?;
    Ok(target)
}

/// 生成 manifest 的 .sha256 校验文件，返回校验文件路径。
pub fn ensure_checksum(manifest_file: &Path) -> Result<PathBuf, AppError> {
    let sha256 = crate::digest::sha256_file(manifest_file)?;
    let file_name = manifest_file
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "channel-rust.toml".to_owned());
    let content = format!("{sha256}  {file_name}\n");
    let checksum = manifest_file
        .parent()
        .map(|parent| parent.join(format!("{file_name}.sha256")))
        .unwrap_or_else(|| manifest_file.with_extension("toml.sha256"));
    write_atomically(&checksum, content.as_bytes())?;
    Ok(checksum)
}

/// 重写 manifest 文本中的下载地址。
pub fn rewrite_urls(text: &str, dist_server: &str) -> Result<String, AppError> {
    let pattern = file_url_regex();
    let prefix = dist_server.trim_end_matches('/');
    let mut result = String::with_capacity(text.len());
    let mut last = 0;
    for captures in pattern.captures_iter(text) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        let Some(field) = captures.get(1) else {
            continue;
        };
        let Some(quoted) = captures.get(2) else {
            continue;
        };
        let raw = quoted.as_str();
        let quote = raw.chars().next().unwrap_or('"');
        let inner = raw.trim_matches(|value| value == '"' || value == '\'');
        let Some(rewritten) = rewrite_url(inner, prefix) else {
            continue;
        };
        result.push_str(&text[last..field.end()]);
        result.push(quote);
        result.push_str(&rewritten);
        result.push(quote);
        last = whole.end();
    }
    result.push_str(&text[last..]);
    Ok(result)
}

fn rewrite_url(value: &str, prefix: &str) -> Option<String> {
    let parsed = url::Url::parse(value.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let path = parsed.path();
    if !path.contains("/dist/") {
        return None;
    }
    Some(format!("{prefix}/{}", dist_cache_path(path)))
}

fn write_atomically(target: &Path, content: &[u8]) -> Result<(), AppError> {
    if let Ok(existing) = std::fs::read(target)
        && existing == content
    {
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            tracing::error!(path = %parent.display(), error = %error, "创建目录失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })?;
    }
    let file_name = target
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "manifest".to_owned());
    let temp = target.with_file_name(format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4()));
    if let Err(error) = std::fs::write(&temp, content) {
        let _ = std::fs::remove_file(&temp);
        tracing::error!(path = %temp.display(), error = %error, "写入临时文件失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    if let Err(error) = std::fs::rename(&temp, target) {
        let _ = std::fs::remove_file(&temp);
        tracing::error!(path = %target.display(), error = %error, "替换文件失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    Ok(())
}

/// 判断 URL 是否已经指向本地 dist 服务。
pub fn is_local_dist_url(value: &str, dist_server: &str) -> bool {
    let Ok(target) = url::Url::parse(value.trim()) else {
        return false;
    };
    let Ok(local) = url::Url::parse(dist_server.trim()) else {
        return false;
    };
    if target.scheme() != local.scheme()
        || target.host_str() != local.host_str()
        || target.port_or_known_default() != local.port_or_known_default()
    {
        return false;
    }
    let root_path = local.path().trim_end_matches('/');
    target.path().starts_with(&format!("{root_path}/dist/"))
}

/// 上游 URL 对应的缓存相对路径。
pub fn cache_path_of(value: &str) -> Option<String> {
    let parsed = url::Url::parse(value.trim()).ok()?;
    let path = strip_dist_prefix(parsed.path());
    if path.is_empty() {
        return None;
    }
    Some(dist_cache_path(&path))
}

fn file_url_regex() -> &'static Regex {
    static REGEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    REGEX.get_or_init(|| Regex::new(FILE_URL_FIELD_PATTERN).expect("file url field pattern"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dist_server_falls_back_to_public_base_url() {
        assert_eq!(
            resolve_dist_server(None, Some("https://mirror.example.com/"), 8080).unwrap(),
            "https://mirror.example.com/api/rustup"
        );
    }

    #[test]
    fn dist_server_rejects_dist_suffix() {
        let error =
            resolve_dist_server(Some("https://mirror.example.com/dist"), None, 8080).unwrap_err();
        assert_eq!(error.code(), ErrorCode::RustupClientDistServerInvalid);
    }

    #[test]
    fn rewrite_replaces_upstream_dist_urls() {
        let text = "url = \"https://static.rust-lang.org/dist/2024-01-01/rustc.tar.gz\"\n";
        let rewritten = rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap();
        assert_eq!(
            rewritten,
            "url = \"https://mirror.example.com/api/rustup/dist/2024-01-01/rustc.tar.gz\"\n"
        );
    }

    #[test]
    fn local_dist_urls_are_detected() {
        assert!(is_local_dist_url(
            "https://mirror.example.com/api/rustup/dist/channel-rust-stable.toml",
            "https://mirror.example.com/api/rustup"
        ));
        assert!(!is_local_dist_url(
            "https://static.rust-lang.org/dist/channel-rust-stable.toml",
            "https://mirror.example.com/api/rustup"
        ));
    }

    #[test]
    fn checksum_file_has_two_space_separator() {
        let dir = std::env::temp_dir().join(format!("rsp-rustup-sum-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("channel-rust-stable.toml");
        std::fs::write(&manifest, "date = \"2024-01-01\"\n").unwrap();
        let checksum = ensure_checksum(&manifest).unwrap();
        let text = std::fs::read_to_string(&checksum).unwrap();
        assert!(text.ends_with("  channel-rust-stable.toml\n"));
        assert_eq!(text.len(), 64 + 2 + "channel-rust-stable.toml".len() + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
