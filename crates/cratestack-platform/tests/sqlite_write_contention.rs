//! SQLite 单写者下的并发写回归测试。
//!
//! 覆盖两类曾经在 SQLite 上触发 `database is locked` 的路径：
//! - `Sha256MtimeCache` 写缓存时与长写事务并发：缓存写入失败必须降级为告警而非返回错误；
//! - `WebhookService::dispatch_pending` 抢占投递记录时，SQLite 必须走 BEGIN IMMEDIATE 排队等待写锁。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cratestack_common::AppError;
use cratestack_config::{Config, LocalScanConfig};
use cratestack_infra::transaction_write;
use cratestack_platform::WebhookService;
use cratestack_platform::sha256_cache::Sha256MtimeCache;
use sea_orm::EntityTrait;

static FILE_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_paths() -> (PathBuf, PathBuf) {
    let seq = FILE_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "cratestack-sqlite-contention-{}",
        std::process::id()
    ));
    (
        dir.join(format!("cratestack-{seq}.db")),
        dir.join(format!("storage-{seq}")),
    )
}

async fn prepare(acquire_timeout_ms: u64) -> (Config, sea_orm::DatabaseConnection, PathBuf) {
    let (database_path, storage_root) = temp_paths();
    let mut config = Config::default();
    config.database.url = format!("sqlite://{}", database_path.display());
    config.database.max_connections = 4;
    config.database.acquire_timeout_ms = acquire_timeout_ms;
    config.storage.root = storage_root.clone();
    let database = cratestack_infra::connect(&config)
        .await
        .expect("SQLite 连接必须成功");
    cratestack_infra::run_migrations(&database)
        .await
        .expect("SQLite 迁移必须成功");
    (config, database, storage_root)
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, content).expect("写入测试文件");
}

/// 并发写缓存：16 个任务同时计算同一文件的摘要并写 mtime 缓存，必须全部成功且只落一行。
#[tokio::test]
async fn sha256_cache_concurrent_writes_do_not_fail_on_sqlite() {
    let (_config, database, root) = prepare(3_000).await;
    let service = Arc::new(
        Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
            .with_storage_root(root.clone()),
    );
    let file = root.join(format!("cache-{}.crate", std::process::id()));
    write_file(&file, b"concurrent-sha");

    let mut handles = Vec::new();
    for _ in 0..16 {
        let service = Arc::clone(&service);
        let file = file.clone();
        handles.push(tokio::spawn(
            async move { service.sha256(&file, true).await },
        ));
    }
    for handle in handles {
        let digest = handle
            .await
            .expect("任务不得 panic")
            .expect("写缓存不得失败");
        assert_eq!(digest.len(), 64);
    }

    let rows = cratestack_infra::entity::sha256_mtime_cache::Entity::find()
        .all(&database)
        .await
        .expect("查询缓存表失败");
    assert_eq!(rows.len(), 1, "并发写同一路径只能保留一行");
    assert_eq!(
        rows[0].file_path,
        format!("cache-{}.crate", std::process::id())
    );
    let _ = std::fs::remove_file(&file);
}

/// 长写事务持锁超过 busy_timeout 时，摘要缓存写入失败必须降级返回摘要（告警后跳过写缓存）。
#[tokio::test]
async fn sha256_cache_write_degrades_when_sqlite_is_locked() {
    // busy_timeout 设为 100ms，便于让写缓存确定性地撞上锁等待超时。
    let (_config, database, root) = prepare(100).await;
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone());
    let file = root.join(format!("degrade-{}.crate", std::process::id()));
    write_file(&file, b"locked-sha");

    let locked_db = database.clone();
    let holder = tokio::spawn(async move {
        transaction_write(&locked_db, move |txn| {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                let _ = txn;
                Ok::<(), AppError>(())
            })
        })
        .await
        .expect("持锁事务不得失败");
    });
    tokio::time::sleep(Duration::from_millis(80)).await;

    let started = std::time::Instant::now();
    let digest = service
        .sha256(&file, true)
        .await
        .expect("缓存写入失败不得影响摘要返回");
    assert_eq!(digest.len(), 64);
    assert!(
        started.elapsed() < Duration::from_millis(350),
        "写缓存应在 busy_timeout 后放弃，而不是等待长事务结束"
    );

    holder.await.expect("持锁事务任务不得 panic");
    let _ = std::fs::remove_file(&file);
}

/// 长写事务持锁期间 webhook 抢占必须排队等待（BEGIN IMMEDIATE + busy_timeout），不得报 database is locked。
#[tokio::test]
async fn webhook_claim_waits_for_sqlite_write_lock() {
    let (_config, database, _root) = prepare(3_000).await;
    let service = WebhookService::new(database.clone());

    let locked_db = database.clone();
    let holder = tokio::spawn(async move {
        transaction_write(&locked_db, move |txn| {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let _ = txn;
                Ok::<(), AppError>(())
            })
        })
        .await
        .expect("持锁事务不得失败");
    });
    tokio::time::sleep(Duration::from_millis(60)).await;

    let started = std::time::Instant::now();
    let delivered = service.dispatch_pending().await.expect("抢占不得失败");
    assert_eq!(delivered, 0, "没有可投递记录");
    assert!(
        started.elapsed() >= Duration::from_millis(100),
        "抢占应等待写锁释放后再执行"
    );

    holder.await.expect("持锁事务任务不得 panic");
}
