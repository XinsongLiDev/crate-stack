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

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set};

use rsp_common::AppError;
use rsp_common::error::ErrorCode;
use rsp_config::LocalScanConfig;
use rsp_infra::entity::sha256_mtime_cache::{self, Column, Entity as Sha256CacheEntity};

/// 进程内副本上限。
pub const MEMORY_CACHE_CAPACITY: usize = 100_000;
/// 摘要计算的读缓冲大小（1 MiB）。
const DIGEST_BUFFER_SIZE: usize = 1024 * 1024;
/// 并行度上限。
const MAX_PARALLELISM: usize = 32;
/// 低于该文件数量时不做并行，避免调度开销盖过收益。
const PARALLEL_MIN_FILES: usize = 10;
/// 缓存记录保留时长：30 天。
pub const CACHE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// 缓存清理默认周期：24 小时。
pub const CACHE_CLEANUP_DELAY_MS: i64 = 24 * 60 * 60 * 1000;

/// 进程级内存副本：与 单例服务的 Caffeine 缓存等价，多个服务实例共享同一份。
static GLOBAL_MEMORY: OnceLock<Arc<Mutex<MemoryCache>>> = OnceLock::new();

fn global_memory() -> Arc<Mutex<MemoryCache>> {
    Arc::clone(GLOBAL_MEMORY.get_or_init(|| Arc::new(Mutex::new(MemoryCache::default()))))
}

/// 进程内缓存条目。
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedDigest {
    mtime: i64,
    size_bytes: i64,
    sha256: String,
}

/// 进程内缓存：哈希表 + 访问顺序队列（队尾最新，队首最久未使用）。
#[derive(Debug, Default)]
struct MemoryCache {
    entries: HashMap<String, CachedDigest>,
    order: VecDeque<String>,
}

impl MemoryCache {
    /// 读取命中时把条目移到队尾，使其不再成为最早被淘汰的候选。
    fn get(&mut self, key: &str) -> Option<CachedDigest> {
        let value = self.entries.get(key)?.clone();
        self.touch(key);
        Some(value)
    }

    fn put(&mut self, key: String, value: CachedDigest) {
        if self.entries.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        } else {
            self.touch(&key);
        }
        while self.order.len() > MEMORY_CACHE_CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// 把已存在的键移到访问队列尾部。
    fn touch(&mut self, key: &str) {
        if let Some(position) = self.order.iter().position(|item| item == key) {
            self.order.remove(position);
        }
        self.order.push_back(key.to_owned());
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// SHA-256 计算与 mtime 缓存服务。
#[derive(Clone)]
pub struct Sha256MtimeCache {
    db: DatabaseConnection,
    enabled: bool,
    /// 配置值原样保存：`-1` 表示按 CPU 核数自动推导。
    parallelism: i64,
    memory: Arc<Mutex<MemoryCache>>,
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
            memory: global_memory(),
        }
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
        self.lock_memory().len()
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
        let cutoff = now_millis() - CACHE_TTL_MS;
        let outcome = Sha256CacheEntity::delete_many()
            .filter(Column::LastAccessedAt.lt(cutoff))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        self.lock_memory().clear();
        Ok(outcome.rows_affected)
    }

    /// 尝试从缓存读取摘要。
    async fn try_read_mtime_cache(&self, path: &Path) -> Result<Option<String>, AppError> {
        let Some((mtime, size_bytes)) = file_signature_async(path).await? else {
            return Ok(None);
        };
        let key = path_key(path);
        if let Some(cached) = self.lock_memory().get(&key)
            && cached.mtime == mtime
            && cached.size_bytes == size_bytes
        {
            return Ok(Some(cached.sha256));
        }
        // 缓存读取属于尽力而为：数据库锁冲突或不可用时放弃缓存命中，不影响摘要计算。
        let row = match Sha256CacheEntity::find()
            .filter(Column::FilePath.eq(key.as_str()))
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
        };
        let matched = cached.mtime == mtime && cached.size_bytes == size_bytes;
        let sha256 = cached.sha256.clone();
        self.memory_put(key, cached);
        if matched { Ok(Some(sha256)) } else { Ok(None) }
    }

    /// 写入或更新 mtime 缓存。
    async fn update_mtime_cache(&self, path: &Path, sha256: &str) -> Result<(), AppError> {
        let Some((mtime, size_bytes)) = file_signature_async(path).await? else {
            return Ok(());
        };
        let key = path_key(path);
        let now = now_millis();
        // 单条 upsert 避免先查后插在并发（以及 SQLite 单写者）下的唯一键冲突与锁等待。
        let active = sha256_mtime_cache::ActiveModel {
            file_path: Set(key.clone()),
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
            key,
            CachedDigest {
                mtime,
                size_bytes,
                sha256: sha256.to_owned(),
            },
        );
        Ok(())
    }

    fn memory_put(&self, key: String, value: CachedDigest) {
        self.lock_memory().put(key, value);
    }

    fn lock_memory(&self) -> std::sync::MutexGuard<'_, MemoryCache> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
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

/// 缓存键：路径字符串（`path.toString()` ）。
fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_string()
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

/// 同步计算摘要（1 MiB 缓冲）。
fn digest_of(path: &Path) -> Result<String, AppError> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; DIGEST_BUFFER_SIZE];
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 当前毫秒时间戳。
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| i64::try_from(value.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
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
        let mut cache = MemoryCache::default();
        for index in 0..MEMORY_CACHE_CAPACITY + 1 {
            cache.put(
                format!("key-{index}"),
                CachedDigest {
                    mtime: index as i64,
                    size_bytes: 1,
                    sha256: format!("{index:064x}"),
                },
            );
        }
        assert_eq!(cache.len(), MEMORY_CACHE_CAPACITY);
        assert!(cache.get("key-0").is_none());
        assert!(cache.get(&format!("key-{MEMORY_CACHE_CAPACITY}")).is_some());
    }

    #[test]
    fn memory_cache_keeps_recently_accessed_entry() {
        let mut cache = MemoryCache::default();
        for index in 0..MEMORY_CACHE_CAPACITY {
            cache.put(
                format!("key-{index}"),
                CachedDigest {
                    mtime: index as i64,
                    size_bytes: 1,
                    sha256: format!("{index:064x}"),
                },
            );
        }
        // 访问最老的条目，使其变为最近使用；此时最久未使用的是 key-1。
        assert!(cache.get("key-0").is_some());
        cache.put(
            format!("key-{MEMORY_CACHE_CAPACITY}"),
            CachedDigest {
                mtime: MEMORY_CACHE_CAPACITY as i64,
                size_bytes: 1,
                sha256: format!("{:064x}", MEMORY_CACHE_CAPACITY),
            },
        );
        assert_eq!(cache.len(), MEMORY_CACHE_CAPACITY);
        assert!(cache.get("key-1").is_none(), "最久未使用的 key-1 应被淘汰");
        assert!(
            cache.get("key-0").is_some(),
            "访问过的 key-0 不应先于 key-1 被淘汰"
        );
    }
}
