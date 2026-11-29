//! SHA-256 mtime 缓存集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use std::path::{Path, PathBuf};

use rsp_config::LocalScanConfig;
use rsp_infra::entity::sha256_mtime_cache::{self, Entity as Sha256CacheEntity};
use rsp_platform::sha256_cache::{CACHE_TTL_MS, Sha256MtimeCache, parallelism_for};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
    QueryOrder, Set,
};

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

async fn prepare() -> Option<(DatabaseConnection, PathBuf)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过 SHA-256 缓存测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_sha256_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过 SHA-256 缓存测试：准备 schema 失败");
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
            eprintln!("跳过 SHA-256 缓存测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过 SHA-256 缓存测试：迁移失败");
        return None;
    }
    let root = std::env::temp_dir().join(format!("rsp-sha256-it-{}-{seq}", std::process::id()));
    if std::fs::create_dir_all(&root).is_err() {
        eprintln!("跳过 SHA-256 缓存测试：创建临时目录失败");
        return None;
    }
    Some((database, root))
}

fn write_file(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, content).expect("写入测试文件");
}

fn cache_rows(rows: &[sha256_mtime_cache::Model]) -> usize {
    rows.len()
}

async fn all_rows(database: &DatabaseConnection) -> Vec<sha256_mtime_cache::Model> {
    Sha256CacheEntity::find()
        .order_by_asc(sha256_mtime_cache::Column::Id)
        .all(database)
        .await
        .expect("查询缓存表")
}

#[tokio::test]
async fn sha256_hits_cache_and_recomputes_after_change() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default());
    let file = root.join("crate-1.0.0.crate");
    write_file(&file, b"hello world");

    let first = service.sha256(&file, true).await.expect("首次计算摘要");
    assert_eq!(
        first,
        "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
    );
    let rows = all_rows(&database).await;
    assert_eq!(cache_rows(&rows), 1);
    let cached = rows.first().expect("缓存行");
    assert_eq!(cached.sha256, first);
    assert_eq!(cached.size_bytes, 11);

    // 文件未变：命中缓存，不新增记录。
    let second = service.sha256(&file, true).await.expect("命中缓存");
    assert_eq!(second, first);
    assert_eq!(cache_rows(&all_rows(&database).await), 1);

    // 修改内容后 mtime/size 变化：重新计算并更新同一行。
    write_file(&file, b"hello rust world!!");
    let third = service.sha256(&file, true).await.expect("重新计算摘要");
    assert_ne!(third, first);
    let rows = all_rows(&database).await;
    assert_eq!(cache_rows(&rows), 1);
    assert_eq!(rows[0].sha256, third);
    assert_eq!(rows[0].size_bytes, 18);
}

#[tokio::test]
async fn sha256_dry_run_does_not_write_cache() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default());
    let file = root.join("dry-run.crate");
    write_file(&file, b"dry-run");

    let digest = service.sha256(&file, false).await.expect("预检摘要");
    assert_eq!(digest.len(), 64);
    assert_eq!(cache_rows(&all_rows(&database).await), 0);
}

#[tokio::test]
async fn index_files_by_sha256_keeps_first_for_duplicates() {
    let Some((_database, root)) = prepare().await else {
        return;
    };
    let config = LocalScanConfig {
        sha256_parallelism: 4,
        ..Default::default()
    };
    let service = Sha256MtimeCache::new(_database.clone(), &config);
    let mut files = Vec::new();
    // 12 个文件触发并行分支，其中前两个内容相同。
    for index in 0..12 {
        let name = format!("file-{index}.crate");
        let file = root.join(&name);
        let content = if index < 2 {
            "duplicate".to_owned()
        } else {
            format!("unique-{index}")
        };
        write_file(&file, content.as_bytes());
        files.push(file);
    }
    let index = service
        .index_files_by_sha256(&files, true)
        .await
        .expect("并行索引");
    assert_eq!(index.len(), 11);

    let duplicate_digest = service
        .sha256(&files[0], false)
        .await
        .expect("重复文件摘要");
    assert_eq!(index.get(&duplicate_digest), Some(&files[0]));
    let second_digest = service
        .sha256(&files[1], false)
        .await
        .expect("重复文件摘要");
    assert_eq!(second_digest, duplicate_digest);
}

#[tokio::test]
async fn cleanup_expired_removes_old_rows() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default());
    let now = chrono::Utc::now().timestamp_millis();
    let fresh = root.join("fresh.crate");
    write_file(&fresh, b"fresh");
    sha256_mtime_cache::ActiveModel {
        file_path: Set(fresh.to_string_lossy().to_string()),
        mtime: Set(1),
        size_bytes: Set(5),
        sha256: Set("a".repeat(64)),
        last_accessed_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入新记录");
    sha256_mtime_cache::ActiveModel {
        file_path: Set(root.join("stale.crate").to_string_lossy().to_string()),
        mtime: Set(1),
        size_bytes: Set(5),
        sha256: Set("b".repeat(64)),
        last_accessed_at: Set(now - CACHE_TTL_MS - 1),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入过期记录");

    let removed = service.cleanup_expired().await.expect("清理缓存");
    assert_eq!(removed, 1);
    let rows = all_rows(&database).await;
    assert_eq!(cache_rows(&rows), 1);
    assert!(rows[0].file_path.ends_with("fresh.crate"));
}

#[test]
fn parallelism_resolution_matches_java() {
    assert_eq!(parallelism_for(-1, 8), 7);
    assert_eq!(parallelism_for(-1, 1), 1);
    assert_eq!(parallelism_for(0, 8), 1);
    assert_eq!(parallelism_for(4, 8), 4);
    assert_eq!(parallelism_for(64, 8), 32);
}
