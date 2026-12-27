//! 客户端 manifest 重写。
//!
//! 把上游 channel manifest 中的下载地址
//! 改写成当前服务的 dist 代理地址，并生成配套的 .sha256 校验文件。

use std::path::{Path, PathBuf};

use cratestack_common::{AppError, ErrorCode};

use crate::path::{dist_cache_path, dist_relative_path, strip_dist_prefix};

/// 允许重写的下载地址字段名：manifest 中每个组件用这三个键给出下载地址。
const FILE_URL_FIELDS: [&str; 3] = ["url", "xz_url", "zst_url"];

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
            ErrorCode::CargoExportFileNameInvalid,
            "proxy.rustup.client_dist_server 不是合法 URL",
        )
        .with_source(error)
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "proxy.rustup.client_dist_server 必须是带 host 的 http/https 站点根地址",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "proxy.rustup.client_dist_server 必须是带 host 的 http/https 站点根地址",
        ));
    }
    let path = parsed.path().trim_end_matches('/');
    if path.ends_with("/dist") || path == "dist" {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "proxy.rustup.client_dist_server 不能指向 /dist，rustup 客户端会自动追加该路径",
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
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "无法读取上游 rustup manifest")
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
///
/// 使用 `toml_edit` 解析并改写文档，保留注释、缩进、引号与换行等原始格式；
/// 支持标准 TOML 的带引号键、内联表、点分键与多行字符串，非法 TOML 直接报错。
pub fn rewrite_urls(text: &str, dist_server: &str) -> Result<String, AppError> {
    let prefix = dist_server.trim_end_matches('/');
    let mut document: toml_edit::DocumentMut = text.parse().map_err(|error| {
        AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "rustup manifest 不是合法 TOML",
        )
        .with_source(error)
    })?;
    rewrite_table(document.as_table_mut(), prefix);
    prune_dangling_renames(document.as_table_mut());
    Ok(document.to_string())
}

/// 删除指向不存在 package 的 `renames` 项。
///
/// rustup 会校验每个 rename 的 `to` 目标必须存在于 `pkg` 中；范围裁剪或上游
/// manifest 异常都可能留下悬空 rename，物化客户端 manifest 时统一清理。
fn prune_dangling_renames(table: &mut toml_edit::Table) {
    let dangling: Vec<String> = {
        let Some(pkg) = table.get("pkg").and_then(toml_edit::Item::as_table_like) else {
            return;
        };
        if pkg.is_empty() {
            return;
        }
        let packages: std::collections::HashSet<&str> = pkg.iter().map(|(key, _)| key).collect();
        table
            .get("renames")
            .and_then(toml_edit::Item::as_table_like)
            .map(|renames| {
                renames
                    .iter()
                    .filter_map(|(key, item)| {
                        let target = item
                            .as_table_like()
                            .and_then(|rename| rename.get("to"))
                            .and_then(toml_edit::Item::as_str);
                        target
                            .is_some_and(|target| !packages.contains(target))
                            .then(|| key.to_owned())
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if dangling.is_empty() {
        return;
    }
    let remove_table = if let Some(renames) = table
        .get_mut("renames")
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        for key in dangling {
            renames.remove(&key);
        }
        renames.is_empty()
    } else {
        false
    };
    if remove_table {
        table.remove("renames");
    }
}

fn rewrite_table(table: &mut toml_edit::Table, prefix: &str) {
    for (key, item) in table.iter_mut() {
        if FILE_URL_FIELDS.contains(&key.get()) {
            if let toml_edit::Item::Value(value) = item {
                rewrite_url_string(value, prefix);
            }
        } else {
            rewrite_item(item, prefix);
        }
    }
}

fn rewrite_item(item: &mut toml_edit::Item, prefix: &str) {
    match item {
        toml_edit::Item::Table(table) => rewrite_table(table, prefix),
        toml_edit::Item::ArrayOfTables(tables) => {
            for table in tables.iter_mut() {
                rewrite_table(table, prefix);
            }
        }
        toml_edit::Item::Value(value) => rewrite_nested_value(value, prefix),
        toml_edit::Item::None => {}
    }
}

fn rewrite_nested_value(value: &mut toml_edit::Value, prefix: &str) {
    match value {
        toml_edit::Value::InlineTable(table) => {
            for (key, value) in table.iter_mut() {
                if FILE_URL_FIELDS.contains(&key.get()) {
                    rewrite_url_string(value, prefix);
                } else {
                    rewrite_nested_value(value, prefix);
                }
            }
        }
        toml_edit::Value::Array(array) => {
            for value in array.iter_mut() {
                rewrite_nested_value(value, prefix);
            }
        }
        _ => {}
    }
}

fn rewrite_url_string(value: &mut toml_edit::Value, prefix: &str) {
    let replacement = match value {
        toml_edit::Value::String(formatted) => {
            let Some(rewritten) = rewrite_url(formatted.value(), prefix) else {
                return;
            };
            let literal = formatted.display_repr().starts_with('\'');
            let decor = formatted.decor().clone();
            let mut new_value = if literal && !rewritten.contains('\'') {
                format!("'{rewritten}'")
                    .parse::<toml_edit::Value>()
                    .unwrap_or_else(|_| toml_edit::Value::from(rewritten))
            } else {
                toml_edit::Value::from(rewritten)
            };
            *new_value.decor_mut() = decor;
            new_value
        }
        _ => return,
    };
    *value = replacement;
}

/// 把上游 dist 下载地址重写为本地代理地址。
///
/// 规则：只重写 `path` 里带 `dist` 路径段的地址——要么以 `/dist/` 开头（官方源
/// `https://static.rust-lang.org/dist/...`），要么中间含 `/dist/` 段（`<镜像前缀>/dist/...`）；
/// 其余地址（例如 update 通道的 `release-*.toml`、站点根下的其它文件）一律原样保留。
fn rewrite_url(value: &str, prefix: &str) -> Option<String> {
    let parsed = url::Url::parse(value.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let path = parsed.path();
    if !has_dist_segment(path) {
        return None;
    }
    Some(format!("{prefix}/{}", dist_relative_path(path)))
}

/// `path` 是否含有 `dist` 路径段（前后都是分隔符）。
fn has_dist_segment(path: &str) -> bool {
    let mut normalized = String::with_capacity(path.len() + 1);
    if !path.starts_with('/') {
        normalized.push('/');
    }
    normalized.push_str(path);
    normalized.contains("/dist/")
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
        if let Err(cleanup) = std::fs::remove_file(&temp) {
            tracing::warn!(path = %temp.display(), error = %cleanup, "清理临时文件失败");
        }
        tracing::error!(path = %temp.display(), error = %error, "写入临时文件失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    if let Err(error) = std::fs::rename(&temp, target) {
        if let Err(cleanup) = std::fs::remove_file(&temp) {
            tracing::warn!(path = %temp.display(), error = %cleanup, "清理临时文件失败");
        }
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
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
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
    fn rewrite_preserves_upstream_path_case() {
        let text = "url = \"https://static.rust-lang.org/dist/Channel/Mixed-Case.Tar.Gz\"\n";
        let rewritten = rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap();
        assert_eq!(
            rewritten,
            "url = \"https://mirror.example.com/api/rustup/dist/Channel/Mixed-Case.Tar.Gz\"\n"
        );
    }

    #[test]
    fn rewrite_keeps_indent_quotes_and_trailing_comment() {
        // 缩进 + 单引号 + 行尾注释：三样都要逐字节保留，只替换引号内的地址。
        let text = concat!(
            "[pkg.rust.target.x86_64-unknown-linux-gnu]\n",
            "  xz_url = 'https://static.rust-lang.org/dist/2024-01-01/rustc.tar.xz'  # xz 包\n",
            "\tzst_url=\"https://static.rust-lang.org/dist/2024-01-01/rustc.tar.zst\"#zst\n",
            "  url = \"https://mirror.example.com/mirror/dist/2024-01-01/rustc.tar.gz\"\n"
        );
        let rewritten = rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap();
        assert_eq!(
            rewritten,
            concat!(
                "[pkg.rust.target.x86_64-unknown-linux-gnu]\n",
                "  xz_url = 'https://mirror.example.com/api/rustup/dist/2024-01-01/rustc.tar.xz'  # xz 包\n",
                "\tzst_url=\"https://mirror.example.com/api/rustup/dist/2024-01-01/rustc.tar.zst\"#zst\n",
                "  url = \"https://mirror.example.com/api/rustup/dist/2024-01-01/rustc.tar.gz\"\n"
            )
        );
    }

    #[test]
    fn rewrite_skips_non_dist_paths() {
        let text = concat!(
            "url = \"https://static.rust-lang.org/distribution/rustc.tar.gz\"\n",
            "xz_url = \"https://static.rust-lang.org/release-stable.toml\"\n",
            "zst_url = \"https://static.rust-lang.org/distfile.tar.zst\"\n",
            "[section]\n",
            "url = \"https://static.rust-lang.org/dist\"\n"
        );
        assert_eq!(
            rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap(),
            text,
            "不含 /dist/ 段的地址一律不重写"
        );
    }

    #[test]
    fn dist_segment_rule_is_explicit() {
        // `/dist/` 开头与中间含 `/dist/` 段都算命中；只是以 `dist` 开头的前缀不算。
        assert!(has_dist_segment("/dist/2024-01-01/rustc.tar.gz"));
        assert!(has_dist_segment("/mirror/dist/2024-01-01/rustc.tar.gz"));
        assert!(has_dist_segment("dist/2024-01-01/rustc.tar.gz"));
        assert!(!has_dist_segment("/distribution/rustc.tar.gz"));
        assert!(!has_dist_segment("/distfile.tar.zst"));
        assert!(!has_dist_segment("/dist"));
    }

    #[test]
    fn rewrite_ignores_unrelated_keys_and_comments() {
        let text = concat!(
            "hash = \"https://static.rust-lang.org/dist/a.tar.xz\"\n",
            "# url = \"https://static.rust-lang.org/dist/commented.tar.xz\"\n"
        );
        assert_eq!(
            rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap(),
            text,
            "只处理 url/xz_url/zst_url；注释行不改写"
        );
    }

    #[test]
    fn rewrite_supports_standard_toml_syntax() {
        let text = concat!(
            "\"url\" = \"https://static.rust-lang.org/dist/a.tar.gz\"\n",
            "[pkg]\n",
            "meta = { xz_url = 'https://static.rust-lang.org/dist/b.tar.xz', note = \"https://static.rust-lang.org/dist/keep.toml\" }\n"
        );
        let rewritten = rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap();
        assert_eq!(
            rewritten,
            concat!(
                "\"url\" = \"https://mirror.example.com/api/rustup/dist/a.tar.gz\"\n",
                "[pkg]\n",
                "meta = { xz_url = 'https://mirror.example.com/api/rustup/dist/b.tar.xz', note = \"https://static.rust-lang.org/dist/keep.toml\" }\n"
            )
        );
    }

    #[test]
    fn rewrite_rejects_invalid_toml() {
        let error = rewrite_urls(
            "url = https://static.rust-lang.org/dist/a.tar.xz",
            "https://mirror.example.com",
        )
        .expect_err("非法 TOML 必须报错");
        assert_eq!(error.code(), ErrorCode::ProxyUpstreamInvalid);
    }

    #[test]
    fn rewrite_prunes_renames_whose_target_package_is_missing() {
        let text = r#"
[pkg.rust]
version = "1.101.0"

[pkg.clippy-preview]
version = "1.101.0"

[renames.clippy]
to = "clippy-preview"

[renames.enzyme]
to = "enzyme-preview"
"#;
        let rewritten = rewrite_urls(text, "http://node/api/rustup").expect("重写 manifest");
        let parsed: toml::Value = toml::from_str(&rewritten).expect("TOML 合法");
        let renames = parsed["renames"].as_table().expect("renames 表");
        assert!(renames.contains_key("clippy"));
        assert!(!renames.contains_key("enzyme"));
    }

    #[test]
    fn rewrite_removes_renames_table_when_all_targets_are_missing() {
        let text = r#"
[pkg.rust]
version = "1.101.0"

[renames.enzyme]
to = "enzyme-preview"
"#;
        let rewritten = rewrite_urls(text, "http://node/api/rustup").expect("重写 manifest");
        let parsed: toml::Value = toml::from_str(&rewritten).expect("TOML 合法");
        assert!(parsed.get("renames").is_none());
    }

    #[test]
    fn rewrite_adds_terminal_newline_via_toml_edit() {
        let text = "url = \"https://static.rust-lang.org/dist/a.tar.xz\"";
        assert_eq!(
            rewrite_urls(text, "https://mirror.example.com/api/rustup").unwrap(),
            "url = \"https://mirror.example.com/api/rustup/dist/a.tar.xz\"\n"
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
        let dir =
            std::env::temp_dir().join(format!("cratestack-rustup-sum-{}", uuid::Uuid::new_v4()));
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
