//! rustup 代理缓存管理：列出已拉取的 dist/update 缓存，并按需裁剪。
//!
//! 列表只暴露 rustup 相关命名空间（dist / update / manifest），裁剪复用
//! `ProxyCacheCleanupService::trim_entries` 的安全判据：正在下载的路径、
//! 引导目录与仍被快照引用的文件都不会被删除，只计入 `retained`。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use cratestack_common::{
    AppError, ErrorCode, PageResult, normalize_relative_slash_path, validate_relative_slash_path,
};
use cratestack_config::Config;
use cratestack_infra::entity::{proxy_cache_entry, rustup_package_file, rustup_snapshot};
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::storage_relative_slash_path;
use cratestack_platform::proxy::{
    ProxyCacheCleanupReport, ProxyCacheCleanupService, ProxyCacheEntryState,
    ProxyCacheMetadataService, ProxyCacheNamespace, ProxyRuntime, is_rustup_bootstrap_file,
    normalize_path_key,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};

use crate::cache_discovery::{
    DiscoveryFile, FILE_TYPE_OTHER, LocalManifestScan, dist_pull_url_for_cache_key,
    dist_relative_path, file_type_label, file_type_of, normalize_storage_key, pull_url_for,
    scan_local_manifests,
};
use crate::manifest::{DIST_MANIFEST_SCAN_DEPTH, collect_manifests};
use crate::path::{DIST_CACHE_ROOT, DIST_DIRECTORY, dist_cache_path, identity_from_path};
use crate::registry::PACKAGE_FILE_STATUS_DOWNLOADED;
use crate::snapshot_scope::snapshot_file_cache_paths;

/// 缓存来源：代理缓存表。
pub const CACHE_SOURCE_PROXY: i32 = 1;
/// 缓存来源：快照包文件。
pub const CACHE_SOURCE_SNAPSHOT_FILE: i32 = 2;
/// 缓存来源：本地 manifest 文件。
pub const CACHE_SOURCE_LOCAL_MANIFEST: i32 = 3;

/// 来源标签。
pub fn source_label(code: i32) -> Option<&'static str> {
    match code {
        CACHE_SOURCE_PROXY => Some("proxy_cache"),
        CACHE_SOURCE_SNAPSHOT_FILE => Some("snapshot_file"),
        CACHE_SOURCE_LOCAL_MANIFEST => Some("local_manifest"),
        _ => None,
    }
}

/// 列表默认每页数量。
pub const CACHE_DEFAULT_PAGE_SIZE: u64 = 20;
/// 列表每页上限。
pub const CACHE_MAX_PAGE_SIZE: u64 = 200;
/// 单次裁剪允许选中的条目上限。
pub const CACHE_TRIM_MAX_ENTRIES: usize = 500;

/// rustup 缓存条目视图。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheEntryView {
    /// 缓存条目 ID；本地 manifest 为 0。
    pub id: i64,
    /// 来源 code：1 代理缓存、2 快照包文件、3 本地 manifest。
    pub source: i32,
    /// 来源标签。
    pub source_label: String,
    /// 命名空间 code：4 dist、5 update、6 manifest。
    pub namespace: i32,
    /// 命名空间标签。
    pub namespace_label: String,
    /// 缓存键。
    pub cache_key: String,
    /// 存储相对路径。
    pub storage_path: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// SHA-256；本地 manifest 未计算时为空串。
    pub sha256: String,
    /// 内容类型。
    pub content_type: Option<String>,
    /// 条目状态 code。
    pub state: i32,
    /// 条目状态标签。
    pub state_label: Option<String>,
    /// 来源代理仓库 ID。
    pub source_proxy_repository_id: Option<i64>,
    /// 来源代理仓库编码。
    pub source_proxy_code: Option<String>,
    /// 来源上游根地址。
    pub source_upstream_root: Option<String>,
    /// 最近访问时间。
    pub last_access_at: DateTime<Utc>,
    /// 新鲜期截止时间。
    pub expires_at: DateTime<Utc>,
    /// 完整下载时间。
    pub fetched_at: DateTime<Utc>,
    /// 包名，如 rustc、cargo、rust-std。
    pub package_name: Option<String>,
    /// 工具链版本。
    pub package_version: Option<String>,
    /// 组件类型。
    pub component_kind: Option<String>,
    /// 宿主平台 triple。
    pub host_triple: Option<String>,
    /// 目标平台 triple。
    pub target_triple: Option<String>,
    /// 文件名。
    pub file_name: Option<String>,
    /// 文件类型 code：1 manifest、2 checksum、3 archive、4 executable、5 other。
    pub file_type: i32,
    /// 文件类型标签。
    pub file_type_label: Option<String>,
    /// 缓存端点下载地址。
    pub download_url: String,
    /// rustup 原始协议拉取地址。
    pub pull_url: Option<String>,
}

impl RustupCacheEntryView {
    /// 由代理缓存实体行构造视图。
    pub fn from_model(model: &proxy_cache_entry::Model) -> Self {
        let file_name = file_name_of_storage_path(&model.storage_path);
        let file_type = file_name
            .as_deref()
            .map(file_type_of)
            .unwrap_or(FILE_TYPE_OTHER);
        let package_version = file_name
            .as_deref()
            .filter(|value| value.ends_with(".toml"))
            .and_then(identity_from_path)
            .map(|identity| identity.to_string());
        Self {
            id: model.id,
            source: CACHE_SOURCE_PROXY,
            source_label: source_label(CACHE_SOURCE_PROXY)
                .unwrap_or("proxy_cache")
                .to_owned(),
            namespace: model.namespace,
            namespace_label: ProxyCacheNamespace::from_code(model.namespace)
                .map(|namespace| namespace.label().to_owned())
                .unwrap_or_else(|_| format!("unknown-{}", model.namespace)),
            cache_key: model.cache_key.clone(),
            storage_path: model.storage_path.clone(),
            size_bytes: model.size_bytes,
            sha256: model.sha256.clone(),
            content_type: model.content_type.clone(),
            state: model.state,
            state_label: state_label(model.state).map(str::to_owned),
            source_proxy_repository_id: model.source_proxy_repository_id,
            source_proxy_code: model.source_proxy_code.clone(),
            source_upstream_root: model.source_upstream_root.clone(),
            last_access_at: millis_to_datetime(model.last_access_at),
            expires_at: millis_to_datetime(model.expires_at),
            fetched_at: millis_to_datetime(model.fetched_at),
            package_name: None,
            package_version,
            component_kind: None,
            host_triple: None,
            target_triple: None,
            file_name,
            file_type,
            file_type_label: file_type_label(file_type).map(str::to_owned),
            download_url: cache_entry_download_url(CACHE_SOURCE_PROXY, model.id),
            pull_url: pull_url_for(&model.storage_path, model.namespace),
        }
    }

    fn source_priority(&self) -> u8 {
        source_priority_for(self.source)
    }
}

fn source_priority_for(source: i32) -> u8 {
    match source {
        CACHE_SOURCE_SNAPSHOT_FILE => 3,
        CACHE_SOURCE_PROXY => 2,
        _ => 1,
    }
}

/// 构造缓存条目下载地址。
pub fn cache_entry_download_url(source: i32, id: i64) -> String {
    format!("/api/rustup/cache/entries/{source}/{id}/download")
}

/// 从存储路径取文件名。
fn file_name_of_storage_path(path: &str) -> Option<String> {
    path.trim()
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 缓存列表汇总。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheSummaryView {
    /// 条目总数。
    pub total_entries: u64,
    /// 占用字节数。
    pub total_bytes: i64,
}

/// 缓存列表响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCachePageView {
    /// 分页数据。
    pub page: PageResult<RustupCacheEntryView>,
    /// 汇总信息。
    pub summary: RustupCacheSummaryView,
}

/// 已缓存清单发现条目视图。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheDiscoveryEntryView {
    /// 来源 manifest 的存储相对路径。
    pub manifest_storage_path: String,
    /// 来源 manifest 的版本或 channel 标识。
    pub manifest_version: String,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 包名。
    pub package_name: String,
    /// 组件类型。
    pub component_kind: String,
    /// 宿主平台 triple。
    pub host_triple: String,
    /// 目标平台 triple。
    pub target_triple: String,
    /// 文件名。
    pub file_name: String,
    /// 上游地址。
    pub upstream_url: String,
    /// manifest 声明的 SHA-256。
    pub sha256: Option<String>,
    /// manifest 声明的字节数。
    pub size_bytes: i64,
    /// manifest 是否声明可用。
    pub available: bool,
    /// 文件类型 code。
    pub file_type: i32,
    /// 文件类型标签。
    pub file_type_label: Option<String>,
    /// 目标文件是否已存在于本地缓存。
    pub cached: bool,
    /// 本地文件实际字节数。
    pub cached_size_bytes: Option<i64>,
    /// 目标缓存相对路径。
    pub storage_path: String,
    /// 匹配到的缓存条目来源 code。
    pub cache_source: Option<i32>,
    /// 匹配到的缓存条目 ID。
    pub cache_entry_id: Option<i64>,
    /// 可直接下载的地址：已缓存走缓存端点，否则走协议拉取地址。
    pub download_url: String,
    /// rustup 协议拉取地址。
    pub pull_url: String,
}

/// 已缓存清单发现汇总。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheDiscoverySummaryView {
    /// 清单文件总数。
    pub total_entries: u64,
    /// 已缓存文件数。
    pub cached_entries: u64,
    /// 已缓存文件字节数。
    pub cached_bytes: i64,
}

/// 已缓存清单发现响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheDiscoveryPageView {
    /// 分页数据。
    pub page: PageResult<RustupCacheDiscoveryEntryView>,
    /// 汇总信息。
    pub summary: RustupCacheDiscoverySummaryView,
}

/// 已缓存清单发现查询条件。
#[derive(Debug, Clone, Default)]
pub struct RustupCacheDiscoveryQuery {
    /// 快照 ID；指定时以该快照包文件作为发现数据源。
    pub snapshot_id: Option<i64>,
    /// 关键字。
    pub keyword: Option<String>,
    /// 版本，包含匹配。
    pub version: Option<String>,
    /// 平台 triple，精确匹配宿主或目标平台。
    pub platform: Option<String>,
    /// 组件，包名包含或组件类型精确匹配。
    pub component: Option<String>,
    /// 文件类型 code。
    pub file_type: Option<i32>,
    /// 是否已缓存。
    pub cached: Option<bool>,
    /// 页码，从 1 开始。
    pub page: u64,
    /// 每页数量。
    pub size: u64,
}

/// 缓存下载解析结果。
#[derive(Debug, Clone)]
pub struct RustupCacheDownload {
    /// 文件绝对路径。
    pub path: PathBuf,
    /// 下载文件名。
    pub file_name: String,
    /// 已带引号的 ETag。
    pub etag: Option<String>,
}

/// 缓存裁剪请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct TrimRustupCacheRequest {
    /// 指定要删除的缓存条目 ID。
    #[serde(default)]
    pub entry_ids: Vec<i64>,
    /// 删除指定代理仓库拉取的缓存。
    pub proxy_repository_id: Option<i64>,
    /// 删除指定命名空间的缓存：4 dist、5 update、6 manifest。
    pub namespace: Option<i32>,
    /// 删除该时间点之前拉取的缓存。
    pub before: Option<DateTime<Utc>>,
    /// 是否真的执行删除；为 false 时只统计将命中的条目。
    #[serde(default)]
    pub dry_run: bool,
}

/// 缓存裁剪结果。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct TrimRustupCacheView {
    /// 命中的条目数。
    pub matched_entries: u64,
    /// 实际删除的条目数。
    pub deleted_entries: u64,
    /// 因仍被引用而保留的条目数。
    pub retained_entries: u64,
    /// 释放的字节数。
    pub bytes_freed: i64,
    /// 是否为演练。
    pub dry_run: bool,
}

impl TrimRustupCacheView {
    /// 由清理报告与命中数构造视图。
    pub fn from_report(matched: u64, report: &ProxyCacheCleanupReport, dry_run: bool) -> Self {
        Self {
            matched_entries: matched,
            deleted_entries: u64::try_from(report.manual_entries).unwrap_or(u64::MAX),
            retained_entries: u64::try_from(report.retained_entries).unwrap_or(u64::MAX),
            bytes_freed: i64::try_from(report.bytes_freed).unwrap_or(i64::MAX),
            dry_run,
        }
    }

    /// 由演练计划构造视图。
    ///
    /// `bytes_freed` 取条目登记的 `size_bytes` 之和（计划值）；真实执行时以磁盘上实际
    /// 释放的字节为准，两者可能因为文件缺失或大小漂移而不相等。
    pub fn from_plan(plan: &TrimRustupCachePlan) -> Self {
        Self {
            matched_entries: plan.matched_entries,
            deleted_entries: plan.deletable_entries,
            retained_entries: plan.retained_entries,
            bytes_freed: plan.bytes_freed,
            dry_run: true,
        }
    }
}

/// 裁剪计划：演练与真实执行共用同一套安全判据。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrimRustupCachePlan {
    /// 命中的条目数。
    pub matched_entries: u64,
    /// 计划删除的条目数（真实执行时即 `deleted_entries`）。
    pub deletable_entries: u64,
    /// 因仍被引用或路径非法而保留的条目数。
    pub retained_entries: u64,
    /// 计划释放的字节数（按条目登记的 `size_bytes` 累计）。
    pub bytes_freed: i64,
}

/// 按与 `ProxyCacheCleanupService::delete_entry_if_safe` 一致的安全判据分类条目。
///
/// 判定顺序与真实删除链路完全相同：路径非法（空/含 NUL/越出存储根）→ 保留，
/// 正在下载、rustup 引导文件、仍被领域表引用 → 保留，其余计入可删除。
/// 只有「可删除」的条目才累加 `size_bytes`，因此演练结果的字节数是保守估计。
pub fn classify_trim_entries(
    entries: &[proxy_cache_entry::Model],
    referenced: &HashSet<String>,
    active: &cratestack_platform::proxy::ActiveCachePaths,
    is_resolvable: impl Fn(&str) -> bool,
) -> TrimRustupCachePlan {
    let mut plan = TrimRustupCachePlan {
        matched_entries: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        ..Default::default()
    };
    for entry in entries {
        let raw = entry.storage_path.trim();
        let normalized = normalize_path_key(raw).unwrap_or_default();
        let deletable = !raw.is_empty()
            && !raw.contains('\0')
            && !normalized.is_empty()
            && is_resolvable(&normalized)
            && !active.contains(&normalized)
            && !is_rustup_bootstrap_file(&normalized)
            && !referenced.contains(&normalized);
        if deletable {
            plan.deletable_entries = plan.deletable_entries.saturating_add(1);
            plan.bytes_freed = plan.bytes_freed.saturating_add(entry.size_bytes.max(0));
        } else {
            plan.retained_entries = plan.retained_entries.saturating_add(1);
        }
    }
    plan
}

/// 缓存列表查询条件。
#[derive(Debug, Clone, Default)]
pub struct RustupCacheQuery {
    /// 快照 ID；指定时只保留属于该快照的缓存条目。
    pub snapshot_id: Option<i64>,
    /// 关键字，匹配缓存键、存储路径与文件语义。
    pub keyword: Option<String>,
    /// 命名空间 code。
    pub namespace: Option<i32>,
    /// 来源代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 来源 code：1 代理缓存、2 快照包文件、3 本地 manifest。
    pub source: Option<i32>,
    /// 版本，包含匹配。
    pub version: Option<String>,
    /// 平台 triple，精确匹配宿主或目标平台。
    pub platform: Option<String>,
    /// 组件，包名包含或组件类型精确匹配。
    pub component: Option<String>,
    /// 文件类型 code。
    pub file_type: Option<i32>,
    /// 页码，从 1 开始。
    pub page: u64,
    /// 每页数量。
    pub size: u64,
}

/// rustup 缓存管理服务。
#[derive(Debug, Clone)]
pub struct RustupCacheService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
    runtime: Arc<ProxyRuntime>,
}

impl RustupCacheService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let runtime = ProxyRuntime::from_config(&config);
        Self {
            db,
            storage,
            config,
            runtime,
        }
    }

    /// 注入共享的代理运行期状态，与其他服务共享活跃下载路径。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.runtime = runtime;
        self
    }

    /// 分页查询 rustup 缓存条目。
    pub async fn list(&self, query: &RustupCacheQuery) -> Result<RustupCachePageView, AppError> {
        validate_cache_filters(query.namespace, query.source, query.file_type)?;
        let size = clamp_page_size(query.size);
        let page = query.page.max(1);
        let (mut entries, _) = self.load_merged_entries().await?;
        let snapshot_paths = match query.snapshot_id {
            Some(snapshot_id) => Some(self.snapshot_storage_paths(snapshot_id).await?),
            None => None,
        };
        if let Some(paths) = &snapshot_paths {
            entries.retain(|entry| {
                let key = normalize_storage_key(&entry.storage_path);
                !key.is_empty() && paths.contains(&key)
            });
        }
        let summary = summary_of(&entries);
        entries.retain(|entry| matches_cache_query(entry, query));
        entries.sort_by(entry_order);
        let total = u64::try_from(entries.len()).unwrap_or(u64::MAX);
        let offset = pagination_offset(page, size);
        let items = entries
            .into_iter()
            .skip(offset)
            .take(usize::try_from(size).unwrap_or(usize::MAX))
            .collect();
        Ok(RustupCachePageView {
            page: PageResult::new(items, page, size, total),
            summary,
        })
    }

    /// 统计 rustup 缓存总量（统一缓存视图，按存储路径去重）。
    pub async fn summary(&self) -> Result<RustupCacheSummaryView, AppError> {
        self.load_summary().await
    }

    /// 基于本地已缓存 manifest 的发现视图，支持检索已声明文件并直接拉取。
    pub async fn discovery(
        &self,
        query: &RustupCacheDiscoveryQuery,
    ) -> Result<RustupCacheDiscoveryPageView, AppError> {
        validate_file_type(query.file_type)?;
        let size = clamp_page_size(query.size);
        let page = query.page.max(1);
        let mut items: Vec<RustupCacheDiscoveryEntryView> = match query.snapshot_id {
            Some(snapshot_id) => self.snapshot_discovery_items(snapshot_id).await?,
            None => {
                let root = self.storage.root();
                let scan = tokio::task::spawn_blocking(move || scan_local_manifests(&root))
                    .await
                    .map_err(|error| {
                        tracing::error!(%error, "扫描 rustup 本地 manifest 失败");
                        AppError::with_message(
                            ErrorCode::InternalError,
                            "扫描 rustup 本地 manifest 失败",
                        )
                    })??;
                if scan.files.is_empty() {
                    Vec::new()
                } else {
                    let allowed: HashSet<String> = scan.files.keys().cloned().collect();
                    let entry_index = self.load_discovery_entry_index(Some(&allowed)).await?;
                    scan.files
                        .values()
                        .map(|file| discovery_entry(file, &entry_index))
                        .collect()
                }
            }
        };
        let summary = RustupCacheDiscoverySummaryView {
            total_entries: u64::try_from(items.len()).unwrap_or(u64::MAX),
            cached_entries: u64::try_from(items.iter().filter(|item| item.cached).count())
                .unwrap_or(u64::MAX),
            cached_bytes: items
                .iter()
                .filter(|item| item.cached)
                .fold(0_i64, |total, item| {
                    total.saturating_add(item.cached_size_bytes.unwrap_or(0).max(0))
                }),
        };
        items.retain(|item| matches_discovery_query(item, query));
        items.sort_by(|left, right| {
            right
                .manifest_version
                .cmp(&left.manifest_version)
                .then_with(|| left.manifest_storage_path.cmp(&right.manifest_storage_path))
                .then_with(|| left.storage_path.cmp(&right.storage_path))
        });
        let total = u64::try_from(items.len()).unwrap_or(u64::MAX);
        let offset = pagination_offset(page, size);
        let page_items = items
            .into_iter()
            .skip(offset)
            .take(usize::try_from(size).unwrap_or(usize::MAX))
            .collect();
        Ok(RustupCacheDiscoveryPageView {
            page: PageResult::new(page_items, page, size, total),
            summary,
        })
    }

    async fn snapshot_storage_paths(&self, snapshot_id: i64) -> Result<HashSet<String>, AppError> {
        let rows = rustup_package_file::Entity::find()
            .select_only()
            .column(rustup_package_file::Column::StoragePath)
            .column(rustup_package_file::Column::UpstreamUrl)
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
            .into_tuple::<(Option<String>, String)>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(rows
            .into_iter()
            .flat_map(|(storage_path, upstream_url)| {
                snapshot_file_cache_paths_from_parts(storage_path.as_deref(), &upstream_url)
            })
            .map(|path| normalize_storage_key(&path))
            .filter(|key| !key.is_empty())
            .collect())
    }

    async fn snapshot_discovery_items(
        &self,
        snapshot_id: i64,
    ) -> Result<Vec<RustupCacheDiscoveryEntryView>, AppError> {
        let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::with_message(ErrorCode::ArtifactFileNotFound, "快照不存在"))?;
        let files = rustup_package_file::Entity::find()
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut allowed = HashSet::new();
        for row in &files {
            for path in snapshot_file_cache_paths(row) {
                allowed.insert(normalize_storage_key(&path));
            }
        }
        let entry_index = self.load_discovery_entry_index(Some(&allowed)).await?;
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || {
            files
                .iter()
                .map(|row| snapshot_discovery_entry(row, &snapshot, &storage, &entry_index))
                .collect()
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "构造快照缓存发现视图失败");
            AppError::with_message(ErrorCode::InternalError, "构造快照缓存发现视图失败")
        })
    }

    /// 只加载发现视图需要的路径索引列，并在数据库侧按状态过滤快照包文件。
    async fn load_discovery_entry_index(
        &self,
        allowed: Option<&HashSet<String>>,
    ) -> Result<HashMap<String, (i32, i64)>, AppError> {
        if allowed.is_some_and(HashSet::is_empty) {
            return Ok(HashMap::new());
        }
        let proxy_rows = proxy_cache_entry::Entity::find()
            .select_only()
            .column(proxy_cache_entry::Column::Id)
            .column(proxy_cache_entry::Column::StoragePath)
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()))
            .order_by_desc(proxy_cache_entry::Column::LastAccessAt)
            .order_by_desc(proxy_cache_entry::Column::Id)
            .into_tuple::<(i64, String)>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let package_rows = rustup_package_file::Entity::find()
            .select_only()
            .column(rustup_package_file::Column::Id)
            .column(rustup_package_file::Column::StoragePath)
            .filter(rustup_package_file::Column::Status.eq(PACKAGE_FILE_STATUS_DOWNLOADED))
            .filter(rustup_package_file::Column::StoragePath.is_not_null())
            .into_tuple::<(i64, Option<String>)>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut index: HashMap<String, (i32, i64)> =
            HashMap::with_capacity(proxy_rows.len().saturating_add(package_rows.len()));
        for (id, storage_path) in proxy_rows {
            let key = normalize_storage_key(&storage_path);
            if allowed.is_some_and(|keys| !keys.contains(&key)) {
                continue;
            }
            index.entry(key).or_insert((CACHE_SOURCE_PROXY, id));
        }
        for (id, storage_path) in package_rows {
            let Some(storage_path) = storage_path
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let key = normalize_storage_key(storage_path);
            if allowed.is_some_and(|keys| !keys.contains(&key)) {
                continue;
            }
            // 快照包文件优先级高于代理缓存；同一优先级仍保留先出现的条目。
            if matches!(index.get(&key), Some((CACHE_SOURCE_SNAPSHOT_FILE, _))) {
                continue;
            }
            index.insert(key, (CACHE_SOURCE_SNAPSHOT_FILE, id));
        }
        Ok(index)
    }

    /// 解析统一缓存条目的下载文件；source=1 代理缓存、2 快照包文件。
    pub async fn prepare_download(
        &self,
        source: i32,
        id: i64,
    ) -> Result<RustupCacheDownload, AppError> {
        match source {
            CACHE_SOURCE_PROXY => {
                let row = proxy_cache_entry::Entity::find_by_id(id)
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)?
                    .ok_or_else(|| cache_file_not_found("缓存条目不存在"))?;
                let namespace = ProxyCacheNamespace::from_code(row.namespace)
                    .map_err(|_| cache_file_not_found("缓存条目不存在"))?;
                if !is_rustup_namespace(namespace) {
                    return Err(cache_file_not_found("缓存条目不存在"));
                }
                self.prepare_storage_path(&row.storage_path, Some(&row.sha256), false)
                    .await
            }
            CACHE_SOURCE_SNAPSHOT_FILE => {
                let row = rustup_package_file::Entity::find_by_id(id)
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)?
                    .ok_or_else(|| cache_file_not_found("快照文件不存在"))?;
                if row.status != PACKAGE_FILE_STATUS_DOWNLOADED {
                    return Err(cache_file_not_found("快照文件尚未下载完成"));
                }
                let storage_path = row
                    .storage_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| cache_file_not_found("快照文件不存在"))?;
                self.prepare_storage_path(storage_path, row.sha256.as_deref(), false)
                    .await
            }
            _ => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("不支持的缓存来源: {source}"),
            )),
        }
    }

    /// 解析本地 manifest 文件下载；relative 为 dist 目录下的相对路径。
    pub async fn prepare_local_manifest_download(
        &self,
        relative: &str,
    ) -> Result<RustupCacheDownload, AppError> {
        let relative = relative.trim().trim_start_matches('/');
        if relative.is_empty()
            || relative.contains('\\')
            || relative.contains('\0')
            || !relative.to_ascii_lowercase().ends_with(".toml")
            || validate_relative_slash_path(relative).is_err()
        {
            return Err(cache_file_not_found("本地 manifest 不存在"));
        }
        let storage_path = format!(
            "{DIST_CACHE_ROOT}/{}/{relative}",
            crate::path::DIST_DIRECTORY
        );
        self.prepare_storage_path(&storage_path, None, true).await
    }

    async fn prepare_storage_path(
        &self,
        storage_path: &str,
        known_sha256: Option<&str>,
        compute_sha256: bool,
    ) -> Result<RustupCacheDownload, AppError> {
        let trimmed = storage_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(cache_file_not_found("缓存文件不存在"));
        }
        let owned = normalize_relative_slash_path(trimmed)
            .map_err(|_| cache_file_not_found("缓存文件不存在"))?;
        let storage = self.storage.clone();
        let (path, exists, computed_sha256) = tokio::task::spawn_blocking(
            move || -> Result<(PathBuf, bool, Option<String>), AppError> {
                let path = storage
                    .resolve(Path::new(&owned))
                    .map_err(|_| cache_file_not_found("缓存文件不存在"))?;
                let exists = path.is_file();
                let computed = if compute_sha256 && exists {
                    Some(cratestack_infra::storage::sha256_file(&path)?)
                } else {
                    None
                };
                Ok((path, exists, computed))
            },
        )
        .await
        .map_err(|error| {
            tracing::error!(%error, "解析缓存下载文件失败");
            AppError::with_message(ErrorCode::InternalError, "解析缓存下载文件失败")
        })??;
        if !exists {
            return Err(cache_file_not_found("缓存文件不存在"));
        }
        let file_name =
            file_name_of_storage_path(trimmed).unwrap_or_else(|| "cache.bin".to_owned());
        let etag_value = known_sha256
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or(computed_sha256);
        let etag = etag_value.map(|value| format!("\"{}\"", value.trim_matches('"')));
        Ok(RustupCacheDownload {
            path,
            file_name,
            etag,
        })
    }

    /// 汇总计数只读取必要列和 manifest 元数据，不构造完整条目视图。
    async fn load_summary(&self) -> Result<RustupCacheSummaryView, AppError> {
        let proxy_rows = proxy_cache_entry::Entity::find()
            .select_only()
            .column(proxy_cache_entry::Column::Id)
            .column(proxy_cache_entry::Column::StoragePath)
            .column(proxy_cache_entry::Column::SizeBytes)
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()))
            .order_by_desc(proxy_cache_entry::Column::LastAccessAt)
            .order_by_desc(proxy_cache_entry::Column::Id)
            .into_tuple::<(i64, String, i64)>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let package_rows = rustup_package_file::Entity::find()
            .select_only()
            .column(rustup_package_file::Column::Id)
            .column(rustup_package_file::Column::StoragePath)
            .column(rustup_package_file::Column::SizeBytes)
            .filter(rustup_package_file::Column::Status.eq(PACKAGE_FILE_STATUS_DOWNLOADED))
            .filter(rustup_package_file::Column::StoragePath.is_not_null())
            .into_tuple::<(i64, Option<String>, i64)>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let root = self.storage.root();
        let local_manifests =
            tokio::task::spawn_blocking(move || scan_local_manifest_metadata(&root))
                .await
                .map_err(|error| {
                    tracing::error!(%error, "扫描 rustup 本地 manifest 失败");
                    AppError::with_message(
                        ErrorCode::InternalError,
                        "扫描 rustup 本地 manifest 失败",
                    )
                })??;
        let mut summary = SummaryAccumulator::new();
        for (storage_path, size_bytes) in local_manifests {
            if local_manifest_identity(&storage_path).is_none() {
                continue;
            }
            summary.insert(
                merged_entry_key(&storage_path, CACHE_SOURCE_LOCAL_MANIFEST, 0),
                source_priority_for(CACHE_SOURCE_LOCAL_MANIFEST),
                size_bytes,
            );
        }
        for (id, storage_path, size_bytes) in proxy_rows {
            summary.insert(
                merged_entry_key(&storage_path, CACHE_SOURCE_PROXY, id),
                source_priority_for(CACHE_SOURCE_PROXY),
                size_bytes,
            );
        }
        for (id, storage_path, size_bytes) in package_rows {
            let Some(storage_path) = storage_path
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            summary.insert(
                merged_entry_key(storage_path, CACHE_SOURCE_SNAPSHOT_FILE, id),
                source_priority_for(CACHE_SOURCE_SNAPSHOT_FILE),
                size_bytes,
            );
        }
        Ok(summary.finish())
    }

    async fn load_merged_entries(
        &self,
    ) -> Result<(Vec<RustupCacheEntryView>, LocalManifestScan), AppError> {
        let proxy_rows = proxy_cache_entry::Entity::find()
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()))
            .order_by_desc(proxy_cache_entry::Column::LastAccessAt)
            .order_by_desc(proxy_cache_entry::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let package_rows = rustup_package_file::Entity::find()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut snapshot_ids: Vec<i64> = package_rows.iter().map(|row| row.snapshot_id).collect();
        snapshot_ids.sort_unstable();
        snapshot_ids.dedup();
        let snapshot_versions: HashMap<i64, String> = if snapshot_ids.is_empty() {
            HashMap::new()
        } else {
            rustup_snapshot::Entity::find()
                .select_only()
                .column(rustup_snapshot::Column::Id)
                .column(rustup_snapshot::Column::Version)
                .filter(rustup_snapshot::Column::Id.is_in(snapshot_ids))
                .into_tuple::<(i64, String)>()
                .all(&self.db)
                .await
                .map_err(map_db_error)?
                .into_iter()
                .collect()
        };
        let root = self.storage.root();
        let scan = tokio::task::spawn_blocking(move || scan_local_manifests(&root))
            .await
            .map_err(|error| {
                tracing::error!(%error, "扫描 rustup 本地 manifest 失败");
                AppError::with_message(ErrorCode::InternalError, "扫描 rustup 本地 manifest 失败")
            })??;
        let scan_files = &scan.files;
        let mut package_semantic: HashMap<String, &rustup_package_file::Model> =
            HashMap::with_capacity(package_rows.len());
        for row in &package_rows {
            for path in snapshot_file_cache_paths(row) {
                let key = normalize_storage_key(&path);
                if !key.is_empty() {
                    package_semantic.entry(key).or_insert(row);
                }
            }
        }
        let mut merged: HashMap<String, RustupCacheEntryView> = HashMap::with_capacity(
            scan.manifests
                .len()
                .saturating_add(proxy_rows.len())
                .saturating_add(package_rows.len()),
        );
        for manifest in &scan.manifests {
            if let Some(entry) = local_manifest_entry(manifest) {
                let key = merged_entry_key(&entry.storage_path, entry.source, entry.id);
                insert_merged_entry(&mut merged, key, entry);
            }
        }
        for model in &proxy_rows {
            let normalized = normalize_storage_key(&model.storage_path);
            let mut view = RustupCacheEntryView::from_model(model);
            if let Some(file) = scan_files.get(&normalized) {
                enrich_proxy_view(&mut view, file);
            }
            if let Some(row) = package_semantic.get(&normalized) {
                enrich_proxy_from_package(&mut view, row, &snapshot_versions);
            }
            let key = if normalized.is_empty() {
                format!("__entry:{}:{}", CACHE_SOURCE_PROXY, model.id)
            } else {
                normalized
            };
            insert_merged_entry(&mut merged, key, view);
        }
        for row in &package_rows {
            if row.status != PACKAGE_FILE_STATUS_DOWNLOADED {
                continue;
            }
            if let Some(entry) = snapshot_package_entry(row, &snapshot_versions) {
                let key = merged_entry_key(&entry.storage_path, entry.source, entry.id);
                insert_merged_entry(&mut merged, key, entry);
            }
        }
        let entries = merged.into_values().collect();
        Ok((entries, scan))
    }

    /// 按条件裁剪缓存。
    pub async fn trim(
        &self,
        request: &TrimRustupCacheRequest,
    ) -> Result<TrimRustupCacheView, AppError> {
        let entries = self.select_for_trim(request).await?;
        if request.dry_run {
            // 演练必须走与真实执行完全相同的判据，否则「演练说能删、执行却保留」会误导操作者。
            let plan = self.plan_trim(&entries).await;
            return Ok(TrimRustupCacheView::from_plan(&plan));
        }
        let matched = u64::try_from(entries.len()).unwrap_or(u64::MAX);
        let service = ProxyCacheCleanupService::new(
            self.db.clone(),
            self.storage.clone(),
            self.config.proxy.cache.clone(),
            self.runtime.active_paths(),
        );
        let report = service.trim_entries(&entries).await?;
        Ok(TrimRustupCacheView::from_report(matched, &report, false))
    }

    /// 只计算、不落盘：判定每一条命中缓存是否会被真实裁剪删除。
    async fn plan_trim(&self, entries: &[proxy_cache_entry::Model]) -> TrimRustupCachePlan {
        let candidates: Vec<String> = entries
            .iter()
            .map(|entry| entry.storage_path.trim().to_owned())
            .filter(|value| !value.is_empty())
            .collect();
        let metadata = ProxyCacheMetadataService::new(
            self.db.clone(),
            self.storage.clone(),
            self.config.proxy.cache.last_access_update_interval_ms,
        );
        let referenced = metadata.find_domain_referenced_paths(&candidates).await;
        let storage = &self.storage;
        classify_trim_entries(
            entries,
            &referenced,
            &self.runtime.active_paths(),
            |normalized| storage.resolve(Path::new(normalized)).is_ok(),
        )
    }

    async fn select_for_trim(
        &self,
        request: &TrimRustupCacheRequest,
    ) -> Result<Vec<proxy_cache_entry::Model>, AppError> {
        let mut ids: Vec<i64> = Vec::new();
        for id in &request.entry_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        if !ids.is_empty() {
            if ids.len() > CACHE_TRIM_MAX_ENTRIES {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    format!("单次最多裁剪 {CACHE_TRIM_MAX_ENTRIES} 条缓存"),
                ));
            }
            let rows = proxy_cache_entry::Entity::find()
                .filter(proxy_cache_entry::Column::Id.is_in(ids))
                .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(rows);
        }
        let mut select = proxy_cache_entry::Entity::find()
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()));
        if let Some(namespace) = request.namespace {
            let namespace = ProxyCacheNamespace::from_code(namespace)?;
            if !is_rustup_namespace(namespace) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("只支持 rustup 缓存命名空间，收到: {}", namespace.code()),
                ));
            }
            select = select.filter(proxy_cache_entry::Column::Namespace.eq(namespace.code()));
        }
        if let Some(proxy_id) = request.proxy_repository_id {
            select = select.filter(proxy_cache_entry::Column::SourceProxyRepositoryId.eq(proxy_id));
        }
        if let Some(before) = request.before {
            select =
                select.filter(proxy_cache_entry::Column::FetchedAt.lt(before.timestamp_millis()));
        }
        if request.namespace.is_none()
            && request.proxy_repository_id.is_none()
            && request.before.is_none()
        {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "裁剪缓存需要指定条目 ID，或至少一个筛选条件（代理、命名空间、时间）",
            ));
        }
        let rows = select
            .order_by_asc(proxy_cache_entry::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if rows.len() > CACHE_TRIM_MAX_ENTRIES {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!(
                    "命中 {} 条缓存，超过单次裁剪上限 {CACHE_TRIM_MAX_ENTRIES} 条，请缩小范围",
                    rows.len()
                ),
            ));
        }
        Ok(rows)
    }
}

fn validate_cache_filters(
    namespace: Option<i32>,
    source: Option<i32>,
    file_type: Option<i32>,
) -> Result<(), AppError> {
    if let Some(namespace) = namespace {
        let namespace = ProxyCacheNamespace::from_code(namespace)?;
        if !is_rustup_namespace(namespace) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("只支持 rustup 缓存命名空间，收到: {}", namespace.code()),
            ));
        }
    }
    if let Some(source) = source
        && !(CACHE_SOURCE_PROXY..=CACHE_SOURCE_LOCAL_MANIFEST).contains(&source)
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("不支持的缓存来源: {source}"),
        ));
    }
    validate_file_type(file_type)
}

fn validate_file_type(file_type: Option<i32>) -> Result<(), AppError> {
    if let Some(file_type) = file_type
        && !(crate::cache_discovery::FILE_TYPE_MANIFEST..=crate::cache_discovery::FILE_TYPE_OTHER)
            .contains(&file_type)
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("不支持的文件类型: {file_type}"),
        ));
    }
    Ok(())
}

fn cache_file_not_found(message: impl Into<String>) -> AppError {
    AppError::with_message(ErrorCode::ArtifactFileNotFound, message)
}

fn pagination_offset(page: u64, size: u64) -> usize {
    let offset = page.saturating_sub(1).saturating_mul(size);
    usize::try_from(offset).unwrap_or(usize::MAX)
}

fn summary_of(entries: &[RustupCacheEntryView]) -> RustupCacheSummaryView {
    RustupCacheSummaryView {
        total_entries: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        total_bytes: entries.iter().fold(0_i64, |total, entry| {
            total.saturating_add(entry.size_bytes.max(0))
        }),
    }
}

/// 按合并优先级累计去重后的条目数与字节数，同优先级保留先入者。
struct SummaryAccumulator {
    entries: HashMap<String, (u8, i64)>,
}

impl SummaryAccumulator {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn insert(&mut self, key: String, priority: u8, size_bytes: i64) {
        if self
            .entries
            .get(&key)
            .is_some_and(|(existing, _)| *existing >= priority)
        {
            return;
        }
        self.entries.insert(key, (priority, size_bytes));
    }

    fn finish(self) -> RustupCacheSummaryView {
        RustupCacheSummaryView {
            total_entries: u64::try_from(self.entries.len()).unwrap_or(u64::MAX),
            total_bytes: self.entries.values().fold(0_i64, |total, (_, size_bytes)| {
                total.saturating_add((*size_bytes).max(0))
            }),
        }
    }
}

fn merged_entry_key(storage_path: &str, source: i32, id: i64) -> String {
    let key = normalize_storage_key(storage_path);
    if key.is_empty() {
        format!("__entry:{source}:{id}")
    } else {
        key
    }
}

fn insert_merged_entry(
    merged: &mut HashMap<String, RustupCacheEntryView>,
    key: String,
    entry: RustupCacheEntryView,
) {
    let replace = match merged.get(&key) {
        Some(existing) => entry.source_priority() > existing.source_priority(),
        None => true,
    };
    if replace {
        merged.insert(key, entry);
    }
}

/// 校验本地 manifest 是否能进入统一视图，并返回协议相对路径与缓存键。
fn local_manifest_identity(storage_path: &str) -> Option<(String, String)> {
    let relative = dist_relative_path(storage_path)?;
    let cache_key = storage_path
        .strip_prefix(DIST_CACHE_ROOT)
        .unwrap_or(storage_path)
        .trim_start_matches('/')
        .to_owned();
    dist_pull_url_for_cache_key(&cache_key)?;
    Some((relative, cache_key))
}

/// 只扫描本地 manifest 的存储路径与字节数，跳过解析与逐文件缓存检查。
fn scan_local_manifest_metadata(storage_root: &Path) -> Result<Vec<(String, i64)>, AppError> {
    let dist_root = storage_root.join(DIST_CACHE_ROOT).join(DIST_DIRECTORY);
    if !dist_root.is_dir() {
        return Ok(Vec::new());
    }
    let manifests = collect_manifests(&dist_root, DIST_MANIFEST_SCAN_DEPTH)?;
    let mut found = Vec::new();
    for manifest_path in manifests {
        if storage_relative_slash_path(&manifest_path, &dist_root).is_none() {
            continue;
        }
        let Some(storage_path) = storage_relative_slash_path(&manifest_path, storage_root) else {
            continue;
        };
        let metadata = match std::fs::metadata(&manifest_path) {
            Ok(metadata) => metadata,
            Err(error) => {
                tracing::debug!(path = %manifest_path.display(), %error, "读取本地 manifest 元数据失败");
                continue;
            }
        };
        found.push((
            storage_path,
            i64::try_from(metadata.len()).unwrap_or(i64::MAX),
        ));
    }
    found.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(found)
}

/// 与 snapshot_scope::snapshot_file_cache_paths 保持一致，供投影查询复用。
fn snapshot_file_cache_paths_from_parts(
    storage_path: Option<&str>,
    upstream_url: &str,
) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(storage_path) = storage_path
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && let Ok(normalized) = normalize_relative_slash_path(storage_path)
    {
        paths.push(normalized);
    }
    let upstream = upstream_url.trim();
    if !upstream.is_empty() {
        let derived = format!("{}/{}", DIST_CACHE_ROOT, dist_cache_path(upstream));
        if !paths.iter().any(|path| path == &derived) {
            paths.push(derived);
        }
    }
    paths
}

/// 一次元数据读取同时判定缓存命中状态与本地大小。
fn verified_cached_size(
    storage: &LocalStorage,
    cache_paths: &[String],
    expected_size: i64,
) -> Option<i64> {
    let expected = u64::try_from(expected_size.max(0)).unwrap_or(0);
    for relative in cache_paths {
        let Ok(resolved) = storage.resolve(Path::new(relative)) else {
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&resolved) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let actual = metadata.len();
        if expected > 0 && actual != expected {
            return None;
        }
        return Some(i64::try_from(actual).ok().unwrap_or(0));
    }
    None
}

fn entry_order(left: &RustupCacheEntryView, right: &RustupCacheEntryView) -> std::cmp::Ordering {
    right
        .last_access_at
        .cmp(&left.last_access_at)
        .then_with(|| right.id.cmp(&left.id))
        .then_with(|| right.source.cmp(&left.source))
        .then_with(|| left.storage_path.cmp(&right.storage_path))
}

fn normalized_filter(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
}

fn contains_filter(haystack: Option<&str>, needle_lower: &str) -> bool {
    haystack
        .map(|value| value.to_ascii_lowercase().contains(needle_lower))
        .unwrap_or(false)
}

fn equals_filter(haystack: Option<&str>, needle_lower: &str) -> bool {
    haystack
        .map(|value| value.eq_ignore_ascii_case(needle_lower))
        .unwrap_or(false)
}

fn matches_cache_query(entry: &RustupCacheEntryView, query: &RustupCacheQuery) -> bool {
    if let Some(namespace) = query.namespace
        && entry.namespace != namespace
    {
        return false;
    }
    if let Some(proxy_id) = query.proxy_repository_id
        && entry.source_proxy_repository_id != Some(proxy_id)
    {
        return false;
    }
    if let Some(source) = query.source
        && entry.source != source
    {
        return false;
    }
    if let Some(file_type) = query.file_type
        && entry.file_type != file_type
    {
        return false;
    }
    if let Some(keyword) = normalized_filter(query.keyword.as_deref()) {
        let haystacks = [
            entry.cache_key.as_str(),
            entry.storage_path.as_str(),
            entry.sha256.as_str(),
            entry.file_name.as_deref().unwrap_or(""),
            entry.package_name.as_deref().unwrap_or(""),
            entry.package_version.as_deref().unwrap_or(""),
            entry.component_kind.as_deref().unwrap_or(""),
            entry.host_triple.as_deref().unwrap_or(""),
            entry.target_triple.as_deref().unwrap_or(""),
            entry.source_proxy_code.as_deref().unwrap_or(""),
            entry.source_upstream_root.as_deref().unwrap_or(""),
        ];
        if !haystacks
            .iter()
            .any(|value| value.to_ascii_lowercase().contains(&keyword))
        {
            return false;
        }
    }
    if let Some(version) = normalized_filter(query.version.as_deref())
        && !(contains_filter(entry.package_version.as_deref(), &version)
            || contains_filter(entry.file_name.as_deref(), &version))
    {
        return false;
    }
    if let Some(platform) = normalized_filter(query.platform.as_deref())
        && !(equals_filter(entry.host_triple.as_deref(), &platform)
            || equals_filter(entry.target_triple.as_deref(), &platform))
    {
        return false;
    }
    if let Some(component) = normalized_filter(query.component.as_deref())
        && !(contains_filter(entry.package_name.as_deref(), &component)
            || equals_filter(entry.component_kind.as_deref(), &component))
    {
        return false;
    }
    true
}

fn matches_discovery_query(
    item: &RustupCacheDiscoveryEntryView,
    query: &RustupCacheDiscoveryQuery,
) -> bool {
    if let Some(file_type) = query.file_type
        && item.file_type != file_type
    {
        return false;
    }
    if let Some(cached) = query.cached
        && item.cached != cached
    {
        return false;
    }
    if let Some(keyword) = normalized_filter(query.keyword.as_deref()) {
        let haystacks = [
            item.manifest_storage_path.as_str(),
            item.manifest_version.as_str(),
            item.release_date.as_deref().unwrap_or(""),
            item.package_name.as_str(),
            item.component_kind.as_str(),
            item.host_triple.as_str(),
            item.target_triple.as_str(),
            item.file_name.as_str(),
            item.upstream_url.as_str(),
            item.sha256.as_deref().unwrap_or(""),
            item.storage_path.as_str(),
        ];
        if !haystacks
            .iter()
            .any(|value| value.to_ascii_lowercase().contains(&keyword))
        {
            return false;
        }
    }
    if let Some(version) = normalized_filter(query.version.as_deref())
        && !item
            .manifest_version
            .to_ascii_lowercase()
            .contains(&version)
    {
        return false;
    }
    if let Some(platform) = normalized_filter(query.platform.as_deref())
        && !(equals_filter(Some(item.host_triple.as_str()), &platform)
            || equals_filter(Some(item.target_triple.as_str()), &platform))
    {
        return false;
    }
    if let Some(component) = normalized_filter(query.component.as_deref())
        && !(contains_filter(Some(item.package_name.as_str()), &component)
            || equals_filter(Some(item.component_kind.as_str()), &component))
    {
        return false;
    }
    true
}

fn local_manifest_entry(
    manifest: &crate::cache_discovery::ScannedManifest,
) -> Option<RustupCacheEntryView> {
    let storage_path = manifest.storage_path.as_str();
    let (relative, cache_key) = local_manifest_identity(storage_path)?;
    let encoded: String = url::form_urlencoded::byte_serialize(relative.as_bytes()).collect();
    let pull_url = dist_pull_url_for_cache_key(&cache_key)?;
    let namespace = ProxyCacheNamespace::RustupManifest.code();
    let timestamp = millis_to_datetime(manifest.modified_millis);
    Some(RustupCacheEntryView {
        id: 0,
        source: CACHE_SOURCE_LOCAL_MANIFEST,
        source_label: source_label(CACHE_SOURCE_LOCAL_MANIFEST)
            .unwrap_or("local_manifest")
            .to_owned(),
        namespace,
        namespace_label: ProxyCacheNamespace::RustupManifest.label().to_owned(),
        cache_key,
        storage_path: storage_path.to_owned(),
        size_bytes: manifest.size_bytes,
        sha256: String::new(),
        content_type: Some("text/plain; charset=utf-8".to_owned()),
        state: ProxyCacheEntryState::Ready.code(),
        state_label: Some("ready".to_owned()),
        source_proxy_repository_id: None,
        source_proxy_code: None,
        source_upstream_root: None,
        last_access_at: timestamp,
        expires_at: timestamp,
        fetched_at: timestamp,
        package_name: None,
        package_version: Some(manifest.version.clone()).filter(|value| !value.is_empty()),
        component_kind: Some("manifest".to_owned()),
        host_triple: None,
        target_triple: None,
        file_name: Some(manifest.file_name.clone()),
        file_type: crate::cache_discovery::FILE_TYPE_MANIFEST,
        file_type_label: file_type_label(crate::cache_discovery::FILE_TYPE_MANIFEST)
            .map(str::to_owned),
        download_url: format!("/api/rustup/cache/manifests/download?path={encoded}"),
        pull_url: Some(pull_url),
    })
}

fn enrich_proxy_view(view: &mut RustupCacheEntryView, file: &DiscoveryFile) {
    let source = &file.file;
    view.package_name = Some(source.package_name.clone()).filter(|value| !value.trim().is_empty());
    view.package_version =
        Some(file.manifest_version.clone()).filter(|value| !value.trim().is_empty());
    view.component_kind =
        Some(source.component_kind.clone()).filter(|value| !value.trim().is_empty());
    view.host_triple = Some(source.host_triple.clone()).filter(|value| !value.trim().is_empty());
    view.target_triple =
        Some(source.target_triple.clone()).filter(|value| !value.trim().is_empty());
    if !source.file_name.trim().is_empty() {
        view.file_name = Some(source.file_name.clone());
        view.file_type = file_type_of(&source.file_name);
        view.file_type_label = file_type_label(view.file_type).map(str::to_owned);
    }
    if view.sha256.trim().is_empty()
        && let Some(sha256) = source
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    {
        view.sha256 = sha256.to_owned();
    }
    if view.pull_url.is_none() {
        view.pull_url = dist_pull_url_for_cache_key(&view.cache_key);
    }
}

fn snapshot_package_entry(
    row: &rustup_package_file::Model,
    snapshot_versions: &HashMap<i64, String>,
) -> Option<RustupCacheEntryView> {
    let storage_path = row
        .storage_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_owned();
    let namespace = ProxyCacheNamespace::RustupDist.code();
    let cache_key = storage_path
        .strip_prefix(DIST_CACHE_ROOT)
        .unwrap_or(&storage_path)
        .trim_start_matches('/')
        .to_owned();
    let pull_url =
        pull_url_for(&storage_path, namespace).or_else(|| dist_pull_url_for_cache_key(&cache_key));
    let timestamp = millis_to_datetime(row.updated_at.timestamp_millis());
    let file_type = file_type_of(&row.file_name);
    Some(RustupCacheEntryView {
        id: row.id,
        source: CACHE_SOURCE_SNAPSHOT_FILE,
        source_label: source_label(CACHE_SOURCE_SNAPSHOT_FILE)
            .unwrap_or("snapshot_file")
            .to_owned(),
        namespace,
        namespace_label: ProxyCacheNamespace::RustupDist.label().to_owned(),
        cache_key,
        storage_path,
        size_bytes: row.size_bytes,
        sha256: row.sha256.clone().unwrap_or_default(),
        content_type: None,
        state: ProxyCacheEntryState::Ready.code(),
        state_label: Some("ready".to_owned()),
        source_proxy_repository_id: None,
        source_proxy_code: None,
        source_upstream_root: None,
        last_access_at: timestamp,
        expires_at: timestamp,
        fetched_at: timestamp,
        package_name: Some(row.package_name.clone()).filter(|value| !value.trim().is_empty()),
        package_version: snapshot_versions
            .get(&row.snapshot_id)
            .cloned()
            .filter(|value| !value.trim().is_empty()),
        component_kind: Some(row.component_kind.clone()).filter(|value| !value.trim().is_empty()),
        host_triple: row
            .host_triple
            .clone()
            .filter(|value| !value.trim().is_empty()),
        target_triple: row
            .target_triple
            .clone()
            .filter(|value| !value.trim().is_empty()),
        file_name: Some(row.file_name.clone()).filter(|value| !value.trim().is_empty()),
        file_type,
        file_type_label: file_type_label(file_type).map(str::to_owned),
        download_url: cache_entry_download_url(CACHE_SOURCE_SNAPSHOT_FILE, row.id),
        pull_url,
    })
}

fn discovery_entry(
    file: &DiscoveryFile,
    entry_index: &HashMap<String, (i32, i64)>,
) -> RustupCacheDiscoveryEntryView {
    let cache = entry_index
        .get(&normalize_storage_key(&file.storage_path))
        .copied()
        .filter(|(source, _)| {
            *source == CACHE_SOURCE_PROXY || *source == CACHE_SOURCE_SNAPSHOT_FILE
        });
    let pull_url = dist_pull_url_for_cache_key(&file.cache_key).unwrap_or_else(|| {
        format!(
            "/api/rustup/dist/{}",
            file.cache_key.trim_start_matches("dist/")
        )
    });
    let download_url = cache
        .map(|(source, id)| cache_entry_download_url(source, id))
        .unwrap_or_else(|| pull_url.clone());
    let file_type = file_type_of(&file.file.file_name);
    let size_bytes = if file.file.size_bytes > 0 {
        file.file.size_bytes
    } else {
        file.cached_size_bytes.unwrap_or(0)
    };
    RustupCacheDiscoveryEntryView {
        manifest_storage_path: file.manifest_storage_path.clone(),
        manifest_version: file.manifest_version.clone(),
        release_date: file.release_date.clone(),
        package_name: file.file.package_name.clone(),
        component_kind: file.file.component_kind.clone(),
        host_triple: file.file.host_triple.clone(),
        target_triple: file.file.target_triple.clone(),
        file_name: file.file.file_name.clone(),
        upstream_url: file.file.upstream_url.clone(),
        sha256: file
            .file
            .sha256
            .clone()
            .filter(|value| !value.trim().is_empty()),
        size_bytes,
        available: file.file.available,
        file_type,
        file_type_label: file_type_label(file_type).map(str::to_owned),
        cached: file.cached,
        cached_size_bytes: file.cached_size_bytes,
        storage_path: file.storage_path.clone(),
        cache_source: cache.map(|(source, _)| source),
        cache_entry_id: cache.map(|(_, id)| id),
        download_url,
        pull_url,
    }
}

fn enrich_proxy_from_package(
    view: &mut RustupCacheEntryView,
    row: &rustup_package_file::Model,
    snapshot_versions: &HashMap<i64, String>,
) {
    if view.package_name.is_none() {
        view.package_name = Some(row.package_name.clone()).filter(|value| !value.trim().is_empty());
    }
    if view.package_version.is_none() {
        view.package_version = snapshot_versions
            .get(&row.snapshot_id)
            .cloned()
            .filter(|value| !value.trim().is_empty());
    }
    if view.component_kind.is_none() {
        view.component_kind =
            Some(row.component_kind.clone()).filter(|value| !value.trim().is_empty());
    }
    if view.host_triple.is_none() {
        view.host_triple = row
            .host_triple
            .clone()
            .filter(|value| !value.trim().is_empty());
    }
    if view.target_triple.is_none() {
        view.target_triple = row
            .target_triple
            .clone()
            .filter(|value| !value.trim().is_empty());
    }
    if view.file_name.is_none() {
        view.file_name = Some(row.file_name.clone()).filter(|value| !value.trim().is_empty());
    }
    if view.sha256.trim().is_empty() {
        view.sha256 = row.sha256.clone().unwrap_or_default();
    }
}

fn snapshot_discovery_entry(
    row: &rustup_package_file::Model,
    snapshot: &rustup_snapshot::Model,
    storage: &LocalStorage,
    entry_index: &HashMap<String, (i32, i64)>,
) -> RustupCacheDiscoveryEntryView {
    let fallback_path = dist_cache_path(&row.upstream_url);
    let cache_paths =
        snapshot_file_cache_paths_from_parts(row.storage_path.as_deref(), &row.upstream_url);
    let storage_path = cache_paths
        .first()
        .cloned()
        .unwrap_or_else(|| fallback_path.clone());
    let derived_key = storage_path
        .strip_prefix(DIST_CACHE_ROOT)
        .unwrap_or(&storage_path)
        .trim_start_matches('/')
        .to_owned();
    let cache_key = if derived_key.is_empty() {
        fallback_path
    } else {
        derived_key
    };
    let cached_size_bytes = verified_cached_size(storage, &cache_paths, row.size_bytes);
    let cached = cached_size_bytes.is_some();
    let cache = if cached {
        cache_paths
            .iter()
            .find_map(|path| entry_index.get(&normalize_storage_key(path)).copied())
            .filter(|(source, _)| {
                *source == CACHE_SOURCE_PROXY || *source == CACHE_SOURCE_SNAPSHOT_FILE
            })
            .or_else(|| {
                row.storage_path
                    .as_ref()
                    .map(|_| (CACHE_SOURCE_SNAPSHOT_FILE, row.id))
            })
    } else {
        None
    };
    let pull_url = dist_pull_url_for_cache_key(&cache_key)
        .unwrap_or_else(|| format!("/api/rustup/dist/{}", cache_key.trim_start_matches("dist/")));
    let download_url = cache
        .map(|(source, id)| cache_entry_download_url(source, id))
        .unwrap_or_else(|| pull_url.clone());
    let file_type = file_type_of(&row.file_name);
    RustupCacheDiscoveryEntryView {
        manifest_storage_path: snapshot.manifest_path.clone().unwrap_or_default(),
        manifest_version: snapshot.version.clone(),
        release_date: snapshot.release_date.clone(),
        package_name: row.package_name.clone(),
        component_kind: row.component_kind.clone(),
        host_triple: row.host_triple.clone().unwrap_or_default(),
        target_triple: row.target_triple.clone().unwrap_or_default(),
        file_name: row.file_name.clone(),
        upstream_url: row.upstream_url.clone(),
        sha256: row.sha256.clone().filter(|value| !value.trim().is_empty()),
        size_bytes: row.size_bytes,
        available: row.available,
        file_type,
        file_type_label: file_type_label(file_type).map(str::to_owned),
        cached,
        cached_size_bytes,
        storage_path,
        cache_source: cache.map(|(source, _)| source),
        cache_entry_id: cache.map(|(_, id)| id),
        download_url,
        pull_url,
    }
}

/// rustup 相关命名空间 code 列表。
pub const fn namespace_codes() -> [i32; 3] {
    [
        ProxyCacheNamespace::RustupDist.code(),
        ProxyCacheNamespace::RustupUpdate.code(),
        ProxyCacheNamespace::RustupManifest.code(),
    ]
}

fn is_rustup_namespace(namespace: ProxyCacheNamespace) -> bool {
    matches!(
        namespace,
        ProxyCacheNamespace::RustupDist
            | ProxyCacheNamespace::RustupUpdate
            | ProxyCacheNamespace::RustupManifest
    )
}

fn clamp_page_size(size: u64) -> u64 {
    if size == 0 {
        CACHE_DEFAULT_PAGE_SIZE
    } else {
        size.min(CACHE_MAX_PAGE_SIZE)
    }
}

fn millis_to_datetime(millis: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(millis).unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(%error, "查询 rustup 缓存失败");
    AppError::with_message(ErrorCode::InternalError, "查询 rustup 缓存失败")
}

/// 条目状态标签，供前端展示。
pub fn state_label(code: i32) -> Option<&'static str> {
    ProxyCacheEntryState::from_code(code).map(|state| match state {
        ProxyCacheEntryState::Ready => "ready",
        ProxyCacheEntryState::Stale => "stale",
        ProxyCacheEntryState::Revalidating => "revalidating",
        ProxyCacheEntryState::Invalid => "invalid",
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use cratestack_config::Config;
    use cratestack_infra::storage::LocalStorage;
    use cratestack_platform::proxy::ProxyCacheNamespace;
    use sea_orm::ActiveModelTrait;
    use sea_orm::ActiveValue::Set;

    use super::*;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    const TEST_MANIFEST: &str = concat!(
        "[pkg.rust]\nversion = \"1.88.0\"\ndate = \"2025-04-17\"\n",
        "[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n",
        "xz_url = \"https://static.rust-lang.org/dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz\"\n",
        "xz_hash = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
        "xz_size = 1234\n"
    );

    struct TestWorkspace(PathBuf);

    impl Drop for TestWorkspace {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0) {
                tracing::debug!(%error, "清理 rustup 缓存测试目录失败");
            }
        }
    }

    struct TestEnv {
        service: RustupCacheService,
        db: DatabaseConnection,
        root: PathBuf,
        _workspace: TestWorkspace,
    }

    async fn prepare_env() -> TestEnv {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "cratestack-rustup-cache-{}-{seq}",
            std::process::id()
        ));
        let workspace = TestWorkspace(root.clone());
        let storage_root = root.join("storage");
        let database_path = root.join("cratestack.db");
        let mut config = Config::default();
        config.database.url = format!("sqlite://{}", database_path.display());
        config.database.max_connections = 4;
        config.storage.root = storage_root.clone();
        let db = cratestack_infra::connect(&config)
            .await
            .expect("SQLite 连接必须成功");
        cratestack_infra::run_migrations(&db)
            .await
            .expect("SQLite 迁移必须成功");
        let storage = LocalStorage::new(&storage_root, false);
        let service = RustupCacheService::new(db.clone(), config, storage);
        TestEnv {
            service,
            db,
            root,
            _workspace: workspace,
        }
    }

    fn write_storage_file(root: &Path, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join("storage").join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("创建测试存储目录失败");
        }
        std::fs::write(&path, bytes).expect("写入测试缓存文件失败");
        path
    }

    async fn insert_proxy_row(
        db: &DatabaseConnection,
        namespace: i32,
        repository_code: &str,
        cache_key: &str,
        storage_path: &str,
        size_bytes: i64,
        last_access_at: i64,
    ) -> i64 {
        let model = proxy_cache_entry::ActiveModel {
            namespace: Set(namespace),
            repository_code: Set(repository_code.to_owned()),
            cache_key: Set(cache_key.to_owned()),
            storage_path: Set(storage_path.to_owned()),
            size_bytes: Set(size_bytes),
            sha256: Set("a".repeat(64)),
            state: Set(ProxyCacheEntryState::Ready.code()),
            verified: Set(true),
            domain_registered: Set(false),
            file_modified_at: Set(last_access_at),
            fetched_at: Set(last_access_at),
            last_validated_at: Set(last_access_at),
            last_access_at: Set(last_access_at),
            expires_at: Set(last_access_at),
            created_at: Set(last_access_at),
            updated_at: Set(last_access_at),
            ..Default::default()
        };
        model.insert(db).await.expect("插入代理缓存行失败").id
    }

    async fn insert_snapshot(db: &DatabaseConnection, version: &str) -> i64 {
        let now = chrono::Utc::now().fixed_offset();
        let manifest_path =
            format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-{version}.toml");
        let model = rustup_snapshot::ActiveModel {
            requested_version: Set(Some(version.to_owned())),
            version: Set(version.to_owned()),
            version_key: Set(Some(version.to_owned())),
            channel: Set("version".to_owned()),
            release_date: Set(Some("2025-06-01".to_owned())),
            sync_mode: Set(0),
            status: Set(0),
            release_status: Set(None),
            total_files: Set(0),
            downloaded_files: Set(0),
            failed_files: Set(0),
            total_bytes: Set(0),
            downloaded_bytes: Set(0),
            manifest_path: Set(Some(manifest_path)),
            error_message: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        model.insert(db).await.expect("插入 rustup 快照失败").id
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_package_row(
        db: &DatabaseConnection,
        snapshot_id: i64,
        package_name: &str,
        file_name: &str,
        upstream_url: &str,
        storage_path: &str,
        size_bytes: i64,
        updated_at_millis: i64,
    ) -> i64 {
        let timestamp = millis_to_datetime(updated_at_millis).fixed_offset();
        let model = rustup_package_file::ActiveModel {
            snapshot_id: Set(snapshot_id),
            package_name: Set(package_name.to_owned()),
            component_kind: Set(package_name.to_owned()),
            host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
            target_triple: Set(None),
            file_name: Set(file_name.to_owned()),
            upstream_url: Set(upstream_url.to_owned()),
            storage_path: Set(Some(storage_path.to_owned())),
            sha256: Set(Some("b".repeat(64))),
            size_bytes: Set(size_bytes),
            available: Set(true),
            selected: Set(true),
            status: Set(PACKAGE_FILE_STATUS_DOWNLOADED),
            retry_count: Set(0),
            error_message: Set(None),
            created_at: Set(timestamp.to_owned()),
            updated_at: Set(timestamp),
            ..Default::default()
        };
        model.insert(db).await.expect("插入快照包文件失败").id
    }

    #[tokio::test]
    async fn list_pagination_filter_and_summary_keep_dedup_and_refresh_semantics() {
        let env = prepare_env().await;
        let manifest_rel = format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-1.88.0.toml");
        let archive_rel = format!(
            "{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz"
        );
        let manifest_path = write_storage_file(&env.root, &manifest_rel, TEST_MANIFEST.as_bytes());
        let archive_path = write_storage_file(&env.root, &archive_rel, &[b'x'; 1234]);
        assert!(archive_path.is_file());
        let manifest_size = i64::try_from(
            std::fs::metadata(&manifest_path)
                .expect("读取测试 manifest 元数据失败")
                .len(),
        )
        .expect("manifest 字节数必须可转换为 i64");

        let manifest_proxy_id = insert_proxy_row(
            &env.db,
            ProxyCacheNamespace::RustupManifest.code(),
            "rustup-rsproxy",
            "dist/channel-rust-1.88.0.toml",
            &manifest_rel,
            50,
            3000,
        )
        .await;
        let _dist_proxy_id = insert_proxy_row(
            &env.db,
            ProxyCacheNamespace::RustupDist.code(),
            "rustup-rsproxy",
            "dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz",
            &archive_rel,
            1234,
            1500,
        )
        .await;
        let update_proxy_id = insert_proxy_row(
            &env.db,
            ProxyCacheNamespace::RustupUpdate.code(),
            "rustup-rsproxy",
            "dist/channel-rust-nightly.toml",
            "rustup/update-cache/dist/channel-rust-nightly.toml",
            30,
            2000,
        )
        .await;
        let _cargo_proxy_id = insert_proxy_row(
            &env.db,
            ProxyCacheNamespace::CargoCrate.code(),
            "crates-io",
            "cargo/demo/1.0.0",
            "cargo/proxy-cache/cargo/demo/1.0.0",
            999,
            9000,
        )
        .await;
        let snapshot_id = insert_snapshot(&env.db, "1.88.0").await;
        let package_id = insert_package_row(
            &env.db,
            snapshot_id,
            "rustc",
            "rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz",
            "https://static.rust-lang.org/dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz",
            &archive_rel,
            1234,
            1000,
        )
        .await;

        let summary = env.service.summary().await.expect("查询 summary 失败");
        assert_eq!(summary.total_entries, 3, "manifest、归档与 update 各计一条");
        assert_eq!(summary.total_bytes, 50 + 1234 + 30);

        let page1 = env
            .service
            .list(&RustupCacheQuery {
                page: 1,
                size: 1,
                ..Default::default()
            })
            .await
            .expect("查询第 1 页失败");
        assert_eq!(page1.page.total, 3);
        assert!(page1.page.has_next);
        assert_eq!(page1.page.items.len(), 1);
        assert_eq!(page1.page.items[0].id, manifest_proxy_id);
        assert_eq!(page1.page.items[0].source, CACHE_SOURCE_PROXY);
        assert_eq!(
            page1.page.items[0].size_bytes, 50,
            "代理缓存优先于本地 manifest"
        );
        assert_eq!(page1.summary.total_entries, 3);
        assert_eq!(page1.summary.total_bytes, 50 + 1234 + 30);

        let page2 = env
            .service
            .list(&RustupCacheQuery {
                page: 2,
                size: 1,
                ..Default::default()
            })
            .await
            .expect("查询第 2 页失败");
        assert_eq!(page2.page.items.len(), 1);
        assert_eq!(page2.page.items[0].id, update_proxy_id);
        assert!(page2.page.has_next);

        let page3 = env
            .service
            .list(&RustupCacheQuery {
                page: 3,
                size: 1,
                ..Default::default()
            })
            .await
            .expect("查询第 3 页失败");
        assert_eq!(page3.page.items.len(), 1);
        assert_eq!(page3.page.items[0].id, package_id);
        assert_eq!(page3.page.items[0].source, CACHE_SOURCE_SNAPSHOT_FILE);
        assert_eq!(page3.page.items[0].size_bytes, 1234);
        assert!(!page3.page.has_next);

        let filtered = env
            .service
            .list(&RustupCacheQuery {
                source: Some(CACHE_SOURCE_SNAPSHOT_FILE),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("按来源过滤失败");
        assert_eq!(filtered.page.total, 1);
        assert_eq!(filtered.page.items[0].id, package_id);
        assert_eq!(filtered.summary.total_entries, 3);
        assert_eq!(filtered.summary.total_bytes, 50 + 1234 + 30);

        let filtered = env
            .service
            .list(&RustupCacheQuery {
                namespace: Some(ProxyCacheNamespace::RustupUpdate.code()),
                keyword: Some("nightly".to_owned()),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("按命名空间与关键字过滤失败");
        assert_eq!(filtered.page.total, 1);
        assert_eq!(filtered.page.items[0].id, update_proxy_id);

        proxy_cache_entry::Entity::delete_by_id(manifest_proxy_id)
            .exec(&env.db)
            .await
            .expect("删除代理 manifest 行失败");
        let summary_after_delete = env.service.summary().await.expect("刷新 summary 失败");
        assert_eq!(summary_after_delete.total_entries, 3);
        assert_eq!(
            summary_after_delete.total_bytes,
            manifest_size + 1234 + 30,
            "删除代理行后应立即改用本地 manifest 文件大小"
        );
        let local = env
            .service
            .list(&RustupCacheQuery {
                keyword: Some("channel-rust-1.88.0".to_owned()),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("查询本地 manifest 条目失败");
        assert_eq!(local.page.total, 1);
        assert_eq!(local.page.items[0].source, CACHE_SOURCE_LOCAL_MANIFEST);
        assert_eq!(local.page.items[0].size_bytes, manifest_size);

        let update = proxy_cache_entry::ActiveModel {
            id: Set(update_proxy_id),
            size_bytes: Set(77),
            ..Default::default()
        };
        update.update(&env.db).await.expect("更新代理行大小失败");
        let summary_after_update = env.service.summary().await.expect("刷新 summary 失败");
        assert_eq!(summary_after_update.total_entries, 3);
        assert_eq!(summary_after_update.total_bytes, manifest_size + 1234 + 77);
        let refreshed = env
            .service
            .list(&RustupCacheQuery {
                keyword: Some("nightly".to_owned()),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("查询更新后的代理条目失败");
        assert_eq!(refreshed.page.items[0].size_bytes, 77);
    }

    #[tokio::test]
    async fn discovery_tracks_local_manifest_file_changes_without_stale_cache() {
        let env = prepare_env().await;
        let manifest_rel = format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-1.88.0.toml");
        let archive_rel = format!(
            "{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz"
        );
        write_storage_file(&env.root, &manifest_rel, TEST_MANIFEST.as_bytes());

        let query = RustupCacheDiscoveryQuery {
            page: 1,
            size: 10,
            ..Default::default()
        };
        let initial = env
            .service
            .discovery(&query)
            .await
            .expect("查询本地 manifest 发现失败");
        assert_eq!(initial.page.total, 1);
        assert_eq!(initial.summary.total_entries, 1);
        assert_eq!(initial.summary.cached_entries, 0);
        assert_eq!(initial.summary.cached_bytes, 0);
        let item = &initial.page.items[0];
        assert_eq!(item.manifest_version, "1.88.0");
        assert_eq!(item.storage_path, archive_rel);
        assert!(!item.cached);
        assert_eq!(item.cached_size_bytes, None);
        assert_eq!(item.cache_source, None);
        assert_eq!(item.cache_entry_id, None);
        assert_eq!(item.download_url, item.pull_url);

        let proxy_id = insert_proxy_row(
            &env.db,
            ProxyCacheNamespace::RustupDist.code(),
            "rustup-rsproxy",
            "dist/2025-04-17/rustc-1.88.0-x86_64-unknown-linux-gnu.tar.xz",
            &archive_rel,
            1234,
            1000,
        )
        .await;
        let archive_path = write_storage_file(&env.root, &archive_rel, &[b'x'; 1234]);

        let cached = env
            .service
            .discovery(&query)
            .await
            .expect("查询已缓存发现条目失败");
        assert_eq!(cached.page.total, 1);
        assert_eq!(cached.summary.cached_entries, 1);
        assert_eq!(cached.summary.cached_bytes, 1234);
        let item = &cached.page.items[0];
        assert!(item.cached);
        assert_eq!(item.cached_size_bytes, Some(1234));
        assert_eq!(item.cache_source, Some(CACHE_SOURCE_PROXY));
        assert_eq!(item.cache_entry_id, Some(proxy_id));
        assert_eq!(
            item.download_url,
            cache_entry_download_url(CACHE_SOURCE_PROXY, proxy_id)
        );

        std::fs::remove_file(&archive_path).expect("删除测试归档失败");
        let removed = env
            .service
            .discovery(&query)
            .await
            .expect("查询删除归档后的发现条目失败");
        assert_eq!(removed.summary.cached_entries, 0);
        assert_eq!(removed.summary.cached_bytes, 0);
        assert!(!removed.page.items[0].cached);
        assert_eq!(removed.page.items[0].cached_size_bytes, None);

        write_storage_file(&env.root, &archive_rel, &[b'x'; 10]);
        let mismatched = env
            .service
            .discovery(&query)
            .await
            .expect("查询大小不匹配的发现条目失败");
        // 本地 manifest 发现只检查文件存在性并上报实际字节数，不按 xz_size 校验。
        assert_eq!(mismatched.summary.cached_entries, 1);
        assert_eq!(mismatched.summary.cached_bytes, 10);
        assert!(mismatched.page.items[0].cached);
        assert_eq!(mismatched.page.items[0].cached_size_bytes, Some(10));

        write_storage_file(&env.root, &archive_rel, &[b'x'; 1234]);
        let restored = env
            .service
            .discovery(&query)
            .await
            .expect("查询恢复后的发现条目失败");
        assert_eq!(restored.summary.cached_entries, 1);
        assert_eq!(restored.summary.cached_bytes, 1234);
        assert!(restored.page.items[0].cached);
        assert_eq!(restored.page.items[0].cached_size_bytes, Some(1234));

        let filtered = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                cached: Some(false),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("按未缓存过滤发现条目失败");
        assert_eq!(filtered.page.total, 0);
        assert_eq!(filtered.summary.cached_entries, 1);
    }

    #[tokio::test]
    async fn snapshot_discovery_returns_paginated_verified_snapshot_files() {
        let env = prepare_env().await;
        let snapshot_id = insert_snapshot(&env.db, "1.90.0").await;
        let rustc_rel = format!(
            "{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/2025-04-17/rustc-1.90.0-x86_64-unknown-linux-gnu.tar.xz"
        );
        let cargo_rel = format!(
            "{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/2025-06-01/cargo-1.90.0-x86_64-unknown-linux-gnu.tar.xz"
        );
        let rustc_id = insert_package_row(
            &env.db,
            snapshot_id,
            "rustc",
            "rustc-1.90.0-x86_64-unknown-linux-gnu.tar.xz",
            "https://static.rust-lang.org/dist/2025-04-17/rustc-1.90.0-x86_64-unknown-linux-gnu.tar.xz",
            &rustc_rel,
            1234,
            1000,
        )
        .await;
        let _cargo_id = insert_package_row(
            &env.db,
            snapshot_id,
            "cargo",
            "cargo-1.90.0-x86_64-unknown-linux-gnu.tar.xz",
            "https://static.rust-lang.org/dist/2025-06-01/cargo-1.90.0-x86_64-unknown-linux-gnu.tar.xz",
            &cargo_rel,
            500,
            1000,
        )
        .await;
        let rustc_path = write_storage_file(&env.root, &rustc_rel, &[b'x'; 1234]);

        let page1 = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                page: 1,
                size: 1,
                ..Default::default()
            })
            .await
            .expect("查询快照发现第 1 页失败");
        assert_eq!(page1.page.total, 2);
        assert!(page1.page.has_next);
        assert_eq!(page1.summary.total_entries, 2);
        assert_eq!(page1.summary.cached_entries, 1);
        assert_eq!(page1.summary.cached_bytes, 1234);
        let item = &page1.page.items[0];
        assert_eq!(item.manifest_version, "1.90.0");
        assert_eq!(
            item.manifest_storage_path,
            format!("{DIST_CACHE_ROOT}/{DIST_DIRECTORY}/channel-rust-1.90.0.toml")
        );
        assert_eq!(item.storage_path, rustc_rel);
        assert!(item.cached);
        assert_eq!(item.cached_size_bytes, Some(1234));
        assert_eq!(item.cache_source, Some(CACHE_SOURCE_SNAPSHOT_FILE));
        assert_eq!(item.cache_entry_id, Some(rustc_id));

        let page2 = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                page: 2,
                size: 1,
                ..Default::default()
            })
            .await
            .expect("查询快照发现第 2 页失败");
        assert_eq!(page2.page.items.len(), 1);
        assert!(!page2.page.has_next);
        let item = &page2.page.items[0];
        assert_eq!(item.storage_path, cargo_rel);
        assert_eq!(item.package_name, "cargo");
        assert!(!item.cached);
        assert_eq!(item.cached_size_bytes, None);
        assert_eq!(item.cache_source, None);
        assert_eq!(item.cache_entry_id, None);

        let filtered = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                component: Some("cargo".to_owned()),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("按组件过滤快照发现失败");
        assert_eq!(filtered.page.total, 1);
        assert_eq!(filtered.page.items[0].package_name, "cargo");
        assert!(!filtered.page.items[0].cached);
        assert_eq!(filtered.page.items[0].cache_entry_id, None);
        assert_eq!(filtered.summary.total_entries, 2);

        let cached_filter = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                cached: Some(true),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("按已缓存过滤快照发现失败");
        assert_eq!(cached_filter.page.total, 1);
        assert_eq!(cached_filter.page.items[0].cache_entry_id, Some(rustc_id));

        std::fs::remove_file(&rustc_path).expect("删除快照测试归档失败");
        let removed = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("查询删除归档后的快照发现失败");
        assert_eq!(removed.summary.cached_entries, 0);
        assert_eq!(removed.summary.cached_bytes, 0);
        assert!(!removed.page.items[0].cached);
        assert_eq!(removed.page.items[0].cache_source, None);

        write_storage_file(&env.root, &rustc_rel, &[b'x'; 1234]);
        let restored = env
            .service
            .discovery(&RustupCacheDiscoveryQuery {
                snapshot_id: Some(snapshot_id),
                page: 1,
                size: 10,
                ..Default::default()
            })
            .await
            .expect("查询恢复后的快照发现失败");
        assert_eq!(restored.summary.cached_entries, 1);
        assert_eq!(restored.summary.cached_bytes, 1234);
        assert!(restored.page.items[0].cached);
        assert_eq!(
            restored.page.items[0].cache_source,
            Some(CACHE_SOURCE_SNAPSHOT_FILE)
        );
    }

    fn sample_entry(id: i64, path: &str, size: i64) -> proxy_cache_entry::Model {
        proxy_cache_entry::Model {
            id,
            namespace: ProxyCacheNamespace::RustupDist.code(),
            repository_code: "rustup-rsproxy".to_owned(),
            cache_key: format!("dist/{id}"),
            storage_path: path.to_owned(),
            size_bytes: size,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            content_type: None,
            upstream_etag: None,
            upstream_last_modified: None,
            source_fingerprint: None,
            source_proxy_repository_id: None,
            source_proxy_code: None,
            source_upstream_root: None,
            state: ProxyCacheEntryState::Ready.code(),
            verified: true,
            domain_registered: false,
            file_modified_at: 0,
            fetched_at: 0,
            last_validated_at: 0,
            last_access_at: 0,
            expires_at: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn dry_run_plan_counts_deletable_and_retained() {
        let entries = vec![
            sample_entry(1, "rustup/dist-cache/a.tar.gz", 100),
            sample_entry(2, "rustup/dist-cache/b.tar.gz", 200),
            sample_entry(3, "", 300),
            sample_entry(4, "rustup/update-cache/dist/channel-rust-nightly.toml", 400),
            sample_entry(5, "rustup/dist-cache\0bad", 500),
        ];
        let mut referenced = HashSet::new();
        referenced.insert("rustup/dist-cache/b.tar.gz".to_owned());
        let active = cratestack_platform::proxy::ActiveCachePaths::new();
        let plan = classify_trim_entries(&entries, &referenced, &active, |_| true);
        assert_eq!(plan.matched_entries, 5);
        // 只有 a.tar.gz 可以删除：b 被领域引用、空路径与 NUL 路径非法、引导文件受保护。
        assert_eq!(plan.deletable_entries, 1);
        assert_eq!(plan.retained_entries, 4);
        assert_eq!(plan.bytes_freed, 100);
    }

    #[test]
    fn dry_run_plan_keeps_active_downloads() {
        let entries = vec![
            sample_entry(1, "rustup/dist-cache/a.tar.gz", 100),
            sample_entry(2, "rustup/dist-cache/b.tar.gz", 200),
        ];
        // 活跃路径登记挂在进程级 Arc 上，测试里用独立 Arc 观察隔离行为。
        let active = std::sync::Arc::new(cratestack_platform::proxy::ActiveCachePaths::new());
        let guard = active.insert("rustup/dist-cache/a.tar.gz");
        let plan = classify_trim_entries(&entries, &HashSet::new(), &active, |_| true);
        assert_eq!(plan.deletable_entries, 1);
        assert_eq!(plan.retained_entries, 1);
        assert_eq!(plan.bytes_freed, 200);
        drop(guard);
    }

    #[test]
    fn dry_run_plan_respects_storage_resolution() {
        let entries = vec![sample_entry(1, "../outside", 100)];
        let plan = classify_trim_entries(
            &entries,
            &HashSet::new(),
            &cratestack_platform::proxy::ActiveCachePaths::new(),
            |_| false,
        );
        // 解析失败（越出存储根）的条目只删元数据，不计入释放字节。
        assert_eq!(plan.deletable_entries, 0);
        assert_eq!(plan.retained_entries, 1);
        assert_eq!(plan.bytes_freed, 0);
    }

    #[test]
    fn view_from_plan_reports_real_counts() {
        let plan = TrimRustupCachePlan {
            matched_entries: 5,
            deletable_entries: 3,
            retained_entries: 2,
            bytes_freed: 4096,
        };
        let view = TrimRustupCacheView::from_plan(&plan);
        assert_eq!(view.matched_entries, 5);
        assert_eq!(view.deleted_entries, 3);
        assert_eq!(view.retained_entries, 2);
        assert_eq!(view.bytes_freed, 4096);
        assert!(view.dry_run);
    }
}
