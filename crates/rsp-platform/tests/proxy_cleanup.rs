//! 代理缓存治理集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use std::path::Path;
use std::sync::Arc;

use rsp_infra::entity::{artifact, proxy_cache_entry};
use rsp_infra::{LocalStorage, StoredObject};
use rsp_platform::proxy::{
    ActiveCachePaths, CARGO_PROXY_CACHE_ROOT, ProxyCacheCleanupService, RUSTUP_DIST_CACHE_ROOT,
    RUSTUP_UPDATE_BOOTSTRAP_ROOT, RUSTUP_UPDATE_CACHE_ROOT, TMP_ROOT,
};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
    Set,
};

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

async fn prepare() -> Option<(DatabaseConnection, LocalStorage)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过代理缓存清理测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_proxy_cleanup_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过代理缓存清理测试：准备 schema 失败");
        return None;
    }
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(5)
        .min_connections(1)
        .sqlx_logging(false)
        .set_schema_search_path(schema);
    let database = match Database::connect(options).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过代理缓存清理测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过代理缓存清理测试：迁移失败");
        return None;
    }
    let root =
        std::env::temp_dir().join(format!("rsp-proxy-cleanup-it-{}-{seq}", std::process::id()));
    if std::fs::create_dir_all(&root).is_err() {
        eprintln!("跳过代理缓存清理测试：创建存储根失败");
        return None;
    }
    Some((database, LocalStorage::new(&root, false)))
}

fn write_file(storage: &LocalStorage, relative: &str, content: &[u8]) -> StoredObject {
    let mut cursor = std::io::Cursor::new(content.to_vec());
    storage
        .save(Path::new(relative), &mut cursor)
        .expect("写入缓存文件失败")
}

fn set_modified(storage: &LocalStorage, relative: &str, millis: i64) {
    let path = storage.resolve(Path::new(relative)).expect("解析路径失败");
    let target = std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis as u64);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("打开文件失败");
    file.set_modified(target).expect("设置修改时间失败");
}

async fn seed_entry(
    database: &DatabaseConnection,
    storage: &LocalStorage,
    namespace: i32,
    cache_key: &str,
    relative: &str,
    last_access_at: i64,
) -> i64 {
    let stored = write_file(storage, relative, cache_key.as_bytes());
    set_modified(storage, relative, last_access_at);
    let now = chrono::Utc::now().timestamp_millis();
    let model = proxy_cache_entry::ActiveModel {
        namespace: Set(namespace),
        repository_code: Set("hosted".to_owned()),
        cache_key: Set(cache_key.to_owned()),
        storage_path: Set(relative.to_owned()),
        size_bytes: Set(stored.size as i64),
        sha256: Set(stored.sha256),
        state: Set(1),
        verified: Set(true),
        domain_registered: Set(false),
        file_modified_at: Set(last_access_at),
        fetched_at: Set(last_access_at),
        last_validated_at: Set(last_access_at),
        last_access_at: Set(last_access_at),
        expires_at: Set(last_access_at),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    model.insert(database).await.expect("插入缓存条目失败").id
}

fn config() -> rsp_config::ProxyCacheConfig {
    rsp_config::ProxyCacheConfig {
        orphan_retention_ms: 3_600_000,
        tmp_retention_ms: 3_600_000,
        max_total_bytes: 0,
        ..Default::default()
    }
}

fn service(
    database: DatabaseConnection,
    storage: LocalStorage,
    config: rsp_config::ProxyCacheConfig,
    active: Arc<ActiveCachePaths>,
) -> ProxyCacheCleanupService {
    ProxyCacheCleanupService::new(database, storage, config, active)
}

async fn count_entries(database: &DatabaseConnection) -> usize {
    proxy_cache_entry::Entity::find()
        .all(database)
        .await
        .expect("查询缓存条目失败")
        .len()
}

#[tokio::test]
async fn expired_entry_is_removed_with_file() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let relative = "cargo/proxy-cache/hosted/demo/1.0.0/demo-1.0.0.crate";
    seed_entry(
        &database,
        &storage,
        3,
        "demo/1.0.0",
        relative,
        now - 7_200_000,
    )
    .await;
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.expired_entries, 1);
    assert_eq!(count_entries(&database).await, 0);
    assert!(!storage.exists(Path::new(relative)).expect("检查文件失败"));
}

#[tokio::test]
async fn referenced_entry_is_kept() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let relative = "cargo/proxy-cache/hosted/used/1.0.0/used-1.0.0.crate";
    seed_entry(
        &database,
        &storage,
        3,
        "used/1.0.0",
        relative,
        now - 7_200_000,
    )
    .await;
    let stored = write_file(&storage, relative, b"used");
    artifact::ActiveModel {
        kind: Set(1),
        source: Set(3),
        file_name: Set("used-1.0.0.crate".to_owned()),
        storage_path: Set(relative.to_owned()),
        size_bytes: Set(stored.size as i64),
        sha256: Set(stored.sha256),
        created_at: Set(chrono::Utc::now().fixed_offset()),
        updated_at: Set(chrono::Utc::now().fixed_offset()),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入制品失败");
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.expired_entries, 0);
    assert_eq!(count_entries(&database).await, 1);
    assert!(storage.exists(Path::new(relative)).expect("检查文件失败"));
}

#[tokio::test]
async fn quota_evicts_oldest_entries() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let older = "cargo/proxy-cache/hosted/old/1.0.0/old-1.0.0.crate";
    let newer = "cargo/proxy-cache/hosted/new/1.0.0/new-1.0.0.crate";
    seed_entry(&database, &storage, 3, "old/1.0.0", older, now - 1_000).await;
    seed_entry(&database, &storage, 3, "new/1.0.0", newer, now).await;
    // 两条各 9 字节，合计 18；上限 12、目标 90% = 10，淘汰最旧一条后 9 <= 10 即停止。
    let quota = rsp_config::ProxyCacheConfig {
        max_total_bytes: 12,
        eviction_target_percent: 90,
        ..config()
    };
    let cleanup = service(
        database.clone(),
        storage.clone(),
        quota,
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.capacity_entries, 1);
    assert!(!storage.exists(Path::new(older)).expect("检查文件失败"));
    assert!(storage.exists(Path::new(newer)).expect("检查文件失败"));
}

#[tokio::test]
async fn orphan_files_are_collected_but_bootstrap_is_protected() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let old = now - 7_200_000;
    let orphan = format!("{CARGO_PROXY_CACHE_ROOT}/hosted/ghost/1.0.0/ghost-1.0.0.crate");
    write_file(&storage, &orphan, b"ghost");
    set_modified(&storage, &orphan, old);
    let bootstrap = format!("{RUSTUP_UPDATE_BOOTSTRAP_ROOT}/x86_64-unknown-linux-gnu/rustup-init");
    write_file(&storage, &bootstrap, b"init");
    set_modified(&storage, &bootstrap, old);
    let derived =
        format!("{RUSTUP_DIST_CACHE_ROOT}/client-manifests/2024-06-13/channel-rust-stable.toml");
    write_file(&storage, &derived, b"[channel]");
    set_modified(&storage, &derived, old);
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.orphan_files, 1);
    assert!(!storage.exists(Path::new(&orphan)).expect("检查文件失败"));
    assert!(storage.exists(Path::new(&bootstrap)).expect("检查文件失败"));
    assert!(storage.exists(Path::new(&derived)).expect("检查文件失败"));
}

#[tokio::test]
async fn active_download_is_not_deleted() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let relative = format!("{CARGO_PROXY_CACHE_ROOT}/hosted/live/1.0.0/live-1.0.0.crate");
    seed_entry(
        &database,
        &storage,
        3,
        "live/1.0.0",
        &relative,
        now - 7_200_000,
    )
    .await;
    let active = Arc::new(ActiveCachePaths::new());
    let guard = active.insert(&relative);
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::clone(&active),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.expired_entries, 0);
    assert!(storage.exists(Path::new(&relative)).expect("检查文件失败"));
    drop(guard);
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::clone(&active),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.expired_entries, 1);
}

#[tokio::test]
async fn temporary_upload_files_are_removed() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let temp = format!("{TMP_ROOT}/upload-1234.tmp");
    write_file(&storage, &temp, b"partial");
    set_modified(&storage, &temp, now - 7_200_000);
    let keep = format!("{TMP_ROOT}/keep-1234.tmp");
    write_file(&storage, &keep, b"keep");
    set_modified(&storage, &keep, now - 7_200_000);
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.temporary_files, 1);
    assert!(!storage.exists(Path::new(&temp)).expect("检查文件失败"));
    assert!(storage.exists(Path::new(&keep)).expect("检查文件失败"));
}

#[tokio::test]
async fn rustup_update_cache_entries_are_eligible_for_expiry() {
    let Some((database, storage)) = prepare().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let relative = format!("{RUSTUP_UPDATE_CACHE_ROOT}/release-stable.toml");
    seed_entry(
        &database,
        &storage,
        5,
        "release-stable.toml",
        &relative,
        now - 7_200_000,
    )
    .await;
    let cleanup = service(
        database.clone(),
        storage.clone(),
        config(),
        Arc::new(ActiveCachePaths::new()),
    );
    let report = cleanup.cleanup().await.expect("清理应成功");
    assert_eq!(report.expired_entries, 1);
    assert!(!storage.exists(Path::new(&relative)).expect("检查文件失败"));
}
