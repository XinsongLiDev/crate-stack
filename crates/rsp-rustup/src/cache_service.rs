//! rustup 代理缓存管理：列出已拉取的 dist/update 缓存，并按需裁剪。
//!
//! 列表只暴露 rustup 相关命名空间（dist / update / manifest），裁剪复用
//! `ProxyCacheCleanupService::trim_entries` 的安全判据：正在下载的路径、
//! 引导目录与仍被快照引用的文件都不会被删除，只计入 `retained`。

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode, PageResult};
use rsp_config::Config;
use rsp_infra::entity::proxy_cache_entry;
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::{
    ProxyCacheCleanupReport, ProxyCacheCleanupService, ProxyCacheEntryState, ProxyCacheNamespace,
    active_paths,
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
                    ErrorCode::ProxyPathInvalid,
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
        let matched = u64::try_from(entries.len()).unwrap_or(u64::MAX);
        if request.dry_run {
            return Ok(TrimRustupCacheView {
                matched_entries: matched,
                deleted_entries: 0,
                retained_entries: 0,
                bytes_freed: 0,
                dry_run: true,
            });
        }
        let service = ProxyCacheCleanupService::new(
            self.db.clone(),
            self.storage.clone(),
            self.config.proxy.cache.clone(),
            active_paths(),
        );
        let report = service.trim_entries(&entries).await?;
        Ok(TrimRustupCacheView::from_report(matched, &report, false))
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
                    ErrorCode::ProxyPathInvalid,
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
