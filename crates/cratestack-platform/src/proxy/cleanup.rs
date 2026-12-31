//! 代理缓存治理：过期淘汰、容量淘汰、孤儿回收与临时文件清理。
//!
//! 四条清理链路共用同一条安全判据：
//! 正在下载的缓存路径、rustup 引导目录、以及被领域表引用的文件都不允许删除。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cratestack_common::AppError;
use cratestack_common::time::Clock;
use cratestack_config::ProxyCacheConfig;
use cratestack_infra::entity::proxy_cache_entry;
use cratestack_infra::storage::LocalStorage;
use sea_orm::DatabaseConnection;

use super::cache::{ProxyCacheMetadataService, normalize_path_key};
use super::concurrency::ActiveCachePaths;

/// Cargo 代理缓存根。
pub const CARGO_PROXY_CACHE_ROOT: &str = "cargo/proxy-cache";
/// rustup dist 缓存根。
pub const RUSTUP_DIST_CACHE_ROOT: &str = "rustup/dist-cache";
/// rustup update 缓存根。
pub const RUSTUP_UPDATE_CACHE_ROOT: &str = "rustup/update-cache";
/// rustup 引导文件目录，固定保护、不参与过期与容量淘汰。
///
/// 该目录下的 `rustup-init` 与 `archive/` 内容相同，而 `uk_artifact_kind_sha256`
/// 只允许同一个 SHA-256 登记一条制品。若按孤儿回收，产物会被判定为无引用并删除，
/// 导致内网首次安装永久失败。
pub const RUSTUP_UPDATE_BOOTSTRAP_ROOT: &str = "rustup/update-cache/dist";
/// 临时目录根。
pub const TMP_ROOT: &str = "tmp";
/// 客户端 manifest 派生目录名，任何层级出现即视为派生产物。
pub const CLIENT_MANIFEST_DIRECTORY: &str = "client-manifests";

const ORPHAN_SCAN_ROOTS: [&str; 3] = [
    CARGO_PROXY_CACHE_ROOT,
    RUSTUP_DIST_CACHE_ROOT,
    RUSTUP_UPDATE_CACHE_ROOT,
];
const DOMAIN_BATCH_SIZE: usize = 500;
const TMP_SCAN_DEPTH: usize = 2;
const TEMP_FILE_PREFIX: &str = "upload-";

/// 一次清理的统计结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyCacheCleanupReport {
    /// 因超过保留期删除的条目数。
    pub expired_entries: usize,
    /// 因容量水位删除的条目数。
    pub capacity_entries: usize,
    /// 回收的孤儿文件数。
    pub orphan_files: usize,
    /// 清理的临时文件数。
    pub temporary_files: usize,
    /// 因人工裁剪删除的条目数。
    pub manual_entries: usize,
    /// 人工裁剪时因仍被引用而保留的条目数。
    pub retained_entries: usize,
    /// 释放的字节数。
    pub bytes_freed: u64,
}

impl ProxyCacheCleanupReport {
    /// 累计删除的条目数。
    pub fn deleted_entries(&self) -> usize {
        self.expired_entries + self.capacity_entries + self.manual_entries
    }

    /// 是否发生了任何清理动作。
    pub fn is_empty(&self) -> bool {
        self.deleted_entries() == 0 && self.orphan_files == 0 && self.temporary_files == 0
    }
}

/// 代理缓存清理服务。
#[derive(Debug, Clone)]
pub struct ProxyCacheCleanupService {
    metadata: ProxyCacheMetadataService,
    storage: LocalStorage,
    config: ProxyCacheConfig,
    active_paths: Arc<ActiveCachePaths>,
    clock: Clock,
}

impl ProxyCacheCleanupService {
    /// 构造服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        config: ProxyCacheConfig,
        active_paths: Arc<ActiveCachePaths>,
    ) -> Self {
        let metadata = ProxyCacheMetadataService::new(
            db,
            storage.clone(),
            config.last_access_update_interval_ms,
        );
        Self {
            metadata,
            storage,
            config,
            active_paths,
            clock: Clock::system(),
        }
    }

    /// 使用指定时钟判断保留期，便于测试注入。
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.metadata = self.metadata.with_clock(clock.clone());
        self.clock = clock;
        self
    }

    /// 执行一次完整清理。
    pub async fn cleanup(&self) -> Result<ProxyCacheCleanupReport, AppError> {
        let now = self.clock.now().timestamp_millis();
        let entries = self.metadata.find_all().await?;
        let referenced = self.referenced_paths(&entries).await;
        let mut report = ProxyCacheCleanupReport::default();
        self.cleanup_expired_entries(&entries, &referenced, now, &mut report)
            .await;
        self.cleanup_by_quota(&entries, &referenced, &mut report)
            .await;
        self.cleanup_orphan_files(&entries, now, &mut report).await;
        self.cleanup_temporary_files(now, &mut report).await;
        if !report.is_empty() {
            tracing::info!(
                expired = report.expired_entries,
                capacity = report.capacity_entries,
                orphan = report.orphan_files,
                temporary = report.temporary_files,
                bytes = report.bytes_freed,
                "代理缓存清理完成"
            );
        }
        Ok(report)
    }

    /// 按显式选中的缓存条目裁剪文件与元数据。
    ///
    /// 与自动清理共用同一条安全判据：正在下载的路径、rustup 引导目录、
    /// 以及仍被领域表引用的文件都会被保留并计入 retained_entries，
    /// 调用方据此提示用户「先解除引用再裁剪」。
    pub async fn trim_entries(
        &self,
        entries: &[proxy_cache_entry::Model],
    ) -> Result<ProxyCacheCleanupReport, AppError> {
        let referenced = self.referenced_paths(entries).await;
        let mut report = ProxyCacheCleanupReport::default();
        for entry in entries {
            if self
                .delete_entry_if_safe(entry, &referenced, "manual", &mut report)
                .await
            {
                report.manual_entries += 1;
            } else {
                report.retained_entries += 1;
            }
        }
        if report.manual_entries > 0 || report.retained_entries > 0 {
            tracing::info!(
                deleted = report.manual_entries,
                retained = report.retained_entries,
                bytes = report.bytes_freed,
                "rustup 缓存裁剪完成"
            );
        }
        Ok(report)
    }

    async fn cleanup_expired_entries(
        &self,
        entries: &[proxy_cache_entry::Model],
        referenced: &std::collections::HashSet<String>,
        now: i64,
        report: &mut ProxyCacheCleanupReport,
    ) {
        let retention = i64::try_from(self.config.expired_retention_ms).unwrap_or(i64::MAX);
        if retention <= 0 {
            return;
        }
        let cutoff = now - retention;
        for entry in entries {
            if entry.last_access_at >= cutoff {
                continue;
            }
            if self
                .delete_entry_if_safe(entry, referenced, "expired", report)
                .await
            {
                report.expired_entries += 1;
            }
        }
    }

    async fn cleanup_by_quota(
        &self,
        entries: &[proxy_cache_entry::Model],
        referenced: &std::collections::HashSet<String>,
        report: &mut ProxyCacheCleanupReport,
    ) {
        let max_total_bytes = self.config.max_total_bytes;
        if max_total_bytes == 0 {
            return;
        }
        let mut ordered = entries.to_vec();
        ordered.sort_by_key(|entry| entry.last_access_at);
        let mut total: i128 = ordered
            .iter()
            .map(|entry| entry.size_bytes.max(0) as i128)
            .sum();
        if total <= max_total_bytes as i128 {
            return;
        }
        let percent = i128::from(self.config.eviction_target_percent.clamp(1, 100));
        let target = max_total_bytes as i128 * percent / 100;
        for entry in &ordered {
            if total <= target {
                break;
            }
            let size = entry.size_bytes.max(0) as i128;
            if self
                .delete_entry_if_safe(entry, referenced, "capacity", report)
                .await
            {
                report.capacity_entries += 1;
                total = (total - size).max(0);
            }
        }
    }

    async fn cleanup_orphan_files(
        &self,
        entries: &[proxy_cache_entry::Model],
        now: i64,
        report: &mut ProxyCacheCleanupReport,
    ) {
        let retention = i64::try_from(self.config.orphan_retention_ms).unwrap_or(i64::MAX);
        let cutoff = now.saturating_sub(retention.max(0));
        let mut known: std::collections::HashSet<String> = std::collections::HashSet::new();
        for entry in entries {
            if let Ok(key) = normalize_path_key(&entry.storage_path) {
                known.insert(key);
            }
        }
        for root in ORPHAN_SCAN_ROOTS {
            let files = self.collect_files(root).await;
            let mut batch: Vec<(String, PathBuf, i64)> = Vec::new();
            for (relative, absolute, modified) in files {
                // collect_files 返回相对扫描根的路径，而元数据与领域引用都用相对存储根的路径，
                // 所以这里必须补回扫描根前缀再比对，否则已登记缓存会被误判为孤儿。
                let storage_relative = if relative.is_empty() {
                    root.to_owned()
                } else {
                    format!("{root}/{relative}")
                };
                if is_derived_client_manifest(&storage_relative)
                    || is_rustup_bootstrap_file(&storage_relative)
                {
                    continue;
                }
                if known.contains(&storage_relative)
                    || self.active_paths.contains(&storage_relative)
                {
                    continue;
                }
                batch.push((storage_relative, absolute, modified));
                if batch.len() >= DOMAIN_BATCH_SIZE {
                    self.cleanup_orphan_batch(&mut batch, cutoff, report).await;
                }
            }
            self.cleanup_orphan_batch(&mut batch, cutoff, report).await;
        }
    }

    async fn cleanup_orphan_batch(
        &self,
        batch: &mut Vec<(String, PathBuf, i64)>,
        cutoff: i64,
        report: &mut ProxyCacheCleanupReport,
    ) {
        if batch.is_empty() {
            return;
        }
        let candidates = batch
            .iter()
            .map(|(relative, _, _)| relative.clone())
            .collect::<Vec<_>>();
        let referenced = self
            .metadata
            .find_domain_referenced_paths(&candidates)
            .await;
        for (relative, absolute, modified) in batch.drain(..) {
            if referenced.contains(&relative) || self.active_paths.contains(&relative) {
                continue;
            }
            if modified >= cutoff {
                continue;
            }
            let Some(_deletion) = self.active_paths.try_claim_deletion(&relative) else {
                continue;
            };
            let size = remove_file(&absolute).await;
            report.orphan_files += 1;
            report.bytes_freed += size;
        }
    }

    async fn cleanup_temporary_files(&self, now: i64, report: &mut ProxyCacheCleanupReport) {
        let retention = i64::try_from(self.config.tmp_retention_ms).unwrap_or(i64::MAX);
        let cutoff = now.saturating_sub(retention.max(0));
        let files = self
            .collect_files_with_depth(TMP_ROOT, TMP_SCAN_DEPTH)
            .await;
        for (_relative, absolute, modified) in files {
            let Some(name) = absolute.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !name.starts_with(TEMP_FILE_PREFIX) {
                continue;
            }
            if modified >= cutoff {
                continue;
            }
            let size = remove_file(&absolute).await;
            report.temporary_files += 1;
            report.bytes_freed += size;
        }
    }

    async fn referenced_paths(
        &self,
        entries: &[proxy_cache_entry::Model],
    ) -> std::collections::HashSet<String> {
        let candidates = entries
            .iter()
            .map(|entry| entry.storage_path.trim().to_owned())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        self.metadata
            .find_domain_referenced_paths(&candidates)
            .await
    }

    async fn delete_entry_if_safe(
        &self,
        entry: &proxy_cache_entry::Model,
        referenced: &std::collections::HashSet<String>,
        reason: &'static str,
        report: &mut ProxyCacheCleanupReport,
    ) -> bool {
        let raw = entry.storage_path.trim();
        if raw.is_empty() || raw.contains('\0') {
            tracing::warn!(
                id = entry.id,
                storage_path = raw,
                "代理缓存元数据路径非法，删除元数据但不访问文件"
            );
            self.metadata.delete(entry).await;
            return false;
        }
        let Ok(normalized) = normalize_path_key(raw) else {
            tracing::warn!(
                id = entry.id,
                storage_path = raw,
                "代理缓存元数据路径非法，删除元数据但不访问文件"
            );
            self.metadata.delete(entry).await;
            return false;
        };
        let Ok(absolute) = self.storage.resolve(Path::new(&normalized)) else {
            tracing::warn!(
                id = entry.id,
                storage_path = raw,
                "代理缓存元数据路径非法，删除元数据但不访问文件"
            );
            self.metadata.delete(entry).await;
            return false;
        };
        if is_rustup_bootstrap_file(&normalized) || referenced.contains(&normalized) {
            return false;
        }
        // 与下载端互斥：删除期间新的同名下载会等待，避免删掉刚回源的新文件。
        let Some(_deletion) = self.active_paths.try_claim_deletion(&normalized) else {
            return false;
        };
        // 清理列表可能来自较早的读取；条目在期间被刷新时必须放弃，不能按旧快照删文件。
        if !self.metadata.delete_if_matches(entry).await {
            return false;
        }
        let size = remove_file(&absolute).await;
        report.bytes_freed += size;
        tracing::debug!(id = entry.id, path = %normalized, reason, "删除代理缓存条目");
        true
    }

    async fn collect_files(&self, root: &'static str) -> Vec<(String, PathBuf, i64)> {
        self.collect_files_with_depth(root, usize::MAX).await
    }

    async fn collect_files_with_depth(
        &self,
        root: &'static str,
        depth: usize,
    ) -> Vec<(String, PathBuf, i64)> {
        let storage = self.storage.clone();
        let root_path = PathBuf::from(root);
        let task = tokio::task::spawn_blocking(move || {
            let Ok(base) = storage.resolve(&root_path) else {
                return Vec::new();
            };
            if !base.is_dir() {
                return Vec::new();
            }
            collect_files(&base, depth)
        })
        .await;
        match task {
            Ok(files) => files,
            Err(error) => {
                tracing::warn!(error = %error, root, "扫描代理缓存目录失败");
                Vec::new()
            }
        }
    }
}

/// 扫描根目录下的普通文件，`depth` 是相对根目录的最大层级（1 表示只看根目录直接子文件）。
///
/// 递归与深度限制交给 `cratestack_infra::collect_files_with_depth`；读目录失败的分支被静默跳过，
/// 与清理链路「尽力而为」的语义一致。修改时间在此处补一次 `metadata` 调用，只对真实文件生效。
fn collect_files(root: &Path, depth: usize) -> Vec<(String, PathBuf, i64)> {
    let mut paths: Vec<PathBuf> = Vec::new();
    cratestack_infra::collect_files_with_depth(root, depth, &mut paths);
    let mut collected: Vec<(String, PathBuf, i64)> = Vec::with_capacity(paths.len());
    for path in paths {
        let Some(relative) = relative_key(root, &path) else {
            continue;
        };
        let modified = std::fs::metadata(&path)
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|value| i64::try_from(value.as_millis()).ok())
            .unwrap_or(0);
        collected.push((relative, path, modified));
    }
    collected
}

fn relative_key(root: &Path, path: &Path) -> Option<String> {
    let stripped = path.strip_prefix(root).ok()?;
    let mut parts: Vec<String> = Vec::new();
    for component in stripped.components() {
        match component {
            std::path::Component::Normal(value) => {
                parts.push(value.to_string_lossy().into_owned());
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

async fn remove_file(path: &Path) -> u64 {
    let target = path.to_path_buf();
    let task = tokio::task::spawn_blocking(move || {
        let metadata = std::fs::metadata(&target).ok();
        let size = metadata.map(|value| value.len()).unwrap_or(0);
        match std::fs::remove_file(&target) {
            Ok(()) => Ok(size),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error),
        }
    })
    .await;
    match task {
        Ok(Ok(size)) => size,
        Ok(Err(error)) => {
            tracing::debug!(error = %error, path = %path.display(), "删除代理缓存文件失败");
            0
        }
        Err(error) => {
            tracing::debug!(error = %error, "删除代理缓存文件任务失败");
            0
        }
    }
}

/// 判断是否为客户端 manifest 派生产物。
pub fn is_derived_client_manifest(relative: &str) -> bool {
    relative
        .split('/')
        .any(|segment| segment == CLIENT_MANIFEST_DIRECTORY)
}

/// 判断是否落在 rustup 引导目录内。
pub fn is_rustup_bootstrap_file(relative: &str) -> bool {
    normalize_path_key(relative).is_ok_and(|normalized| {
        normalized == RUSTUP_UPDATE_BOOTSTRAP_ROOT
            || normalized.starts_with(&format!("{RUSTUP_UPDATE_BOOTSTRAP_ROOT}/"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_directory_is_protected() {
        assert!(is_rustup_bootstrap_file(
            "rustup/update-cache/dist/x86_64-unknown-linux-gnu/rustup-init"
        ));
        assert!(is_rustup_bootstrap_file("./rustup/update-cache/dist"));
        assert!(!is_rustup_bootstrap_file(
            "rustup/update-cache/release-stable.toml"
        ));
        assert!(!is_rustup_bootstrap_file(
            "rustup/update-cache/distribution/a"
        ));
    }

    #[test]
    fn derived_client_manifest_is_detected_at_any_depth() {
        assert!(is_derived_client_manifest(
            "rustup/dist-cache/client-manifests/2024-06-13/channel-rust-stable.toml"
        ));
        assert!(is_derived_client_manifest(
            "cargo/proxy-cache/client-manifests/a"
        ));
        assert!(!is_derived_client_manifest(
            "rustup/dist-cache/2024-06-13/a.toml"
        ));
    }

    #[test]
    fn report_counts_deleted_entries() {
        let report = ProxyCacheCleanupReport {
            expired_entries: 2,
            capacity_entries: 3,
            orphan_files: 1,
            temporary_files: 0,
            manual_entries: 4,
            retained_entries: 0,
            bytes_freed: 42,
        };
        assert_eq!(report.deleted_entries(), 9);
        assert!(!report.is_empty());
        assert!(ProxyCacheCleanupReport::default().is_empty());
    }
}
