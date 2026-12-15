//! rustup 代理缓存管理：列出已拉取的 dist/update 缓存，并按需裁剪。
//!
//! 列表只暴露 rustup 相关命名空间（dist / update / manifest），裁剪复用
//! `ProxyCacheCleanupService::trim_entries` 的安全判据：正在下载的路径、
//! 引导目录与仍被快照引用的文件都不会被删除，只计入 `retained`。

use std::collections::HashSet;
use std::path::Path;

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode, PageResult};
use rsp_config::Config;
use rsp_infra::entity::proxy_cache_entry;
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::{
    ProxyCacheCleanupReport, ProxyCacheCleanupService, ProxyCacheEntryState,
    ProxyCacheMetadataService, ProxyCacheNamespace, active_paths, is_rustup_bootstrap_file,
    normalize_path_key,
};
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 列表默认每页数量。
pub const CACHE_DEFAULT_PAGE_SIZE: u64 = 20;
/// 列表每页上限。
pub const CACHE_MAX_PAGE_SIZE: u64 = 200;
/// 单次裁剪允许选中的条目上限。
pub const CACHE_TRIM_MAX_ENTRIES: usize = 500;

/// rustup 缓存条目视图。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheEntryView {
    /// 缓存条目 ID。
    pub id: i64,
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
    /// SHA-256。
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
}

impl RustupCacheEntryView {
    /// 由实体行构造视图。
    pub fn from_model(model: &proxy_cache_entry::Model) -> Self {
        Self {
            id: model.id,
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
        }
    }
}

/// 缓存列表汇总。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupCacheSummaryView {
    /// 条目总数。
    pub total_entries: u64,
    /// 占用字节数。
    pub total_bytes: i64,
}

/// 缓存列表响应。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupCachePageView {
    /// 分页数据。
    pub page: PageResult<RustupCacheEntryView>,
    /// 汇总信息。
    pub summary: RustupCacheSummaryView,
}

/// 缓存裁剪请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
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
#[derive(ToSchema, Debug, Clone, Serialize)]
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
    active: &rsp_platform::proxy::ActiveCachePaths,
    is_resolvable: impl Fn(&str) -> bool,
) -> TrimRustupCachePlan {
    let mut plan = TrimRustupCachePlan {
        matched_entries: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        ..Default::default()
    };
    for entry in entries {
        let raw = entry.storage_path.trim();
        let normalized = normalize_path_key(raw);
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
    /// 关键字，匹配缓存键与存储路径。
    pub keyword: Option<String>,
    /// 命名空间 code。
    pub namespace: Option<i32>,
    /// 来源代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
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
}

impl RustupCacheService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        Self {
            db,
            storage,
            config,
        }
    }

    /// 分页查询 rustup 缓存条目。
    pub async fn list(&self, query: &RustupCacheQuery) -> Result<RustupCachePageView, AppError> {
        let size = clamp_page_size(query.size);
        let page = query.page.max(1);
        let mut select = proxy_cache_entry::Entity::find()
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()));
        if let Some(namespace) = query.namespace {
            let namespace = ProxyCacheNamespace::from_code(namespace)?;
            if !is_rustup_namespace(namespace) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("只支持 rustup 缓存命名空间，收到: {}", namespace.code()),
                ));
            }
            select = select.filter(proxy_cache_entry::Column::Namespace.eq(namespace.code()));
        }
        if let Some(proxy_id) = query.proxy_repository_id {
            select = select.filter(proxy_cache_entry::Column::SourceProxyRepositoryId.eq(proxy_id));
        }
        if let Some(keyword) = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            select = select.filter(
                Condition::any()
                    .add(proxy_cache_entry::Column::CacheKey.contains(keyword))
                    .add(proxy_cache_entry::Column::StoragePath.contains(keyword)),
            );
        }
        let paginator = select
            .order_by_desc(proxy_cache_entry::Column::LastAccessAt)
            .order_by_desc(proxy_cache_entry::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items: Vec<RustupCacheEntryView> =
            rows.iter().map(RustupCacheEntryView::from_model).collect();
        let summary = self.summary().await?;
        Ok(RustupCachePageView {
            page: PageResult::new(items, page, size, total),
            summary,
        })
    }

    /// 统计 rustup 缓存总量。
    pub async fn summary(&self) -> Result<RustupCacheSummaryView, AppError> {
        let rows = proxy_cache_entry::Entity::find()
            .filter(proxy_cache_entry::Column::Namespace.is_in(namespace_codes()))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let total_bytes = rows.iter().map(|row| row.size_bytes).sum();
        Ok(RustupCacheSummaryView {
            total_entries: u64::try_from(rows.len()).unwrap_or(u64::MAX),
            total_bytes,
        })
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
            active_paths(),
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
        classify_trim_entries(entries, &referenced, &active_paths(), |normalized| {
            storage.resolve(Path::new(normalized)).is_ok()
        })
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
    use super::*;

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
        let active = rsp_platform::proxy::ActiveCachePaths::new();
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
        let active = std::sync::Arc::new(rsp_platform::proxy::ActiveCachePaths::new());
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
            &rsp_platform::proxy::ActiveCachePaths::new(),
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
