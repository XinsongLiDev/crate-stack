//! rustup 本地缓存清单扫描：把已缓存的 channel manifest 解析成可检索、可拉取的发现视图，
//! 并为统一缓存列表补充文件语义。扫描必须运行在阻塞线程中，调用方使用 spawn_blocking。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use cratestack_common::AppError;
use cratestack_infra::storage_relative_slash_path;

use crate::manifest::{
    DIST_MANIFEST_SCAN_DEPTH, RustupManifestFile, collect_manifests, parse_manifest,
};
use crate::path::{
    DIST_CACHE_ROOT, DIST_DIRECTORY, dist_cache_path, identity_from_path,
    manifest_identity_priority, strip_dist_prefix,
};

/// 文件类型：manifest。
pub const FILE_TYPE_MANIFEST: i32 = 1;
/// 文件类型：sha256 校验文件。
pub const FILE_TYPE_CHECKSUM: i32 = 2;
/// 文件类型：压缩归档包。
pub const FILE_TYPE_ARCHIVE: i32 = 3;
/// 文件类型：可执行文件（rustup-init 等）。
pub const FILE_TYPE_EXECUTABLE: i32 = 4;
/// 文件类型：其他。
pub const FILE_TYPE_OTHER: i32 = 5;

/// 文件类型稳定标签。
pub fn file_type_label(code: i32) -> Option<&'static str> {
    match code {
        FILE_TYPE_MANIFEST => Some("manifest"),
        FILE_TYPE_CHECKSUM => Some("checksum"),
        FILE_TYPE_ARCHIVE => Some("archive"),
        FILE_TYPE_EXECUTABLE => Some("executable"),
        FILE_TYPE_OTHER => Some("other"),
        _ => None,
    }
}

/// 按文件名判断缓存文件类型。
pub fn file_type_of(file_name: &str) -> i32 {
    let lowered = file_name.trim().to_ascii_lowercase();
    if lowered.ends_with(".toml") {
        return FILE_TYPE_MANIFEST;
    }
    if lowered.ends_with(".sha256") {
        return FILE_TYPE_CHECKSUM;
    }
    if lowered.ends_with(".tar.xz")
        || lowered.ends_with(".tar.gz")
        || lowered.ends_with(".tar.zst")
        || lowered.ends_with(".tar")
        || lowered.ends_with(".zip")
        || lowered.ends_with(".msi")
    {
        return FILE_TYPE_ARCHIVE;
    }
    if lowered.starts_with("rustup-init") {
        return FILE_TYPE_EXECUTABLE;
    }
    FILE_TYPE_OTHER
}

/// 本地已缓存 manifest 的元数据。
#[derive(Debug, Clone)]
pub struct ScannedManifest {
    /// 相对存储根的路径。
    pub storage_path: String,
    /// 文件名。
    pub file_name: String,
    /// 字节数。
    pub size_bytes: i64,
    /// 修改时间（毫秒时间戳）。
    pub modified_millis: i64,
    /// manifest 身份文本（精确版本、channel 或日期化 channel）。
    pub identity: Option<String>,
    /// manifest 解析出的版本，解析失败时回退身份文本。
    pub version: String,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 同一文件被多个 manifest 引用时的优先级，数值越小越具体。
    pub priority: u8,
    /// 解析出的文件清单；manifest 损坏时为空。
    pub parsed: bool,
}

/// manifest 清单里的一个文件及其缓存位置。
#[derive(Debug, Clone)]
pub struct DiscoveryFile {
    /// 目标缓存文件相对存储根的路径。
    pub storage_path: String,
    /// 缓存键（带 dist/ 前缀）。
    pub cache_key: String,
    /// 来源 manifest 相对存储根的路径。
    pub manifest_storage_path: String,
    /// 来源 manifest 的版本或身份。
    pub manifest_version: String,
    /// 来源 manifest 的发布日期。
    pub release_date: Option<String>,
    /// 文件语义。
    pub file: RustupManifestFile,
    /// 来源 manifest 的具体程度优先级。
    pub priority: u8,
    /// 文件是否已存在于本地缓存。
    pub cached: bool,
    /// 本地文件实际字节数。
    pub cached_size_bytes: Option<i64>,
}

/// 本地 manifest 扫描结果。
#[derive(Debug, Clone, Default)]
pub struct LocalManifestScan {
    /// 已缓存的 manifest 列表，按存储路径排序。
    pub manifests: Vec<ScannedManifest>,
    /// 去重后的文件清单，键为规范化后的存储路径。
    pub files: BTreeMap<String, DiscoveryFile>,
}

/// 规范化存储路径键：统一斜杠、去首尾空白、小写。
pub fn normalize_storage_key(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

/// 扫描本地 dist 缓存中的 manifest 与文件清单。
///
/// 只读取 manifest 文件本身，不访问网络、不哈希大文件；每个清单文件的大小由
/// 目录元数据或 manifest 声明给出，缓存命中状态按目标文件是否存在判定。
pub fn scan_local_manifests(storage_root: &Path) -> Result<LocalManifestScan, AppError> {
    let dist_root = storage_root.join(DIST_CACHE_ROOT).join(DIST_DIRECTORY);
    let mut result = LocalManifestScan::default();
    if !dist_root.is_dir() {
        return Ok(result);
    }
    let manifests = collect_manifests(&dist_root, DIST_MANIFEST_SCAN_DEPTH)?;
    let mut found: Vec<(ScannedManifest, Option<Vec<RustupManifestFile>>)> = Vec::new();
    for manifest_path in manifests {
        let Some(relative_to_dist) = storage_relative_slash_path(&manifest_path, &dist_root) else {
            continue;
        };
        let Some(storage_path) = storage_relative_slash_path(&manifest_path, storage_root) else {
            continue;
        };
        let file_name = manifest_path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let metadata = match std::fs::metadata(&manifest_path) {
            Ok(metadata) => metadata,
            Err(error) => {
                tracing::debug!(path = %manifest_path.display(), %error, "读取本地 manifest 元数据失败");
                continue;
            }
        };
        let modified_millis = metadata
            .modified()
            .ok()
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .map(|value| i64::try_from(value.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let identity = identity_from_path(&relative_to_dist);
        let identity_text = identity.as_ref().map(ToString::to_string);
        let priority = manifest_identity_priority(identity.as_ref());
        let parsed = match std::fs::read_to_string(&manifest_path) {
            Ok(text) => match parse_manifest(&text, None) {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    tracing::debug!(path = %manifest_path.display(), %error, "本地 manifest 解析失败");
                    None
                }
            },
            Err(error) => {
                tracing::debug!(path = %manifest_path.display(), %error, "读取本地 manifest 失败");
                None
            }
        };
        let version = parsed
            .as_ref()
            .map(|value| value.version.trim().to_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| identity_text.clone())
            .unwrap_or_else(|| file_name.clone());
        let release_date = parsed.as_ref().and_then(|value| value.release_date.clone());
        let scanned = ScannedManifest {
            storage_path: storage_path.clone(),
            file_name,
            size_bytes: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            modified_millis,
            identity: identity_text,
            version,
            release_date,
            priority,
            parsed: parsed.is_some(),
        };
        let files = parsed.map(|value| value.files);
        result.manifests.push(scanned.clone());
        found.push((scanned, files));
    }
    result
        .manifests
        .sort_by(|left, right| left.storage_path.cmp(&right.storage_path));
    for (manifest, files) in &found {
        let Some(files) = files else {
            continue;
        };
        for file in files {
            if file.file_name.trim().is_empty() {
                continue;
            }
            let cache_key = dist_cache_path(&file.upstream_url);
            let storage_path = format!("{DIST_CACHE_ROOT}/{cache_key}");
            let key = normalize_storage_key(&storage_path);
            let cached = storage_root.join(&storage_path).is_file();
            let cached_size_bytes = if cached {
                std::fs::metadata(storage_root.join(&storage_path))
                    .ok()
                    .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX))
            } else {
                None
            };
            let candidate = DiscoveryFile {
                storage_path,
                cache_key,
                manifest_storage_path: manifest.storage_path.clone(),
                manifest_version: manifest.version.clone(),
                release_date: manifest.release_date.clone(),
                file: file.clone(),
                priority: manifest.priority,
                cached,
                cached_size_bytes,
            };
            let replace = match result.files.get(&key) {
                Some(existing) => candidate.priority < existing.priority,
                None => true,
            };
            if replace {
                result.files.insert(key, candidate);
            }
        }
    }
    Ok(result)
}

/// 由缓存相对路径推导 rustup 协议拉取路径（GET /api/rustup/{channel}/{path}）。
pub fn pull_url_for(storage_path: &str, namespace: i32) -> Option<String> {
    let normalized = storage_path.trim().replace('\\', "/");
    let relative = normalized
        .strip_prefix(DIST_CACHE_ROOT)?
        .trim_start_matches('/');
    if namespace == cratestack_platform::proxy::ProxyCacheNamespace::RustupUpdate.code() {
        return Some(format!("/api/rustup/update/{relative}"));
    }
    let relative = relative
        .strip_prefix(&format!("{DIST_DIRECTORY}/"))
        .unwrap_or(relative);
    if relative.is_empty() {
        return None;
    }
    Some(format!("/api/rustup/dist/{relative}"))
}

/// 由缓存 key 推导 rustup dist 拉取路径。
pub fn dist_pull_url_for_cache_key(cache_key: &str) -> Option<String> {
    let request = strip_dist_prefix(cache_key);
    if request.is_empty() {
        None
    } else {
        Some(format!("/api/rustup/dist/{request}"))
    }
}

/// 本地 manifest 文件相对 dist 目录的路径，用于下载端点。
pub fn dist_relative_path(storage_path: &str) -> Option<String> {
    let normalized = storage_path.trim().replace('\\', "/");
    let prefix = format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/");
    let relative = normalized.strip_prefix(&prefix)?;
    if relative.is_empty() {
        None
    } else {
        Some(relative.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const SCAN_MANIFEST: &str = concat!(
        "[pkg.rust]\nversion = \"1.88.0\"\ndate = \"2025-04-17\"\n",
        "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n",
        "xz_url = \"https://static.rust-lang.org/dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz\"\n",
        "xz_hash = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
        "xz_size = 1234\n"
    );

    fn scan_storage() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "cratestack-rustup-discovery-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("创建测试存储目录");
        root
    }

    fn write_manifest(root: &Path, relative: &str) {
        let dist_root = root.join(DIST_CACHE_ROOT).join(DIST_DIRECTORY);
        let manifest_path = dist_root.join(relative);
        std::fs::create_dir_all(manifest_path.parent().expect("manifest 父目录"))
            .expect("创建 manifest 目录");
        std::fs::write(&manifest_path, SCAN_MANIFEST).expect("写入 manifest");
    }

    fn priorities_by_identity(scan: &LocalManifestScan) -> BTreeMap<String, u8> {
        scan.manifests
            .iter()
            .map(|manifest| {
                (
                    manifest.identity.clone().expect("manifest 身份"),
                    manifest.priority,
                )
            })
            .collect()
    }

    #[test]
    fn scan_local_manifests_prefers_exact_over_channel_and_dated() {
        let root = scan_storage();
        for relative in [
            "channel-rust-1.88.0.toml",
            "channel-rust-stable.toml",
            "2025-04-17/channel-rust-stable.toml",
        ] {
            write_manifest(&root, relative);
        }
        let scan = scan_local_manifests(&root).expect("扫描本地 manifest");
        assert_eq!(
            priorities_by_identity(&scan),
            BTreeMap::from([
                ("1.88.0".to_owned(), 0),
                ("stable".to_owned(), 1),
                ("stable-2025-04-17".to_owned(), 2),
            ])
        );
        assert_eq!(scan.files.len(), 1);
        let file = scan.files.values().next().expect("缓存文件");
        assert_eq!(
            file.manifest_storage_path,
            format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-1.88.0.toml")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_local_manifests_prefers_channel_over_dated() {
        let root = scan_storage();
        for relative in [
            "channel-rust-stable.toml",
            "2025-04-17/channel-rust-stable.toml",
        ] {
            write_manifest(&root, relative);
        }
        let scan = scan_local_manifests(&root).expect("扫描本地 manifest");
        assert_eq!(scan.files.len(), 1);
        let file = scan.files.values().next().expect("缓存文件");
        assert_eq!(
            file.manifest_storage_path,
            format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-stable.toml")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
