//! SHA-256 计算与 mtime 缓存。
//!
//! `Sha256ComputeService`：本地扫描需要反复计算文件摘要，命中
//! `sha256_mtime_cache` 中「mtime + size 都未变」的记录时直接复用旧摘要，避免
//! 重复读盘；同时提供并行索引能力，把「路径 → 摘要」的映射计算分摊到多个阻塞线程。
//!
//! 语义约定：
//! - 预检（dryRun）路径必须传 `write_cache = false`，不得污染缓存；
//! - 进程内副本上限 100000 条，按最近最少使用（LRU）淘汰，命中会刷新访问顺序；
//! - 缓存过期清理保留 30 天未访问的记录，由后台任务周期性触发。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use moka::policy::EvictionPolicy;
use moka::sync::Cache;
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set,
};

use cratestack_common::AppError;
use cratestack_common::error::ErrorCode;
use cratestack_common::time::Clock;
use cratestack_config::LocalScanConfig;
use cratestack_infra::entity::sha256_mtime_cache::{self, Column, Entity as Sha256CacheEntity};
use cratestack_infra::storage_relative_slash_path;

/// 进程内副本上限。
pub const MEMORY_CACHE_CAPACITY: usize = 100_000;
/// 并行度上限。
const MAX_PARALLELISM: usize = 32;
/// 低于该文件数量时不做并行，避免调度开销盖过收益。
const PARALLEL_MIN_FILES: usize = 10;
/// 缓存记录保留时长：30 天。
pub const CACHE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// 缓存清理默认周期：24 小时。
pub const CACHE_CLEANUP_DELAY_MS: i64 = 24 * 60 * 60 * 1000;
/// 单次清理批次大小，避免一次读取/删除全部过期记录。
const SHA256_CLEANUP_BATCH: u64 = 500;
/// 命中缓存时回写访问时间的最小间隔，避免每次读取都写数据库。
const CACHE_TOUCH_INTERVAL_MS: i64 = 60 * 60 * 1000;

/// 探测缓存条目。
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedDigest {
    mtime: i64,
    size_bytes: i64,
    sha256: String,
    last_accessed_at: i64,
}

/// 构建按最近最少使用策略淘汰的内存缓存。
fn memory_cache(capacity: u64) -> Cache<String, CachedDigest> {
    Cache::builder()
        .max_capacity(capacity)
        .eviction_policy(EvictionPolicy::lru())
        .build()
}

/// 可跨服务共享的 SHA-256 内存副本，由 `AppState` 持有并注入各服务。
#[derive(Clone, Debug)]
pub struct Sha256MemoryCache {
    inner: Cache<String, CachedDigest>,
}

impl Sha256MemoryCache {
    /// 构造一份独立缓存。
    pub fn new() -> Self {
        Self {
            inner: memory_cache(u64::try_from(MEMORY_CACHE_CAPACITY).unwrap_or(u64::MAX)),
        }
    }

    fn entry_count(&self) -> u64 {
        self.inner.entry_count()
    }

    fn get(&self, key: &str) -> Option<CachedDigest> {
        self.inner.get(key)
    }

    fn insert(&self, key: String, value: CachedDigest) {
        self.inner.insert(key, value);
    }

    fn invalidate(&self, key: &str) {
        self.inner.invalidate(key);
    }

    fn run_pending_tasks(&self) {
        self.inner.run_pending_tasks();
    }
}

impl Default for Sha256MemoryCache {
    fn default() -> Self {
        Self::new()
    }
}

/// SHA-256 计算与 mtime 缓存服务。
#[derive(Clone)]
pub struct Sha256MtimeCache {
    db: DatabaseConnection,
    enabled: bool,
    /// 配置值原样保存：`-1` 表示按 CPU 核数自动推导。
    parallelism: i64,
    memory: Sha256MemoryCache,
    clock: Clock,
    /// 存储根目录；仅用于将文件路径映射为数据库中的相对路径键。
    storage_root: Option<PathBuf>,
}

impl std::fmt::Debug for Sha256MtimeCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Sha256MtimeCache")
            .field("enabled", &self.enabled)
            .field("parallelism", &self.parallelism)
            .field("memory_entries", &self.memory_len())
            .finish()
    }
}

impl Sha256MtimeCache {
    /// 使用本地扫描配置构造。
    pub fn new(db: DatabaseConnection, config: &LocalScanConfig) -> Self {
        Self {
            db,
            enabled: config.sha256_mtime_cache_enabled,
            parallelism: config.sha256_parallelism,
            memory: Sha256MemoryCache::new(),
            clock: Clock::system(),
            storage_root: None,
        }
    }

    /// 使用指定时钟计算缓存访问时间与过期截止点，便于测试注入。
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 注入共享的内存副本，使过期清理能失效其他服务持有的同一份缓存。
    #[must_use]
    pub fn with_memory_cache(mut self, memory: Sha256MemoryCache) -> Self {
        self.memory = memory;
        self
    }

    /// 指定存储根目录，使持久化缓存键保持为相对路径且内存键按根目录隔离。
    #[must_use]
    pub fn with_storage_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.storage_root = Some(root.into());
        self
    }

    /// 缓存是否启用。
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 目标准并行度。
    pub fn resolve_parallelism(&self) -> usize {
        let available = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1);
        parallelism_for(self.parallelism, available)
    }

    /// 进程内缓存条目数（仅用于诊断）。
    pub fn memory_len(&self) -> usize {
        usize::try_from(self.memory.entry_count()).unwrap_or(usize::MAX)
    }

    /// 计算文件摘要，命中 mtime 缓存时直接复用。
    pub async fn sha256(&self, path: &Path, write_cache: bool) -> Result<String, AppError> {
        if self.enabled
            && let Some(digest) = self.try_read_mtime_cache(path).await?
        {
            return Ok(digest);
        }
        let digest = compute_sha256(path).await?;
        if write_cache && self.enabled {
            self.update_mtime_cache(path, &digest).await?;
        }
        Ok(digest)
    }

    /// 批量计算摘要，返回 `sha256 -> 路径` 映射；重复摘要保留输入顺序中的第一个。
    pub async fn index_files_by_sha256(
        &self,
        files: &[PathBuf],
        write_cache: bool,
    ) -> Result<HashMap<String, PathBuf>, AppError> {
        let parallelism = self.resolve_parallelism();
        if parallelism <= 1 || files.len() < PARALLEL_MIN_FILES {
            let mut index = HashMap::with_capacity(files.len());
            for file in files {
                let digest = self.sha256(file, write_cache).await?;
                index.entry(digest).or_insert_with(|| file.clone());
            }
            return Ok(index);
        }
        let semaphore = Arc::new(tokio::sync::Semaphore::new(parallelism));
        let mut handles = Vec::with_capacity(files.len());
        for file in files {
            let file = file.clone();
            let service = self.clone();
            let permit_source = Arc::clone(&semaphore);
            handles.push(tokio::spawn(async move {
                let permit = permit_source
                    .acquire_owned()
                    .await
                    .map_err(|_| AppError::new(ErrorCode::InternalError))?;
                let digest = service.sha256(&file, write_cache).await?;
                drop(permit);
                Ok::<String, AppError>(digest)
            }));
        }
        let mut index = HashMap::with_capacity(files.len());
        for (file, handle) in files.iter().zip(handles) {
            let digest = handle.await.map_err(join_error)??;
            index.entry(digest).or_insert_with(|| file.clone());
        }
        Ok(index)
    }

    /// 清理过期缓存记录，返回删除行数。
    pub async fn cleanup_expired(&self) -> Result<u64, AppError> {
        if !self.enabled {
            return Ok(0);
        }
        let cutoff = self.clock.now().timestamp_millis() - CACHE_TTL_MS;
        let mut removed = 0_u64;
        loop {
            // 分批取出过期键：既不静默截断，也避免一次性把全部过期路径读进内存。
            let expired_paths: Vec<String> = Sha256CacheEntity::find()
                .select_only()
                .column(Column::FilePath)
                .filter(Column::LastAccessedAt.lt(cutoff))
                .order_by_asc(Column::FilePath)
                .limit(SHA256_CLEANUP_BATCH)
                .into_tuple()
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            if expired_paths.is_empty() {
                break;
            }
            // 删除时再次限定访问时间，避免并发刷新过的记录被误删。
            let outcome = Sha256CacheEntity::delete_many()
                .filter(Column::LastAccessedAt.lt(cutoff))
                .filter(Column::FilePath.is_in(expired_paths.clone()))
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            for relative in &expired_paths {
                if let Some(memory_key) = self.memory_key(relative) {
                    self.memory.invalidate(&memory_key);
                }
            }
            removed = removed.saturating_add(outcome.rows_affected);
            if outcome.rows_affected == 0 {
                // 已选中的行都被并发刷新，下一轮会重新筛选；为防异常后端死循环直接结束。
                break;
            }
        }
        self.memory.run_pending_tasks();
        Ok(removed)
    }

    /// 尝试从缓存读取摘要。
    async fn try_read_mtime_cache(&self, path: &Path) -> Result<Option<String>, AppError> {
        let Some((db_key, memory_key)) = self.cache_keys(path) else {
            return Ok(None);
        };
        let Some((mtime, size_bytes)) = file_signature_async(path).await? else {
            return Ok(None);
        };
        if let Some(cached) = self.memory.get(&memory_key)
            && cached.mtime == mtime
            && cached.size_bytes == size_bytes
        {
            self.touch_last_accessed(&db_key, &memory_key, &cached)
                .await;
            return Ok(Some(cached.sha256));
        }
        // 缓存读取属于尽力而为：数据库锁冲突或不可用时放弃缓存命中，不影响摘要计算。
        let row = match Sha256CacheEntity::find()
            .filter(Column::FilePath.eq(db_key.as_str()))
            .one(&self.db)
            .await
        {
            Ok(row) => row,
            Err(error) => {
                tracing::warn!(error = %error, "SHA-256 缓存读取失败，跳过缓存命中");
                return Ok(None);
            }
        };
        let Some(row) = row else {
            return Ok(None);
        };
        let cached = CachedDigest {
            mtime: row.mtime,
            size_bytes: row.size_bytes,
            sha256: row.sha256,
            last_accessed_at: row.last_accessed_at,
        };
        let matched = cached.mtime == mtime && cached.size_bytes == size_bytes;
        let sha256 = cached.sha256.clone();
        self.memory_put(memory_key.clone(), cached.clone());
        if matched {
            self.touch_last_accessed(&db_key, &memory_key, &cached)
                .await;
            Ok(Some(sha256))
        } else {
            Ok(None)
        }
    }

    /// 缓存命中时刷新持久化访问时间，避免仍被频繁使用的文件在 30 天后被判过期。
    /// 刷新属于尽力而为：失败只告警，不影响调用方使用摘要。
    async fn touch_last_accessed(&self, db_key: &str, memory_key: &str, cached: &CachedDigest) {
        let now = self.clock.now().timestamp_millis();
        if now.saturating_sub(cached.last_accessed_at) < CACHE_TOUCH_INTERVAL_MS {
            return;
        }
        let updated = Sha256CacheEntity::update_many()
            .col_expr(Column::LastAccessedAt, Expr::value(now))
            .filter(Column::FilePath.eq(db_key))
            .filter(Column::LastAccessedAt.lt(now - CACHE_TOUCH_INTERVAL_MS))
            .exec(&self.db)
            .await;
        if let Err(error) = updated {
            tracing::warn!(error = %error, "SHA-256 缓存访问时间刷新失败，已跳过");
            return;
        }
        let mut refreshed = cached.clone();
        refreshed.last_accessed_at = now;
        self.memory_put(memory_key.to_owned(), refreshed);
    }

    /// 写入或更新 mtime 缓存。
    async fn update_mtime_cache(&self, path: &Path, sha256: &str) -> Result<(), AppError> {
        let Some((db_key, memory_key)) = self.cache_keys(path) else {
            return Ok(());
        };
        let Some((mtime, size_bytes)) = file_signature_async(path).await? else {
            return Ok(());
        };
        let now = self.clock.now().timestamp_millis();
        // 单条 upsert 避免先查后插在并发（以及 SQLite 单写者）下的唯一键冲突与锁等待。
        let active = sha256_mtime_cache::ActiveModel {
            file_path: Set(db_key),
            mtime: Set(mtime),
            size_bytes: Set(size_bytes),
            sha256: Set(sha256.to_owned()),
            last_accessed_at: Set(now),
            ..Default::default()
        };
        let written = Sha256CacheEntity::insert(active)
            .on_conflict(
                OnConflict::column(Column::FilePath)
                    .update_columns([
                        Column::Mtime,
                        Column::SizeBytes,
                        Column::Sha256,
                        Column::LastAccessedAt,
                    ])
                    .to_owned(),
            )
            .exec(&self.db)
            .await;
        if let Err(error) = written {
            // 缓存写入是尽力而为：锁冲突/数据库不可用时只告警，不影响调用方拿到摘要。
            tracing::warn!(error = %error, "SHA-256 缓存写入失败，已跳过");
            return Ok(());
        }
        self.memory_put(
            memory_key,
            CachedDigest {
                mtime,
                size_bytes,
                sha256: sha256.to_owned(),
                last_accessed_at: now,
            },
        );
        Ok(())
    }

    /// 计算数据库相对键与进程内内存键；未配置存储根目录或路径越界时跳过缓存。
    fn cache_keys(&self, path: &Path) -> Option<(String, String)> {
        let root = self.storage_root.as_deref()?;
        let relative = storage_relative_slash_path(path, root)?;
        let memory_key = self.memory_key(&relative)?;
        Some((relative, memory_key))
    }

    /// 按数据库相对路径还原进程内缓存键；未配置存储根目录时返回 `None`。
    fn memory_key(&self, relative: &str) -> Option<String> {
        let root = self.storage_root.as_deref()?;
        Some(format!("{}\u{0}{relative}", root.to_string_lossy()))
    }

    fn memory_put(&self, key: String, value: CachedDigest) {
        self.memory.insert(key, value);
    }
}

/// 推导并行度：`-1` 按 CPU 核数减一，其余夹到 1..=32。
pub fn parallelism_for(configured: i64, available: usize) -> usize {
    if configured == -1 {
        return available.saturating_sub(1).max(1);
    }
    let configured = usize::try_from(configured).unwrap_or(1).max(1);
    configured.clamp(1, MAX_PARALLELISM)
}

/// 在阻塞线程池中读取文件签名，避免 async 热路径直接调用 std::fs。
async fn file_signature_async(path: &Path) -> Result<Option<(i64, i64)>, AppError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || file_signature(&path))
        .await
        .map_err(|error| {
            tracing::error!(%error, "文件签名读取任务被取消");
            AppError::new(ErrorCode::InternalError)
        })?
}

/// 读取文件的 mtime（毫秒）与大小；文件不可读时返回 `None`。
fn file_signature(path: &Path) -> Result<Option<(i64, i64)>, AppError> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let size_bytes = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| i64::try_from(value.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    Ok(Some((mtime, size_bytes)))
}

/// 在阻塞线程池内计算摘要。
async fn compute_sha256(path: &Path) -> Result<String, AppError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || digest_of(&path))
        .await
        .map_err(join_error)?
}

/// 同步计算摘要，复用存储层的统一 1 MiB 顺序读取实现。
fn digest_of(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "SHA-256 缓存数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallelism_follows_cpu_count_when_auto() {
        assert_eq!(parallelism_for(-1, 1), 1);
        assert_eq!(parallelism_for(-1, 8), 7);
    }

    #[test]
    fn parallelism_is_clamped_to_bounds() {
        assert_eq!(parallelism_for(0, 8), 1);
        assert_eq!(parallelism_for(4, 8), 4);
        assert_eq!(parallelism_for(1024, 8), MAX_PARALLELISM);
    }

    #[test]
    fn memory_cache_evicts_oldest_entry() {
        let cache = memory_cache(MEMORY_CACHE_CAPACITY as u64);
        for index in 0..MEMORY_CACHE_CAPACITY + 1 {
            cache.insert(
                format!("key-{index}"),
                CachedDigest {
                    mtime: index as i64,
                    size_bytes: 1,
                    sha256: format!("{index:064x}"),
                    last_accessed_at: 0,
                },
            );
        }
        cache.run_pending_tasks();
        assert_eq!(cache.entry_count(), MEMORY_CACHE_CAPACITY as u64);
        assert!(cache.get("key-0").is_none());
        assert!(cache.get(&format!("key-{MEMORY_CACHE_CAPACITY}")).is_some());
    }

    #[test]
    fn memory_cache_keeps_recently_accessed_entry() {
        let cache = memory_cache(MEMORY_CACHE_CAPACITY as u64);
        for index in 0..MEMORY_CACHE_CAPACITY {
            cache.insert(
                format!("key-{index}"),
                CachedDigest {
                    mtime: index as i64,
                    size_bytes: 1,
                    sha256: format!("{index:064x}"),
                    last_accessed_at: 0,
                },
            );
        }
        // 访问最老的条目，使其变为最近使用；此时最久未使用的是 key-1。
        assert!(cache.get("key-0").is_some());
        cache.insert(
            format!("key-{MEMORY_CACHE_CAPACITY}"),
            CachedDigest {
                mtime: MEMORY_CACHE_CAPACITY as i64,
                size_bytes: 1,
                sha256: format!("{:064x}", MEMORY_CACHE_CAPACITY),
                last_accessed_at: 0,
            },
        );
        cache.run_pending_tasks();
        assert_eq!(cache.entry_count(), MEMORY_CACHE_CAPACITY as u64);
        assert!(cache.get("key-1").is_none(), "最久未使用的 key-1 应被淘汰");
        assert!(
            cache.get("key-0").is_some(),
            "访问过的 key-0 不应先于 key-1 被淘汰"
        );
    }
}
