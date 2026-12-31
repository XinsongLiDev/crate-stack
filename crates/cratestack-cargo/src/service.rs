//! sparse index 生成与进程内缓存。
//!
//! `CargoIndexService` 的本地部分：读取 registry 下非代理缓存的版本记录，
//! 构造索引行，按 registry 输出顺序排序，生成正文与 ETag，并在进程内缓存 5 秒。
//! 上游代理索引合并通过 `ProxyIndexProvider` 注入，未接入时只返回本地索引。

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::crate_version::{self, Column, Entity};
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

/// 以 chrono 时长表示索引缓存 TTL，供与注入时钟比较。
fn cache_ttl_chrono() -> chrono::Duration {
    chrono::Duration::milliseconds(i64::try_from(INDEX_CACHE_TTL.as_millis()).unwrap_or(i64::MAX))
}

/// 上游代理索引提供者。
///
/// 返回上游索引正文与其最后修改时间；未接入代理缓存时返回 None。
// trait 仅在进程内被具体实现，固定 Rust 1.99，保留原生 async fn in trait。
#[allow(async_fn_in_trait)]
pub trait ProxyIndexProvider: Send + Sync {
    /// 读取指定 registry 与索引路径的上游索引。
    async fn read(
        &self,
        registry: &str,
        index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError>;

    /// 在后台读取上游索引。返回 None 表示实现不支持后台读取，调用方回退到 `read`。
    fn spawn_read(
        &self,
        _registry: &str,
        _index_path: &str,
    ) -> Option<tokio::sync::oneshot::Receiver<Result<Option<UpstreamIndex>, AppError>>> {
        None
    }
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

/// 计算发布年龄治理策略的稳定短摘要（SHA-256 前 16 个十六进制字符）。
///
/// `ReleaseAgeFilter` 的字段私有，这里使用其 `Debug` 输出作为规范化输入：
/// 字段顺序固定、豁免集合是 `BTreeSet`，同一策略的摘要在进程重启后保持一致。
fn governance_fingerprint(filter: &ReleaseAgeFilter) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"cargo-index-governance-v1:");
    hasher.update(format!("{filter:?}").as_bytes());
    let digest = hex::encode(hasher.finalize());
    digest[..16].to_owned()
}

/// sparse index 服务。
#[derive(Debug)]
pub struct CargoIndexService<P: ProxyIndexProvider> {
    db: DatabaseConnection,
    provider: P,
    proxy_index_enabled: bool,
    proxy_index_local_first: bool,
    proxy_index_local_wait_ms: u64,
    release_age_filter: ReleaseAgeFilter,
    /// 发布年龄治理策略的稳定短摘要，参与索引缓存键。
    governance_fingerprint: String,
    cache: Mutex<IndexCache>,
    /// 正在生成索引的缓存键 -> 完成通知，用于合并并发 miss。
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
    clock: Clock,
}

impl<P: ProxyIndexProvider> CargoIndexService<P> {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, provider: P) -> Self {
        let release_age_filter = ReleaseAgeFilter::default();
        let governance_fingerprint = governance_fingerprint(&release_age_filter);
        Self {
            db,
            provider,
            proxy_index_enabled: true,
            proxy_index_local_first: false,
            proxy_index_local_wait_ms: 0,
            release_age_filter,
            governance_fingerprint,
            cache: Mutex::new(IndexCache::default()),
            inflight: Mutex::new(HashMap::new()),
            clock: Clock::system(),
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

    /// 配置本地优先索引合并：本地已有版本时只等待上游合并的预算时长，
    /// 超时后立即返回本地索引，回源继续在后台完成。
    #[must_use]
    pub fn with_proxy_index_local_first(mut self, enabled: bool, wait_ms: u64) -> Self {
        self.proxy_index_local_first = enabled;
        self.proxy_index_local_wait_ms = wait_ms;
        self
    }

    /// 设置发布年龄过滤策略。
    ///
    /// 同时重算治理指纹：指纹参与索引缓存键，策略变更后旧缓存自然不再命中。
    #[must_use]
    pub fn with_release_age_filter(mut self, filter: ReleaseAgeFilter) -> Self {
        self.governance_fingerprint = governance_fingerprint(&filter);
        self.release_age_filter = filter;
        self
    }

    /// 当前发布年龄过滤策略。
    pub fn release_age_filter(&self) -> &ReleaseAgeFilter {
        &self.release_age_filter
    }

    /// 注入时间源；未注入时使用系统时钟。
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 读取 sparse index 快照。
    pub async fn index(
        &self,
        registry_code: &str,
        index_path: &str,
    ) -> Result<CargoIndexSnapshot, AppError> {
        let registry = crate::registry::normalize_registry_code(registry_code)?;
        let crate_name = CargoIndexPath::crate_name_from_path(index_path)?;
        let normalized_path = CargoIndexPath::to_index_path(&crate_name)?;
        let cache_key = self.cache_key(&registry, &normalized_path);
        self.load_or_compute(cache_key, || async {
            let now = self.clock.now();
            let versions = self.hosted_versions(&registry, &crate_name).await?;
            // 关闭合并时完全跳过上游，避免代理索引绕过 `cargo.merge.proxy-index-enabled`。
            let upstream = self
                .read_upstream_index(&registry, &normalized_path, !versions.is_empty())
                .await?;
            build_snapshot_with(
                &versions,
                upstream.as_ref(),
                now,
                Some(&self.release_age_filter),
            )
        })
        .await
    }

    /// 命中缓存则直接返回；未命中时同一缓存键只允许一个调用方生成索引，
    /// 其余调用方等待其结果，失败后由等待者重新竞争生成。
    async fn load_or_compute<F, Fut>(
        &self,
        cache_key: String,
        load: F,
    ) -> Result<CargoIndexSnapshot, AppError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<CargoIndexSnapshot, AppError>>,
    {
        loop {
            let now = self.clock.now();
            if let Some(snapshot) = self.cached(&cache_key, now) {
                return Ok(snapshot);
            }

            let flight = {
                let mut inflight = self
                    .inflight
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(snapshot) = self.cached(&cache_key, self.clock.now()) {
                    return Ok(snapshot);
                }
                if let Some(notify) = inflight.get(&cache_key).cloned() {
                    IndexFlight::Waiter(notify)
                } else {
                    let notify = Arc::new(tokio::sync::Notify::new());
                    inflight.insert(cache_key.clone(), notify.clone());
                    IndexFlight::Leader(IndexFlightGuard {
                        service: self,
                        key: cache_key.clone(),
                        notify,
                    })
                }
            };

            match flight {
                IndexFlight::Leader(guard) => {
                    let generated_at = self.clock.now();
                    let result = load().await;
                    if let Ok(snapshot) = &result {
                        self.store(cache_key.clone(), snapshot.clone(), generated_at);
                    }
                    drop(guard);
                    return result;
                }
                IndexFlight::Waiter(notify) => {
                    let notified = notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if let Some(snapshot) = self.cached(&cache_key, self.clock.now()) {
                        return Ok(snapshot);
                    }
                    let still_inflight = {
                        let inflight = self
                            .inflight
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        inflight
                            .get(&cache_key)
                            .is_some_and(|current| Arc::ptr_eq(current, &notify))
                    };
                    if still_inflight {
                        notified.await;
                    }
                }
            }
        }
    }

    async fn read_upstream_index(
        &self,
        registry: &str,
        normalized_path: &str,
        has_local_versions: bool,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        if !self.proxy_index_enabled {
            return Ok(None);
        }
        if !(has_local_versions && self.proxy_index_local_first) {
            return self.provider.read(registry, normalized_path).await;
        }
        if let Some(receiver) = self.provider.spawn_read(registry, normalized_path) {
            if self.proxy_index_local_wait_ms == 0 {
                tracing::debug!(
                    registry,
                    index_path = normalized_path,
                    "cargo 索引本地优先：跳过等待上游合并，后台刷新"
                );
                drop(receiver);
                return Ok(None);
            }
            let wait = Duration::from_millis(self.proxy_index_local_wait_ms);
            match tokio::time::timeout(wait, receiver).await {
                Ok(Ok(Ok(Some(upstream)))) => return Ok(Some(upstream)),
                Ok(Ok(Ok(None))) => return Ok(None),
                Ok(Ok(Err(error))) => {
                    tracing::warn!(
                        registry,
                        index_path = normalized_path,
                        code = error.code().as_code(),
                        error = %error,
                        "cargo 索引本地优先：上游合并失败，降级为本地索引"
                    );
                    return Ok(None);
                }
                Ok(Err(_)) => {
                    tracing::warn!(
                        registry,
                        index_path = normalized_path,
                        "cargo 索引本地优先：上游合并任务未返回结果"
                    );
                    return Ok(None);
                }
                Err(_) => {
                    tracing::debug!(
                        registry,
                        index_path = normalized_path,
                        wait_ms = self.proxy_index_local_wait_ms,
                        "cargo 索引本地优先：等待上游超时，降级为本地索引并继续后台刷新"
                    );
                    return Ok(None);
                }
            }
        }
        match self.provider.read(registry, normalized_path).await {
            Ok(upstream) => Ok(upstream),
            Err(error) => {
                tracing::warn!(
                    registry,
                    index_path = normalized_path,
                    code = error.code().as_code(),
                    error = %error,
                    "cargo 索引本地优先：上游读取失败，降级为本地索引"
                );
                Ok(None)
            }
        }
    }

    /// 索引缓存键：`{registry}:{治理指纹}:{index_path}`。
    ///
    /// 治理指纹覆盖影响索引输出的发布年龄策略（启用开关、最小年龄、豁免
    /// crate 列表）；策略变更后旧键自然不再命中。许可证过滤只在发布入口生效，
    /// 不参与索引输出，因此不进入指纹。
    fn cache_key(&self, registry: &str, index_path: &str) -> String {
        format!("{registry}:{}:{index_path}", self.governance_fingerprint)
    }

    /// 使指定 crate 在该 registry 的索引缓存失效。
    ///
    /// 只删除对应的 `{registry}:{治理指纹}:{index_path}` 条目，避免批量发布时
    /// 连累其他 crate 的缓存。crate 名经 `CargoIndexPath` 规范化，因此大小写
    /// 不同的发布请求也会命中同一缓存键。
    pub fn invalidate_crate(&self, registry_code: &str, crate_name: &str) {
        let registry = registry_code.to_ascii_lowercase();
        let Ok(index_path) = CargoIndexPath::to_index_path(crate_name) else {
            return;
        };
        let key = self.cache_key(&registry, &index_path);
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.remove(&key);
    }

    /// 使某个 registry 的全部索引缓存失效。
    pub fn invalidate(&self, registry_code: &str) {
        let registry = registry_code.to_ascii_lowercase();
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prefix = format!("{registry}:");
        let mut released = 0usize;
        cache.entries.retain(|key, entry| {
            if key.starts_with(&prefix) {
                released += entry.size;
                false
            } else {
                true
            }
        });
        cache.bytes = cache.bytes.saturating_sub(released);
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
        let expired =
            now.signed_duration_since(cache.entries.get(key)?.stored_at) >= cache_ttl_chrono();
        if expired {
            cache.remove(key);
            return None;
        }
        // 命中即刷新最近使用序号，使淘汰顺序反映访问热度而非写入先后。
        let stamp = cache.tick();
        let entry = cache.entries.get_mut(key)?;
        entry.last_used = stamp;
        let mut snapshot = entry.snapshot.clone();
        snapshot.generated_at = now;
        Some(snapshot)
    }

    fn store(&self, key: String, snapshot: CargoIndexSnapshot, now: DateTime<Utc>) {
        let size = snapshot.body.len();
        // 单条索引超过总预算时不缓存，避免 LRU 预算被单条超大条目击穿。
        if size > INDEX_CACHE_MAX_BYTES {
            return;
        }
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.remove(&key);
        cache.evict_for(size, now);
        let last_used = cache.tick();
        cache.entries.insert(
            key,
            IndexCacheEntry {
                snapshot,
                stored_at: now,
                last_used,
                size,
            },
        );
        cache.bytes += size;
    }
}

/// 并发 miss 时的角色：领导者负责生成，等待者等待同键生成结果。
enum IndexFlight<'a, P: ProxyIndexProvider> {
    Leader(IndexFlightGuard<'a, P>),
    Waiter(Arc<tokio::sync::Notify>),
}

/// 领导者守卫：无论成功、失败还是任务被取消，都移除进行中标记并唤醒等待者。
struct IndexFlightGuard<'a, P: ProxyIndexProvider> {
    service: &'a CargoIndexService<P>,
    key: String,
    notify: Arc<tokio::sync::Notify>,
}

impl<P: ProxyIndexProvider> Drop for IndexFlightGuard<'_, P> {
    fn drop(&mut self) {
        let removed = {
            let mut inflight = self
                .service
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inflight
                .get(&self.key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.notify))
            {
                inflight.remove(&self.key);
                true
            } else {
                false
            }
        };
        if removed {
            self.notify.notify_waiters();
        }
    }
}

/// 缓存条目。
#[derive(Debug)]
struct IndexCacheEntry {
    snapshot: CargoIndexSnapshot,
    stored_at: DateTime<Utc>,
    last_used: u64,
    size: usize,
}

/// 索引缓存，按最近使用顺序淘汰。
///
/// 淘汰单位是单个 crate 的索引条目，不会因为一次写入就清空全部缓存：
/// 先按 TTL 清理过期条目，仍超出条目数或字节上限时从最久未使用的条目开始淘汰。
#[derive(Debug, Default)]
struct IndexCache {
    entries: BTreeMap<String, IndexCacheEntry>,
    bytes: usize,
    clock: u64,
}

impl IndexCache {
    /// 推进使用序号，作为 LRU 排序依据。
    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// 移除条目并扣减占用字节。
    fn remove(&mut self, key: &str) -> Option<IndexCacheEntry> {
        let entry = self.entries.remove(key)?;
        self.bytes = self.bytes.saturating_sub(entry.size);
        Some(entry)
    }

    /// 淘汰最久未使用的条目，直到条目数与字节数都回到上限内。
    ///
    /// 调用时待写入条目的字节数尚未计入，因此按预留量判断字节上限。
    fn evict_for(&mut self, reserve: usize, now: DateTime<Utc>) {
        let expired: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, entry)| now.signed_duration_since(entry.stored_at) >= cache_ttl_chrono())
            .map(|(key, _)| key.clone())
            .collect();
        for key in expired {
            self.remove(&key);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= INDEX_CACHE_MAX_ENTRIES
                || self.bytes + reserve > INDEX_CACHE_MAX_BYTES)
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    self.remove(&key);
                }
                None => break,
            }
        }
    }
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
            // 上游索引单行损坏不应令整个 crate 索引 500，跳过坏行并保留其余可用版本。
            let line: crate::model::CargoIndexLine = match serde_json::from_str(trimmed) {
                Ok(line) => line,
                Err(error) => {
                    tracing::warn!(error = %error, line = trimmed, "跳过上游索引中的损坏 JSON 行");
                    continue;
                }
            };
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
            ErrorCode::ArtifactFileNotFound,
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
                ErrorCode::CargoExportJsonInvalid,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn base_time() -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).expect("测试时间戳必须有效")
    }

    fn snapshot(body: &str) -> CargoIndexSnapshot {
        CargoIndexSnapshot::new(body.to_owned(), None, cratestack_common::time::now())
    }

    fn keys(cache: &IndexCache) -> Vec<String> {
        cache.entries.keys().cloned().collect()
    }

    #[test]
    fn store_skips_oversized_snapshot() {
        let service = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex);
        let body = "x".repeat(INDEX_CACHE_MAX_BYTES + 1);
        service.store("oversized".to_owned(), snapshot(&body), base_time());
        assert!(
            service
                .cache
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entries
                .is_empty()
        );
    }

    #[test]
    fn store_then_hit_refreshes_generated_at() {
        // 缓存读写不访问数据库，可用 Disconnected 连接构造服务。
        let base = base_time();
        let service = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
            .with_clock(Clock::new(move || base));
        let key = service.cache_key("hosted", "de/mo/demo");
        service.store(key.clone(), snapshot("line"), base);

        let later = base + chrono::Duration::seconds(1);
        let hit = service.cached(&key, later).expect("写入后应命中");
        assert_eq!(hit.body, "line");
        assert_eq!(hit.generated_at, later, "命中应刷新生成时间");
        assert_eq!(service.cache.lock().map(|c| c.bytes).unwrap_or(0), 4);
        assert!(
            service
                .cached(&key, base + chrono::Duration::seconds(4))
                .is_some(),
            "TTL 内应继续命中"
        );
        assert!(
            service
                .cached(&key, base + chrono::Duration::seconds(5))
                .is_none(),
            "恰好达到 TTL 应过期"
        );
    }

    #[test]
    fn cache_key_tracks_release_age_governance_fingerprint() {
        let config = |enabled: bool, minutes: u64, exempt: &[&str]| {
            cratestack_config::CargoGovernanceConfig {
                release_age_enabled: enabled,
                release_age_min_minutes: minutes,
                release_age_exempt_crates: exempt.iter().map(|name| (*name).to_owned()).collect(),
                ..Default::default()
            }
        };
        let disabled = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
            .with_release_age_filter(ReleaseAgeFilter::from_config(&config(false, 1440, &[])));
        let default_key = disabled.cache_key("hosted", "de/mo/demo");
        assert_eq!(
            default_key,
            CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
                .with_release_age_filter(ReleaseAgeFilter::from_config(&config(false, 1440, &[])))
                .cache_key("hosted", "de/mo/demo"),
            "同一策略必须得到稳定摘要"
        );
        assert!(default_key.starts_with("hosted:"));
        assert!(default_key.ends_with(":de/mo/demo"));

        let enabled = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
            .with_release_age_filter(ReleaseAgeFilter::from_config(&config(true, 1440, &[])));
        let exempt = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
            .with_release_age_filter(ReleaseAgeFilter::from_config(&config(
                true,
                1440,
                &["demo"],
            )));
        let minutes = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex)
            .with_release_age_filter(ReleaseAgeFilter::from_config(&config(true, 60, &[])));
        assert_ne!(
            default_key,
            enabled.cache_key("hosted", "de/mo/demo"),
            "启用开关变化必须更换缓存键"
        );
        assert_ne!(
            enabled.cache_key("hosted", "de/mo/demo"),
            exempt.cache_key("hosted", "de/mo/demo"),
            "豁免列表变化必须更换缓存键"
        );
        assert_ne!(
            enabled.cache_key("hosted", "de/mo/demo"),
            minutes.cache_key("hosted", "de/mo/demo"),
            "最小年龄变化必须更换缓存键"
        );
    }

    #[test]
    fn invalidate_crate_only_drops_target_entry() {
        let service = CargoIndexService::new(DatabaseConnection::default(), NoProxyIndex);
        let now = base_time();
        let alpha = service.cache_key("hosted", "al/ph/alpha");
        let beta = service.cache_key("hosted", "be/ta/beta");
        service.store(alpha.clone(), snapshot("alpha"), now);
        service.store(beta.clone(), snapshot("beta"), now);

        service.invalidate_crate("hosted", "alpha");

        assert!(service.cached(&alpha, now).is_none());
        assert!(service.cached(&beta, now).is_some());
    }

    #[test]
    fn evict_for_drops_least_recently_used_entry_only() {
        let mut cache = IndexCache::default();
        let now = base_time();
        // 填满条目上限，并以写入顺序确定 last_used。
        for index in 0..INDEX_CACHE_MAX_ENTRIES {
            let key = format!("crate-{index}");
            let last_used = cache.tick();
            cache.entries.insert(
                key,
                IndexCacheEntry {
                    snapshot: snapshot("line"),
                    stored_at: now,
                    last_used,
                    size: 1,
                },
            );
            cache.bytes += 1;
        }
        // 把最旧条目刷新为最近使用，淘汰后它必须存活。
        let stamp = cache.tick();
        cache
            .entries
            .get_mut("crate-0")
            .expect("条目必须存在")
            .last_used = stamp;

        cache.evict_for(1, now);

        assert_eq!(cache.entries.len(), INDEX_CACHE_MAX_ENTRIES - 1);
        assert!(cache.entries.contains_key("crate-0"));
        assert!(
            !cache.entries.contains_key("crate-1"),
            "应淘汰最久未使用的 crate-1"
        );
        assert!(keys(&cache).len() < INDEX_CACHE_MAX_ENTRIES, "不得整表清空");
    }

    #[test]
    fn evict_for_respects_byte_budget() {
        let mut cache = IndexCache::default();
        let now = base_time();
        let half = INDEX_CACHE_MAX_BYTES / 2;
        for name in ["first", "second"] {
            let last_used = cache.tick();
            cache.entries.insert(
                name.to_owned(),
                IndexCacheEntry {
                    snapshot: snapshot(name),
                    stored_at: now,
                    last_used,
                    size: half,
                },
            );
            cache.bytes += half;
        }
        // 再写入 half 会超出 64 MiB，必须淘汰一个最旧条目而不是清空全部。
        cache.evict_for(half, now);
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key("second"));
        assert_eq!(cache.bytes, half);
    }

    #[test]
    fn evict_for_purges_expired_entries_first() {
        let mut cache = IndexCache::default();
        let now = base_time();
        cache.entries.insert(
            "stale".to_owned(),
            IndexCacheEntry {
                snapshot: snapshot("stale"),
                stored_at: now - chrono::Duration::seconds(6),
                last_used: 1,
                size: 10,
            },
        );
        cache.bytes = 10;
        cache.evict_for(0, now);
        assert!(cache.entries.is_empty());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn remove_keeps_byte_accounting_consistent() {
        let mut cache = IndexCache::default();
        cache.entries.insert(
            "key".to_owned(),
            IndexCacheEntry {
                snapshot: snapshot("key"),
                stored_at: base_time(),
                last_used: 1,
                size: 42,
            },
        );
        cache.bytes = 42;
        assert!(cache.remove("key").is_some());
        assert_eq!(cache.bytes, 0);
        assert!(cache.remove("key").is_none());
    }

    #[derive(Clone)]
    enum StubOutcome {
        Body(String),
        Error,
    }

    #[derive(Clone)]
    struct StubUpstreamProvider {
        outcome: StubOutcome,
        delay: Duration,
    }

    impl ProxyIndexProvider for StubUpstreamProvider {
        async fn read(
            &self,
            _registry: &str,
            _index_path: &str,
        ) -> Result<Option<UpstreamIndex>, AppError> {
            tokio::time::sleep(self.delay).await;
            match &self.outcome {
                StubOutcome::Body(body) => Ok(Some(UpstreamIndex {
                    body: body.clone(),
                    last_modified: None,
                })),
                StubOutcome::Error => Err(AppError::with_message(
                    ErrorCode::ProxyUpstreamError,
                    "stub upstream error",
                )),
            }
        }

        fn spawn_read(
            &self,
            registry: &str,
            index_path: &str,
        ) -> Option<tokio::sync::oneshot::Receiver<Result<Option<UpstreamIndex>, AppError>>>
        {
            let provider = self.clone();
            let registry = registry.to_owned();
            let index_path = index_path.to_owned();
            let (sender, receiver) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let result = provider.read(&registry, &index_path).await;
                let _ = sender.send(result);
            });
            Some(receiver)
        }
    }

    #[tokio::test]
    async fn local_first_returns_local_index_when_upstream_exceeds_wait_budget() {
        let provider = StubUpstreamProvider {
            outcome: StubOutcome::Body("upstream".to_owned()),
            delay: Duration::from_millis(200),
        };
        let service = CargoIndexService::new(DatabaseConnection::default(), provider)
            .with_proxy_index_local_first(true, 20);
        let upstream = service
            .read_upstream_index("hosted", "de/mo/demo", true)
            .await
            .expect("本地优先超时应降级为本地索引");
        assert!(upstream.is_none());
    }

    #[tokio::test]
    async fn local_first_merges_upstream_finished_within_wait_budget() {
        let provider = StubUpstreamProvider {
            outcome: StubOutcome::Body("upstream".to_owned()),
            delay: Duration::from_millis(5),
        };
        let service = CargoIndexService::new(DatabaseConnection::default(), provider)
            .with_proxy_index_local_first(true, 300);
        let upstream = service
            .read_upstream_index("hosted", "de/mo/demo", true)
            .await
            .expect("预算内完成应返回上游索引")
            .expect("应返回上游正文");
        assert_eq!(upstream.body, "upstream");
    }

    #[tokio::test]
    async fn local_first_degrades_when_upstream_fails_with_local_versions() {
        let provider = StubUpstreamProvider {
            outcome: StubOutcome::Error,
            delay: Duration::from_millis(1),
        };
        let service = CargoIndexService::new(DatabaseConnection::default(), provider)
            .with_proxy_index_local_first(true, 300);
        let upstream = service
            .read_upstream_index("hosted", "de/mo/demo", true)
            .await
            .expect("本地有版本时上游失败应降级");
        assert!(upstream.is_none());
    }

    #[tokio::test]
    async fn without_local_versions_upstream_error_is_propagated() {
        let provider = StubUpstreamProvider {
            outcome: StubOutcome::Error,
            delay: Duration::from_millis(1),
        };
        let service = CargoIndexService::new(DatabaseConnection::default(), provider)
            .with_proxy_index_local_first(true, 300);
        let error = service
            .read_upstream_index("hosted", "de/mo/demo", false)
            .await
            .expect_err("本地无版本时上游错误必须返回");
        assert_eq!(error.code(), ErrorCode::ProxyUpstreamError);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn concurrent_misses_share_one_generation() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let service = Arc::new(CargoIndexService::new(
            DatabaseConnection::default(),
            NoProxyIndex,
        ));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let service = Arc::clone(&service);
            let calls = Arc::clone(&calls);
            handles.push(tokio::spawn(async move {
                service
                    .load_or_compute("hosted:test:de/mo/demo".to_owned(), || async {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        Ok(snapshot("line"))
                    })
                    .await
            }));
        }
        for handle in handles {
            let result = handle.await.expect("并发任务不应 panic");
            assert_eq!(result.expect("应生成索引").body, "line");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "同一缓存键只能生成一次");
    }
}
