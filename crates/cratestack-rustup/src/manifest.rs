//! rustup channel manifest 解析与完整性索引。
//!
//! 本模块实现 RustupManifestParser 与 `RustupManifestIntegrityResolver`：把上游
//! `channel-rust-*.toml` 解析成文件清单，并在本地 dist 缓存里建立「上游路径 → 大小/摘要」索引，
//! 供代理下载时做完整性校验。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};

use crate::path::normalize_manifest_path;
use crate::version::extract_version;

/// manifest 中 package 组件类型。
pub const KIND_PACKAGE: &str = "package";
/// manifest 中 component 组件类型。
pub const KIND_COMPONENT: &str = "component";
/// manifest 中 extension 组件类型。
pub const KIND_EXTENSION: &str = "extension";

/// 完整性索引扫描深度。
pub const DIST_MANIFEST_SCAN_DEPTH: usize = 3;
/// 索引缓存有效期。
pub const INDEX_TTL: Duration = Duration::from_secs(60);

/// 以 chrono 时长表示索引缓存 TTL，供与注入时钟比较。
fn index_ttl_chrono() -> chrono::Duration {
    chrono::Duration::milliseconds(i64::try_from(INDEX_TTL.as_millis()).unwrap_or(i64::MAX))
}

/// manifest 中的一个可下载文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupManifestFile {
    /// 包名。
    pub package_name: String,
    /// 组件类型：package / component / extension。
    pub component_kind: String,
    /// 主机三元组。
    pub host_triple: String,
    /// 目标三元组。
    pub target_triple: String,
    /// 文件名。
    pub file_name: String,
    /// 上游下载地址。
    pub upstream_url: String,
    /// 上游摘要。
    pub sha256: Option<String>,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 上游是否提供该文件。
    pub available: bool,
}

/// 目标矩阵条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupManifestMatrixEntry {
    /// 主机三元组。
    pub host_triple: String,
    /// 目标三元组。
    pub target_triple: String,
    /// 组件名。
    pub component_name: String,
    /// 组件类型。
    pub component_kind: String,
    /// 是否可用。
    pub available: bool,
}

/// 解析后的 rustup manifest。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupManifest {
    /// Rust 版本。
    pub version: String,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 文件清单。
    pub files: Vec<RustupManifestFile>,
    /// 目标矩阵。
    pub matrix_entries: Vec<RustupManifestMatrixEntry>,
}

/// 完整性索引里的期望值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupExpectedFile {
    /// 期望字节数，0 表示未知。
    pub size_bytes: u64,
    /// 期望摘要。
    pub sha256: Option<String>,
}

/// 解析 rustup channel manifest。
pub fn parse_manifest(
    text: &str,
    requested_version: Option<&str>,
) -> Result<RustupManifest, AppError> {
    let value: toml::Value = toml::from_str(text).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "rustup manifest 无法解析",
        )
        .with_source(error)
    })?;
    let pkg = value
        .get("pkg")
        .and_then(toml::Value::as_table)
        .filter(|table| !table.is_empty())
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "rustup manifest 缺少 pkg 段",
            )
        })?;
    let version = pkg
        .get("rust")
        .and_then(toml::Value::as_table)
        .and_then(|table| table.get("version"))
        .and_then(toml::Value::as_str)
        .and_then(extract_version)
        .or_else(|| {
            requested_version
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default()
        .to_owned();
    let release_date = value
        .get("date")
        .and_then(toml::Value::as_str)
        .map(str::to_owned);

    let mut files = Vec::new();
    let mut matrix_entries = Vec::new();
    for (package_name, package) in pkg {
        let Some(package_table) = package.as_table() else {
            continue;
        };
        let Some(targets) = package_table.get("target").and_then(toml::Value::as_table) else {
            continue;
        };
        for (host_triple, target) in targets {
            let Some(target_table) = target.as_table() else {
                continue;
            };
            let available = target_table
                .get("available")
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            add_file_variants(
                &mut files,
                package_name,
                KIND_PACKAGE,
                host_triple,
                host_triple,
                target_table,
                available,
            );
            if available {
                matrix_entries.push(RustupManifestMatrixEntry {
                    host_triple: host_triple.clone(),
                    target_triple: host_triple.clone(),
                    component_name: package_name.clone(),
                    component_kind: KIND_PACKAGE.to_owned(),
                    available,
                });
            }
            collect_matrix_entries(
                &mut matrix_entries,
                host_triple,
                target_table.get("components"),
                KIND_COMPONENT,
            );
            collect_matrix_entries(
                &mut matrix_entries,
                host_triple,
                target_table.get("extensions"),
                KIND_EXTENSION,
            );
        }
    }

    Ok(RustupManifest {
        version,
        release_date,
        files,
        matrix_entries,
    })
}

fn collect_matrix_entries(
    entries: &mut Vec<RustupManifestMatrixEntry>,
    host_triple: &str,
    value: Option<&toml::Value>,
    component_kind: &str,
) {
    let Some(items) = value.and_then(toml::Value::as_array) else {
        return;
    };
    for item in items {
        let Some(table) = item.as_table() else {
            continue;
        };
        let component_name = table.get("pkg").and_then(toml::Value::as_str).unwrap_or("");
        let target_triple = table
            .get("target")
            .and_then(toml::Value::as_str)
            .unwrap_or("");
        if component_name.trim().is_empty() || target_triple.trim().is_empty() {
            continue;
        }
        entries.push(RustupManifestMatrixEntry {
            host_triple: host_triple.to_owned(),
            target_triple: target_triple.to_owned(),
            component_name: component_name.to_owned(),
            component_kind: component_kind.to_owned(),
            available: true,
        });
    }
}

fn add_file_variants(
    files: &mut Vec<RustupManifestFile>,
    package_name: &str,
    component_kind: &str,
    host_triple: &str,
    target_triple: &str,
    table: &toml::value::Table,
    available: bool,
) {
    for format in ["zst", "xz", ""] {
        let prefix = if format.is_empty() {
            String::new()
        } else {
            format!("{format}_")
        };
        let Some(url) = table
            .get(&format!("{prefix}url"))
            .and_then(toml::Value::as_str)
        else {
            continue;
        };
        if url.trim().is_empty() {
            continue;
        }
        if !is_valid_upstream_url(url) {
            continue;
        }
        let sha256 = table
            .get(&format!("{prefix}hash"))
            .and_then(toml::Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| hex::decode(value).is_ok_and(|bytes| bytes.len() == 32));
        let size_bytes = table
            .get(&format!("{prefix}size"))
            .and_then(toml::Value::as_integer)
            .filter(|value| *value > 0)
            .unwrap_or(0);
        let file_name = url::Url::parse(url.trim())
            .ok()
            .and_then(|parsed| {
                parsed
                    .path_segments()
                    .and_then(|mut segments| segments.next_back().map(str::to_owned))
            })
            .unwrap_or_default();
        files.push(RustupManifestFile {
            package_name: package_name.to_owned(),
            component_kind: component_kind.to_owned(),
            host_triple: host_triple.to_owned(),
            target_triple: target_triple.to_owned(),
            file_name,
            upstream_url: url.trim().to_owned(),
            sha256,
            size_bytes,
            available,
        });
    }
}

/// 校验 manifest 里的上游下载地址。
///
/// 只接受 `http`/`https` 且带 host 的地址，并且拒绝一切「带凭据或带附加语义」的形态：
///
/// - `username` / `password` 非空：凭据会被写进客户端 manifest 与缓存键，必须拒绝；
/// - `query` / `fragment` 非空：下载地址不应携带查询参数或锚点，重写后也无法保证
///   语义一致（`dist_cache_path` 只处理 path）。
fn is_valid_upstream_url(value: &str) -> bool {
    let Ok(parsed) = url::Url::parse(value.trim()) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

type ManifestIndex = BTreeMap<String, RustupExpectedFile>;
type CachedManifestIndex = Option<(DateTime<Utc>, ManifestIndex)>;

/// 本地 dist 缓存的完整性索引。
#[derive(Debug, Clone)]
pub struct RustupManifestIntegrityResolver {
    dist_root: PathBuf,
    index: Arc<Mutex<CachedManifestIndex>>,
    clock: Clock,
}

impl RustupManifestIntegrityResolver {
    /// 以 dist 缓存目录（绝对路径）构造。
    pub fn new(dist_root: impl Into<PathBuf>) -> Self {
        Self {
            dist_root: dist_root.into(),
            index: Arc::new(Mutex::new(None)),
            clock: Clock::system(),
        }
    }

    /// 注入时间源；未注入时使用系统时钟。
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 在阻塞线程池中解析请求路径，避免 async 代理热路径触发明细扫描读盘。
    pub async fn resolve_async(
        &self,
        request_path: String,
    ) -> Result<Option<RustupExpectedFile>, AppError> {
        let resolver = self.clone();
        tokio::task::spawn_blocking(move || resolver.resolve(&request_path))
            .await
            .map_err(|error| {
                tracing::error!(%error, "manifest 完整性解析任务被取消");
                AppError::new(ErrorCode::InternalError)
            })?
    }

    /// 解析请求路径对应的期望大小与摘要。
    pub fn resolve(&self, request_path: &str) -> Result<Option<RustupExpectedFile>, AppError> {
        let normalized = normalize_manifest_path(request_path);
        if normalized.is_empty() {
            return Ok(None);
        }
        let index = self.build_index()?;
        if let Some(found) = index.get(&normalized) {
            return Ok(Some(found.clone()));
        }
        let suffix = format!("/{normalized}");
        Ok(index
            .iter()
            .find(|(key, _)| key.ends_with(&suffix))
            .map(|(_, value)| value.clone()))
    }

    /// 记录一条从上游侧车文件得到的期望值。
    ///
    /// 只在索引已建立且未过期时写入：没有索引说明本地还没有任何 manifest，
    /// 此时写进去的条目会掩盖后续 `scan()` 的真实结果。
    pub fn remember(&self, request_path: &str, expected: RustupExpectedFile) {
        let normalized = normalize_manifest_path(request_path);
        if normalized.is_empty() {
            return;
        }
        let mut guard = match self.index.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some((built_at, index)) = guard.as_mut()
            && self.clock.now().signed_duration_since(*built_at) < index_ttl_chrono()
        {
            index.insert(normalized, expected);
        }
    }

    /// 强制重建索引。
    pub fn rebuild(&self) -> Result<BTreeMap<String, RustupExpectedFile>, AppError> {
        let index = self.scan()?;
        let now = self.clock.now();
        let mut guard = match self.index.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some((now, index.clone()));
        Ok(index)
    }

    fn build_index(&self) -> Result<BTreeMap<String, RustupExpectedFile>, AppError> {
        {
            let guard = match self.index.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some((built_at, index)) = guard.as_ref()
                && self.clock.now().signed_duration_since(*built_at) < index_ttl_chrono()
            {
                return Ok(index.clone());
            }
        }
        self.rebuild()
    }

    fn scan(&self) -> Result<BTreeMap<String, RustupExpectedFile>, AppError> {
        let mut index = BTreeMap::new();
        if !self.dist_root.is_dir() {
            return Ok(index);
        }
        let manifests = collect_manifests(&self.dist_root, DIST_MANIFEST_SCAN_DEPTH)?;
        for manifest in manifests {
            let Ok(text) = std::fs::read_to_string(&manifest) else {
                continue;
            };
            let Ok(parsed) = parse_manifest(&text, None) else {
                continue;
            };
            for file in parsed.files {
                if file.sha256.is_none() && file.size_bytes <= 0 {
                    continue;
                }
                let Ok(url) = url::Url::parse(&file.upstream_url) else {
                    continue;
                };
                let key = normalize_manifest_path(url.path());
                if key.is_empty() {
                    continue;
                }
                index.entry(key).or_insert(RustupExpectedFile {
                    size_bytes: u64::try_from(file.size_bytes).unwrap_or(0),
                    sha256: file.sha256,
                });
            }
        }
        Ok(index)
    }
}

pub(crate) fn collect_manifests(root: &Path, depth: usize) -> Result<Vec<PathBuf>, AppError> {
    let mut found = Vec::new();
    if depth == 0 {
        return Ok(found);
    }
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return Ok(found),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            if path
                .file_name()
                .map(|value| value.to_string_lossy() == crate::path::CLIENT_MANIFEST_DIRECTORY)
                .unwrap_or(false)
            {
                continue;
            }
            found.extend(collect_manifests(&path, depth - 1)?);
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        if path
            .extension()
            .map(|value| value.eq_ignore_ascii_case("toml"))
            .unwrap_or(false)
        {
            found.push(path);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
date = "2024-01-01"
[pkg.rust]
version = "1.75.0 (abcdef 2024-01-01)"

[pkg.rust.target.x86_64-unknown-linux-gnu]
available = true
xz_url = "https://static.rust-lang.org/dist/2024-01-01/rust-1.75.0-x86_64-unknown-linux-gnu.tar.xz"
xz_hash = "0000000000000000000000000000000000000000000000000000000000000000"
xz_size = 1024

[pkg.rust-std.target.x86_64-unknown-linux-gnu]
available = true
zst_url = "https://static.rust-lang.org/dist/2024-01-01/rust-std-1.75.0-x86_64-unknown-linux-gnu.tar.zst"
zst_hash = "1111111111111111111111111111111111111111111111111111111111111111"
zst_size = 2048
"#;

    #[test]
    fn parse_reads_version_and_files() {
        let parsed = parse_manifest(SAMPLE, None).unwrap();
        assert_eq!(parsed.version, "1.75.0");
        assert_eq!(parsed.release_date.as_deref(), Some("2024-01-01"));
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].component_kind, KIND_PACKAGE);
        assert_eq!(parsed.files[1].component_kind, KIND_PACKAGE);
        assert!(parsed.files[1].file_name.ends_with(".tar.zst"));
        assert!(parsed.matrix_entries.len() >= 2);
    }

    #[test]
    fn parse_rejects_missing_pkg() {
        let error = parse_manifest("date = \"2024-01-01\"", None).unwrap_err();
        assert_eq!(error.code(), ErrorCode::CargoRepositoryZipMissingEntry);
    }

    #[test]
    fn parse_rejects_invalid_toml() {
        let error = parse_manifest("not toml =", None).unwrap_err();
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn upstream_url_rejects_credentials_query_and_fragment() {
        assert!(is_valid_upstream_url(
            "https://static.rust-lang.org/dist/2024-01-01/rustc.tar.xz"
        ));
        assert!(!is_valid_upstream_url(
            "https://user:secret@static.rust-lang.org/dist/rustc.tar.xz"
        ));
        assert!(!is_valid_upstream_url(
            "https://user@static.rust-lang.org/dist/rustc.tar.xz"
        ));
        assert!(!is_valid_upstream_url(
            "https://static.rust-lang.org/dist/rustc.tar.xz?v=1"
        ));
        assert!(!is_valid_upstream_url(
            "https://static.rust-lang.org/dist/rustc.tar.xz#frag"
        ));
        assert!(!is_valid_upstream_url(
            "ftp://static.rust-lang.org/dist/a.tar.xz"
        ));
        assert!(!is_valid_upstream_url("file:///etc/passwd"));
        assert!(!is_valid_upstream_url("not a url"));
    }

    #[test]
    fn files_with_credentialed_urls_are_skipped() {
        let text = concat!(
            "[pkg.rust]\nversion = \"1.79.0\"\n",
            "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n",
            "xz_url = \"https://user:pw@static.rust-lang.org/dist/rustc.tar.xz\"\n",
            "xz_hash = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
            "xz_size = 10\n",
            "zst_url = \"https://static.rust-lang.org/dist/rustc.tar.zst?token=1\"\n",
            "zst_hash = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n",
            "zst_size = 20\n"
        );
        let parsed = parse_manifest(text, None).unwrap();
        assert!(parsed.files.is_empty(), "带凭据或查询参数的地址必须跳过");
    }

    #[test]
    fn manifest_version_uses_unified_rule() {
        let text = concat!(
            "[pkg.rust]\nversion = \"1.99.0-nightly (abcdef 2024-06-13)\"\n",
            "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n"
        );
        let parsed = parse_manifest(text, None).unwrap();
        assert_eq!(parsed.version, "1.99.0-nightly");
        // 版本缺失时回落到请求版本，而不是拼出半个版本号。
        let fallback =
            parse_manifest("[pkg.rust]\nversion = \"stable\"\n", Some("1.75.0")).unwrap();
        assert_eq!(fallback.version, "1.75.0");
    }

    #[test]
    fn remember_adds_expectation_to_live_index() {
        let dir = std::env::temp_dir().join(format!(
            "cratestack-rustup-remember-{}",
            uuid::Uuid::new_v4()
        ));
        let dist = dir.join("dist").join("2024-01-01");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(dist.join("channel-rust-stable.toml"), SAMPLE).unwrap();
        let resolver = RustupManifestIntegrityResolver::new(dir.join("dist"));
        // 先建立索引，否则 remember 不应写入（没有 manifest 时索引本就为空）。
        resolver.rebuild().unwrap();
        resolver.remember(
            "dist/2024-01-01/rust-std-1.75.0-x86_64-unknown-linux-gnu.tar.zst",
            RustupExpectedFile {
                size_bytes: 0,
                sha256: Some("2".repeat(64)),
            },
        );
        let found = resolver
            .resolve("2024-01-01/rust-std-1.75.0-x86_64-unknown-linux-gnu.tar.zst")
            .unwrap()
            .expect("remembered");
        assert_eq!(found.size_bytes, 0);
        assert_eq!(found.sha256, Some("2".repeat(64)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolver_indexes_local_manifests() {
        let dir =
            std::env::temp_dir().join(format!("cratestack-rustup-index-{}", uuid::Uuid::new_v4()));
        let dist = dir.join("dist").join("2024-01-01");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(dist.join("channel-rust-stable.toml"), SAMPLE).unwrap();
        let resolver = RustupManifestIntegrityResolver::new(dir.join("dist"));
        let found = resolver
            .resolve("2024-01-01/rust-1.75.0-x86_64-unknown-linux-gnu.tar.xz")
            .unwrap()
            .expect("indexed");
        assert_eq!(found.size_bytes, 1024);
        assert_eq!(
            found.sha256.as_deref(),
            Some("0000000000000000000000000000000000000000000000000000000000000000")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolver_remember_honors_injected_clock_ttl() {
        let dir =
            std::env::temp_dir().join(format!("cratestack-rustup-ttl-{}", uuid::Uuid::new_v4()));
        let dist = dir.join("dist").join("2024-01-01");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(dist.join("channel-rust-stable.toml"), SAMPLE).unwrap();

        let base = DateTime::from_timestamp(1_700_000_000, 0).expect("测试时间戳必须有效");
        let current = Arc::new(Mutex::new(base));
        let clock_now = Arc::clone(&current);
        let resolver = RustupManifestIntegrityResolver::new(dir.join("dist")).with_clock(
            Clock::new(move || *clock_now.lock().expect("测试时钟锁可用")),
        );
        resolver.rebuild().unwrap();

        let request = "2024-01-01/remembered.tar.xz";
        resolver.remember(
            "dist/2024-01-01/remembered.tar.xz",
            RustupExpectedFile {
                size_bytes: 1,
                sha256: Some("1".repeat(64)),
            },
        );
        assert_eq!(
            resolver.resolve(request).unwrap().expect("命中缓存").sha256,
            Some("1".repeat(64))
        );

        *current.lock().unwrap() = base + chrono::Duration::seconds(59);
        resolver.remember(
            "dist/2024-01-01/remembered.tar.xz",
            RustupExpectedFile {
                size_bytes: 2,
                sha256: Some("2".repeat(64)),
            },
        );
        assert_eq!(
            resolver
                .resolve(request)
                .unwrap()
                .expect("TTL 内仍命中")
                .sha256,
            Some("2".repeat(64))
        );

        *current.lock().unwrap() = base + chrono::Duration::seconds(60);
        resolver.remember(
            "dist/2024-01-01/remembered.tar.xz",
            RustupExpectedFile {
                size_bytes: 3,
                sha256: Some("3".repeat(64)),
            },
        );
        assert!(
            resolver.resolve(request).unwrap().is_none(),
            "恰好达到 TTL 应重建索引并丢弃 remember 条目"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
