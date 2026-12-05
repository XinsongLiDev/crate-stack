//! sparse index 生成与进程内缓存。
//!
//! `CargoIndexService` 的本地部分：读取 registry 下非代理缓存的版本记录，
//! 构造索引行，按 registry 输出顺序排序，生成正文与 ETag，并在进程内缓存 5 秒。
//! 上游代理索引合并通过 `ProxyIndexProvider` 注入，未接入时只返回本地索引。

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::crate_version::{self, Column, Entity};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};

use crate::governance::ReleaseAgeFilter;
use crate::http_cache::CargoIndexSnapshot;
use crate::index::CargoIndexPath;
use crate::line::to_index_line;
use crate::version::{compare_for_registry_output, uniqueness_key};

/// 索引缓存 TTL。
pub const INDEX_CACHE_TTL: Duration = Duration::from_secs(5);
/// 索引缓存最大条目数。
pub const INDEX_CACHE_MAX_ENTRIES: usize = 512;
/// 索引缓存最大字节数（64 MiB）。
pub const INDEX_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
/// 代理缓存来源编码，索引输出时排除。
pub const CRATE_VERSION_SOURCE_PROXY_CACHE: i32 = 4;

/// 上游代理索引提供者。
///
/// 返回上游索引正文与其最后修改时间；未接入代理缓存时返回 None。
#[allow(async_fn_in_trait)]
pub trait ProxyIndexProvider: Send + Sync {
    /// 读取指定 registry 与索引路径的上游索引。
    async fn read(
        &self,
        registry: &str,
        index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError>;
}

/// 上游索引内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamIndex {
    /// 索引正文。
    pub body: String,
    /// 上游最后修改时间。
    pub last_modified: Option<DateTime<Utc>>,
}

/// 未接入代理缓存时的空实现。
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProxyIndex;

impl ProxyIndexProvider for NoProxyIndex {
    async fn read(
        &self,
        _registry: &str,
        _index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        Ok(None)
    }
}

/// sparse index 服务。
#[derive(Debug)]
pub struct CargoIndexService<P: ProxyIndexProvider> {
    db: DatabaseConnection,
    provider: P,
    proxy_index_enabled: bool,
    release_age_filter: ReleaseAgeFilter,
    cache: Mutex<IndexCache>,
}

impl<P: ProxyIndexProvider> CargoIndexService<P> {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, provider: P) -> Self {
        Self {
            db,
            provider,
            proxy_index_enabled: true,
            release_age_filter: ReleaseAgeFilter::default(),
            cache: Mutex::new(IndexCache::default()),
        }
    }

    /// 设置是否把上游代理索引合并进 sparse index。
    ///
    /// `cargo.merge.proxy-index-enabled`：关闭后索引只输出本地版本，
    /// 下载入口也不再回源代理。
    #[must_use]
    pub fn with_proxy_index_enabled(mut self, enabled: bool) -> Self {
        self.proxy_index_enabled = enabled;
        self
    }

    /// 是否合并上游代理索引。
    pub fn proxy_index_enabled(&self) -> bool {
        self.proxy_index_enabled
    }

    /// 设置发布年龄过滤策略。
    #[must_use]
    pub fn with_release_age_filter(mut self, filter: ReleaseAgeFilter) -> Self {
        self.release_age_filter = filter;
        self
    }

    /// 当前发布年龄过滤策略。
    pub fn release_age_filter(&self) -> &ReleaseAgeFilter {
        &self.release_age_filter
    }

    /// 读取 sparse index 快照。
    pub async fn index(
        &self,
        registry_code: &str,
        index_path: &str,
    ) -> Result<CargoIndexSnapshot, AppError> {
        let registry = crate::registry::normalize_registry_code(registry_code)?;
        let crate_name = CargoIndexPath::crate_name_from_path(index_path)?;
        let normalized_path = CargoIndexPath::to_index_path(&crate_name);
        let cache_key = format!("{registry}:{normalized_path}");
        let now = Utc::now();

        if let Some(snapshot) = self.cached(&cache_key, now) {
            return Ok(snapshot);
        }

        let versions = self.hosted_versions(&registry, &crate_name).await?;
        // 关闭合并时完全跳过上游，避免代理索引绕过 `cargo.merge.proxy-index-enabled`。
        let upstream = if self.proxy_index_enabled {
            self.provider.read(&registry, &normalized_path).await?
        } else {
            None
        };
        let snapshot = build_snapshot_with(
            &versions,
            upstream.as_ref(),
            now,
            Some(&self.release_age_filter),
        )?;
        self.store(cache_key, snapshot.clone());
        Ok(snapshot)
    }

    /// 使指定 crate 在该 registry 的索引缓存失效。
    ///
    /// 只删除对应的 `{registry}:{index_path}` 条目，避免批量发布时连累
    /// 其他 crate 的缓存。crate 名经 `CargoIndexPath` 规范化，因此大小写
    /// 不同的发布请求也会命中同一缓存键。
    pub fn invalidate_crate(&self, registry_code: &str, crate_name: &str) {
        let registry = registry_code.to_ascii_lowercase();
        let index_path = CargoIndexPath::to_index_path(crate_name);
        let key = format!("{registry}:{index_path}");
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = cache.entries.remove(&key) {
            cache.bytes = cache.bytes.saturating_sub(entry.size);
        }
    }

    /// 使某个 registry 的全部索引缓存失效。
    pub fn invalidate(&self, registry_code: &str) {
        let registry = registry_code.to_ascii_lowercase();
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .entries
            .retain(|key, _| !key.starts_with(&format!("{registry}:")));
    }

    /// 清空全部索引缓存。
    pub fn invalidate_all(&self) {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.entries.clear();
        cache.bytes = 0;
    }

    async fn hosted_versions(
        &self,
        registry: &str,
        crate_name: &str,
    ) -> Result<Vec<crate_version::Model>, AppError> {
        Entity::find()
            .filter(Column::RegistryCode.eq(registry))
            .filter(Column::CrateName.eq(crate_name))
            .filter(Column::Source.ne(CRATE_VERSION_SOURCE_PROXY_CACHE))
            .order_by_asc(Column::CrateVersion)
            .all(&self.db)
            .await
            .map_err(map_db_error)
    }

    fn cached(&self, key: &str, now: DateTime<Utc>) -> Option<CargoIndexSnapshot> {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let expired = match cache.entries.get(key) {
            Some(entry) => entry.stored_at.elapsed() >= INDEX_CACHE_TTL,
            None => false,
        };
        if expired {
            if let Some(entry) = cache.entries.remove(key) {
                cache.bytes = cache.bytes.saturating_sub(entry.size);
            }
            return None;
        }
        let entry = cache.entries.get(key)?;
        let mut snapshot = entry.snapshot.clone();
        snapshot.generated_at = now;
        Some(snapshot)
    }

    fn store(&self, key: String, snapshot: CargoIndexSnapshot) {
        let size = snapshot.body.len();
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if cache.entries.len() >= INDEX_CACHE_MAX_ENTRIES
            || cache.bytes + size > INDEX_CACHE_MAX_BYTES
        {
            cache.entries.clear();
            cache.bytes = 0;
        }
        if let Some(previous) = cache.entries.insert(
            key,
            IndexCacheEntry {
                snapshot,
                stored_at: Instant::now(),
                size,
            },
        ) {
            cache.bytes = cache.bytes.saturating_sub(previous.size);
        }
        cache.bytes += size;
    }
}

/// 缓存条目。
#[derive(Debug)]
struct IndexCacheEntry {
    snapshot: CargoIndexSnapshot,
    stored_at: Instant,
    size: usize,
}

/// 索引缓存。
#[derive(Debug, Default)]
struct IndexCache {
    entries: BTreeMap<String, IndexCacheEntry>,
    bytes: usize,
}

/// 合并本地与上游索引，生成快照（不做治理过滤）。
pub fn build_snapshot(
    versions: &[crate_version::Model],
    upstream: Option<&UpstreamIndex>,
    generated_at: DateTime<Utc>,
) -> Result<CargoIndexSnapshot, AppError> {
    build_snapshot_with(versions, upstream, generated_at, None)
}

/// 合并本地与上游索引，生成快照。
///
/// 本地版本优先：同一版本键以上游为准会被丢弃。传入发布年龄过滤策略时，
/// 不满足最小发布年龄的上游行不会进入结果集。
pub fn build_snapshot_with(
    versions: &[crate_version::Model],
    upstream: Option<&UpstreamIndex>,
    generated_at: DateTime<Utc>,
    release_age_filter: Option<&ReleaseAgeFilter>,
) -> Result<CargoIndexSnapshot, AppError> {
    let mut merged: BTreeMap<String, crate::model::CargoIndexLine> = BTreeMap::new();
    let mut ordered: Vec<&crate_version::Model> = versions.iter().collect();
    ordered.sort_by(|left, right| {
        compare_for_registry_output(
            left.yanked,
            &left.crate_version,
            right.yanked,
            &right.crate_version,
        )
    });
    for version in ordered {
        let line = to_index_line(version)?;
        let key = uniqueness_key(&line.vers).unwrap_or_else(|_| line.vers.clone());
        merged.entry(key).or_insert(line);
    }

    if let Some(upstream) = upstream {
        for raw in upstream.body.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let line: crate::model::CargoIndexLine =
                serde_json::from_str(trimmed).map_err(|_| {
                    AppError::with_message(
                        ErrorCode::CrateIndexJsonInvalid,
                        "Cargo index JSON 无法解析",
                    )
                })?;
            if let Some(filter) = release_age_filter
                && filter.should_filter(&line.name, line.pubtime.as_deref(), generated_at)
            {
                continue;
            }
            let key = uniqueness_key(&line.vers).unwrap_or_else(|_| line.vers.clone());
            merged.entry(key).or_insert(line);
        }
    }

    if merged.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CrateIndexNotFound,
            "crate index 不存在",
        ));
    }

    let mut lines: Vec<crate::model::CargoIndexLine> = merged.into_values().collect();
    lines.sort_by(|left, right| {
        compare_for_registry_output(left.yanked, &left.vers, right.yanked, &right.vers)
    });
    let mut body = String::new();
    for line in &lines {
        let json = serde_json::to_string(line).map_err(|_| {
            AppError::with_message(
                ErrorCode::CrateIndexJsonInvalid,
                "Cargo index JSON 无法序列化",
            )
        })?;
        body.push_str(&json);
        body.push('\n');
    }

    let local_last_modified = versions
        .iter()
        .map(|version| version.updated_at.with_timezone(&Utc))
        .max();
    let last_modified = match (
        local_last_modified,
        upstream.and_then(|value| value.last_modified),
    ) {
        (Some(local), Some(upstream)) => Some(local.max(upstream)),
        (Some(local), None) => Some(local),
        (None, Some(upstream)) => Some(upstream),
        (None, None) => None,
    };
    Ok(CargoIndexSnapshot::new(body, last_modified, generated_at))
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "查询 crate 版本失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}
