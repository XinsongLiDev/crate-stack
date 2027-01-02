//! SHA-256 计算与 mtime 缓存。
//!
//! `Sha256ComputeService`：本地扫描需要反复计算文件摘要，命中
//! `sha256_mtime_cache` 中「mtime + size 都未变」的记录时直接复用旧摘要，避免
//! 重复读盘；批量索引使用固定数量的阻塞 worker 计算摘要，并按批合并缓存读写与
//! 访问时间刷新，避免逐文件 `spawn_blocking` 抖动阻塞线程池。
//!
//! 语义约定：
//! - 预检（dryRun）路径必须传 `write_cache = false`，不得污染缓存；
//! - 进程内副本上限 100000 条，按最近最少使用（LRU）淘汰，命中会刷新访问顺序；
//! - 缓存过期清理保留 30 天未访问的记录，由后台任务周期性触发。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
/// 批量读取缓存键的单批数量。
const CACHE_READ_BATCH: usize = 500;
/// 批量刷新访问时间的单批数量。
const CACHE_TOUCH_BATCH: usize = 500;
/// 批量 upsert 缓存的单批行数；每行 5 个绑定参数，控制在旧版 SQLite 999 参数上限内。
const CACHE_WRITE_BATCH: usize = 100;

/// 探测缓存条目。
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedDigest {
    mtime: i64,
    size_bytes: i64,
    sha256: String,
    last_accessed_at: i64,
}

#[derive(Debug, Clone, Default)]
struct FileProbe {
    keys: Option<(String, String)>,
    signature: Option<(i64, i64)>,
    memory_digest: Option<String>,
    touch: Option<CachedDigest>,
}

#[derive(Debug)]
struct ProbeTask {
    index: usize,
    path: PathBuf,
    db_key: String,
    memory_key: String,
}

#[derive(Debug, Default)]
struct ProbeFields {
    signature: Option<(i64, i64)>,
    memory_digest: Option<String>,
    touch: Option<CachedDigest>,
}

#[derive(Debug)]
struct TouchTarget {
    db_key: String,
    memory_key: String,
    cached: CachedDigest,
}

#[derive(Debug)]
struct CacheWrite {
    db_key: String,
    memory_key: String,
    mtime: i64,
    size_bytes: i64,
    sha256: String,
}

/// 批量索引返回的单文件摘要与大小。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFileDigest {
    /// 文件路径。
    pub path: PathBuf,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 文件 SHA-256（小写十六进制）。
    pub sha256: String,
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

    /// 批量计算摘要与大小，返回按输入顺序排列的逐文件结果。
    pub async fn index_file_digests(
        &self,
        files: &[PathBuf],
        write_cache: bool,
    ) -> Result<Vec<IndexedFileDigest>, AppError> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let now = self.clock.now().timestamp_millis();
        let probes = self.probe_files(files, now).await?;

        let mut digests: Vec<Option<String>> = vec![None; files.len()];
        let mut sizes: Vec<Option<i64>> = probes
            .iter()
            .map(|probe| probe.signature.map(|(_, size_bytes)| size_bytes))
            .collect();
        let mut touch_targets: Vec<TouchTarget> = Vec::new();
        let mut lookup_keys: Vec<String> = Vec::new();
        for (index, probe) in probes.iter().enumerate() {
            if let Some(digest) = &probe.memory_digest {
                digests[index] = Some(digest.clone());
            }
            let Some((db_key, memory_key)) = &probe.keys else {
                continue;
            };
            if let Some(cached) = &probe.touch {
                touch_targets.push(TouchTarget {
                    db_key: db_key.clone(),
                    memory_key: memory_key.clone(),
                    cached: cached.clone(),
                });
            }
            if probe.signature.is_some() && digests[index].is_none() {
                lookup_keys.push(db_key.clone());
            }
        }

        if !lookup_keys.is_empty() {
            lookup_keys.sort();
            lookup_keys.dedup();
            let cached_rows = self.load_cache_rows(&lookup_keys).await;
            for (index, probe) in probes.iter().enumerate() {
                if digests[index].is_some() {
                    continue;
                }
                let Some((db_key, memory_key)) = &probe.keys else {
                    continue;
                };
                let Some((mtime, size_bytes)) = probe.signature else {
                    continue;
                };
                let Some(cached) = cached_rows.get(db_key).cloned() else {
                    continue;
                };
                let matched = cached.mtime == mtime && cached.size_bytes == size_bytes;
                self.memory_put(memory_key.clone(), cached.clone());
                if matched {
                    digests[index] = Some(cached.sha256.clone());
                    if now.saturating_sub(cached.last_accessed_at) >= CACHE_TOUCH_INTERVAL_MS {
                        touch_targets.push(TouchTarget {
                            db_key: db_key.clone(),
                            memory_key: memory_key.clone(),
                            cached,
                        });
                    }
                }
            }
        }

        let mut miss_indices = Vec::new();
        let mut miss_paths = Vec::new();
        for (index, digest) in digests.iter().enumerate() {
            if digest.is_none() {
                miss_indices.push(index);
                miss_paths.push(files[index].clone());
            }
        }
        if !miss_paths.is_empty() {
            let computed = hash_files_in_workers(&miss_paths, self.resolve_parallelism()).await?;
            for (miss_index, (digest, size_bytes)) in miss_indices.iter().copied().zip(computed) {
                digests[miss_index] = Some(digest);
                sizes[miss_index] = Some(size_bytes);
            }
        }

        if !touch_targets.is_empty() {
            self.touch_last_accessed_batch(touch_targets, now).await;
        }

        if write_cache && self.enabled {
            let mut cache_writes: HashMap<String, CacheWrite> = HashMap::new();
            for &index in &miss_indices {
                let Some(digest) = digests[index].as_deref() else {
                    continue;
                };
                let Some((db_key, memory_key)) = probes[index].keys.as_ref() else {
                    continue;
                };
                let Some((mtime, size_bytes)) = probes[index].signature else {
                    continue;
                };
                cache_writes
                    .entry(db_key.clone())
                    .or_insert_with(|| CacheWrite {
                        db_key: db_key.clone(),
                        memory_key: memory_key.clone(),
                        mtime,
                        size_bytes,
                        sha256: digest.to_owned(),
                    });
            }
            if !cache_writes.is_empty() {
                let mut writes: Vec<CacheWrite> = cache_writes.into_values().collect();
                writes.sort_by(|left, right| left.db_key.cmp(&right.db_key));
                self.write_cache_rows(&writes, now).await;
            }
        }

        let mut index = Vec::with_capacity(files.len());
        for (file_index, file) in files.iter().enumerate() {
            let Some(digest) = digests[file_index].take() else {
                return Err(AppError::new(ErrorCode::InternalError));
            };
            index.push(IndexedFileDigest {
                path: file.clone(),
                size_bytes: sizes[file_index].unwrap_or(0),
                sha256: digest,
            });
        }
        Ok(index)
    }

    /// 批量计算摘要，返回 `sha256 -> 路径` 映射；重复摘要保留输入顺序中的第一个。
    pub async fn index_files_by_sha256(
        &self,
        files: &[PathBuf],
        write_cache: bool,
    ) -> Result<HashMap<String, PathBuf>, AppError> {
        let digests = self.index_file_digests(files, write_cache).await?;
        let mut index = HashMap::with_capacity(digests.len());
        for entry in digests {
            index.entry(entry.sha256).or_insert(entry.path);
        }
        Ok(index)
    }

    async fn probe_files(&self, files: &[PathBuf], now: i64) -> Result<Vec<FileProbe>, AppError> {
        let mut probes = vec![FileProbe::default(); files.len()];
        if !self.enabled {
            return Ok(probes);
        }
        let mut tasks = Vec::new();
        for (index, file) in files.iter().enumerate() {
            if let Some((db_key, memory_key)) = self.cache_keys(file) {
                tasks.push(ProbeTask {
                    index,
                    path: file.clone(),
                    db_key,
                    memory_key,
                });
            }
        }
        if tasks.is_empty() {
            return Ok(probes);
        }
        let worker_count = self.resolve_parallelism().min(tasks.len()).max(1);
        let tasks = Arc::new(tasks);
        let next = Arc::new(AtomicUsize::new(0));
        let memory = self.memory.clone();
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let tasks = Arc::clone(&tasks);
            let next = Arc::clone(&next);
            let memory = memory.clone();
            handles.push(tokio::task::spawn_blocking(move || {
                let mut outcomes = Vec::new();
                loop {
                    let task_index = next.fetch_add(1, Ordering::Relaxed);
                    if task_index >= tasks.len() {
                        break;
                    }
                    let task = &tasks[task_index];
                    let fields = probe_file(&memory, &task.path, &task.memory_key, now);
                    outcomes.push((
                        task.index,
                        task.db_key.clone(),
                        task.memory_key.clone(),
                        fields,
                    ));
                }
                outcomes
            }));
        }
        type ProbeSlot = Option<(String, String, Result<ProbeFields, AppError>)>;
        let mut slots: Vec<ProbeSlot> = (0..files.len()).map(|_| None).collect();
        let mut join_failure: Option<AppError> = None;
        for handle in handles {
            match handle.await {
                Ok(outcomes) => {
                    for (index, db_key, memory_key, fields) in outcomes {
                        slots[index] = Some((db_key, memory_key, fields));
                    }
                }
                Err(error) => {
                    if join_failure.is_none() {
                        join_failure = Some(join_error(error));
                    }
                }
            }
        }
        if let Some(error) = join_failure {
            return Err(error);
        }
        for (index, slot) in slots.into_iter().enumerate() {
            let Some((db_key, memory_key, fields)) = slot else {
                continue;
            };
            let fields = fields?;
            probes[index] = FileProbe {
                keys: Some((db_key, memory_key)),
                signature: fields.signature,
                memory_digest: fields.memory_digest,
                touch: fields.touch,
            };
        }
        Ok(probes)
    }

    async fn load_cache_rows(&self, keys: &[String]) -> HashMap<String, CachedDigest> {
        let mut cached_rows = HashMap::new();
        for chunk in keys.chunks(CACHE_READ_BATCH) {
            let queried = Sha256CacheEntity::find()
                .filter(Column::FilePath.is_in(chunk.to_vec()))
                .all(&self.db)
                .await;
            match queried {
                Ok(rows) => {
                    for row in rows {
                        cached_rows.insert(
                            row.file_path.clone(),
                            CachedDigest {
                                mtime: row.mtime,
                                size_bytes: row.size_bytes,
                                sha256: row.sha256,
                                last_accessed_at: row.last_accessed_at,
                            },
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, "SHA-256 缓存读取失败，跳过缓存命中");
                }
            }
        }
        cached_rows
    }

    async fn touch_last_accessed_batch(&self, targets: Vec<TouchTarget>, now: i64) {
        let mut by_key: HashMap<String, TouchTarget> = HashMap::new();
        for target in targets {
            by_key.entry(target.db_key.clone()).or_insert(target);
        }
        let mut targets: Vec<TouchTarget> = by_key.into_values().collect();
        targets.sort_by(|left, right| left.db_key.cmp(&right.db_key));
        let cutoff = now - CACHE_TOUCH_INTERVAL_MS;
        for chunk in targets.chunks(CACHE_TOUCH_BATCH) {
            let keys: Vec<String> = chunk.iter().map(|target| target.db_key.clone()).collect();
            let updated = Sha256CacheEntity::update_many()
                .col_expr(Column::LastAccessedAt, Expr::value(now))
                .filter(Column::FilePath.is_in(keys))
                .filter(Column::LastAccessedAt.lt(cutoff))
                .exec(&self.db)
                .await;
            if let Err(error) = updated {
                tracing::warn!(error = %error, "SHA-256 缓存访问时间刷新失败，已跳过");
                continue;
            }
            for target in chunk {
                let mut refreshed = target.cached.clone();
                refreshed.last_accessed_at = now;
                self.memory_put(target.memory_key.clone(), refreshed);
            }
        }
    }

    async fn write_cache_rows(&self, writes: &[CacheWrite], now: i64) {
        for chunk in writes.chunks(CACHE_WRITE_BATCH) {
            let models: Vec<sha256_mtime_cache::ActiveModel> = chunk
                .iter()
                .map(|write| sha256_mtime_cache::ActiveModel {
                    file_path: Set(write.db_key.clone()),
                    mtime: Set(write.mtime),
                    size_bytes: Set(write.size_bytes),
                    sha256: Set(write.sha256.clone()),
                    last_accessed_at: Set(now),
                    ..Default::default()
                })
                .collect();
            let written = Sha256CacheEntity::insert_many(models)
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
                tracing::warn!(error = %error, "SHA-256 缓存写入失败，已跳过");
                continue;
            }
            for write in chunk {
                self.memory_put(
                    write.memory_key.clone(),
                    CachedDigest {
                        mtime: write.mtime,
                        size_bytes: write.size_bytes,
                        sha256: write.sha256.clone(),
                        last_accessed_at: now,
                    },
                );
            }
        }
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

fn probe_file(
    memory: &Sha256MemoryCache,
    path: &Path,
    memory_key: &str,
    now: i64,
) -> Result<ProbeFields, AppError> {
    let Some((mtime, size_bytes)) = file_signature(path)? else {
        return Ok(ProbeFields::default());
    };
    let mut fields = ProbeFields {
        signature: Some((mtime, size_bytes)),
        ..Default::default()
    };
    if let Some(cached) = memory.get(memory_key)
        && cached.mtime == mtime
        && cached.size_bytes == size_bytes
    {
        if now.saturating_sub(cached.last_accessed_at) >= CACHE_TOUCH_INTERVAL_MS {
            fields.touch = Some(cached.clone());
        }
        fields.memory_digest = Some(cached.sha256.clone());
    }
    Ok(fields)
}

/// 用固定数量的阻塞 worker 批量计算摘要；大文件由共享游标动态分配，避免单任务分区倾斜。
async fn hash_files_in_workers(
    paths: &[PathBuf],
    parallelism: usize,
) -> Result<Vec<(String, i64)>, AppError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let worker_count = if parallelism <= 1 || paths.len() < PARALLEL_MIN_FILES {
        1
    } else {
        parallelism.min(paths.len()).max(1)
    };
    let shared_paths = Arc::new(paths.to_vec());
    let next = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let shared_paths = Arc::clone(&shared_paths);
        let next = Arc::clone(&next);
        handles.push(tokio::task::spawn_blocking(move || {
            let mut results = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= shared_paths.len() {
                    break;
                }
                let digest = digest_and_size(&shared_paths[index]);
                results.push((index, digest));
            }
            results
        }));
    }
    let mut results: Vec<Option<Result<(String, i64), AppError>>> =
        (0..paths.len()).map(|_| None).collect();
    let mut join_failure: Option<AppError> = None;
    for handle in handles {
        match handle.await {
            Ok(worker_results) => {
                for (index, digest) in worker_results {
                    results[index] = Some(digest);
                }
            }
            Err(error) => {
                if join_failure.is_none() {
                    join_failure = Some(join_error(error));
                }
            }
        }
    }
    if let Some(error) = join_failure {
        return Err(error);
    }
    let mut digests = Vec::with_capacity(paths.len());
    for result in results {
        let result = result.ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
        digests.push(result?);
    }
    Ok(digests)
}

/// 在阻塞 worker 内计算摘要并附带文件大小；大小读取失败不影响摘要结果。
fn digest_and_size(path: &Path) -> Result<(String, i64), AppError> {
    let digest = digest_of(path)?;
    let size_bytes = std::fs::metadata(path)
        .ok()
        .and_then(|metadata| i64::try_from(metadata.len()).ok())
        .unwrap_or(0);
    Ok((digest, size_bytes))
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
