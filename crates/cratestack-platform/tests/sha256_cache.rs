//! SHA-256 mtime 缓存集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。数据库不可用时测试直接跳过并打印提示。

use std::path::{Path, PathBuf};

use chrono::DateTime;
use cratestack_config::LocalScanConfig;
use cratestack_infra::entity::sha256_mtime_cache::{self, Entity as Sha256CacheEntity};
use cratestack_platform::sha256_cache::{CACHE_TTL_MS, Sha256MtimeCache, parallelism_for};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
};

const TEST_NOW_MS: i64 = 1_700_000_000_000;

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn prepare() -> Option<(DatabaseConnection, PathBuf)> {
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let database = match cratestack_infra::testing::connect_test_database(
        "cratestack_sha256_it",
        seq,
        5,
    )
    .await
    {
        Ok(database) => database,
        Err(error) => {
            return cratestack_infra::testing::skip(format!(
                "跳过 SHA-256 缓存测试：数据库准备失败（{error}）"
            ));
        }
    };
    let root =
        std::env::temp_dir().join(format!("cratestack-sha256-it-{}-{seq}", std::process::id()));
    if std::fs::create_dir_all(&root).is_err() {
        return cratestack_infra::testing::skip("跳过 SHA-256 缓存测试：创建临时目录失败");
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
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone());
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
    assert_eq!(cached.file_path, "crate-1.0.0.crate");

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
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone());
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
    let service = Sha256MtimeCache::new(_database.clone(), &config).with_storage_root(root.clone());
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
async fn index_file_digests_preserves_paths_sizes_and_duplicate_contents() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone());
    let first = root.join("first.crate");
    let second = root.join("second.crate");
    let duplicate = root.join("duplicate.crate");
    write_file(&first, b"same-content");
    write_file(&second, b"other");
    write_file(&duplicate, b"same-content");
    let files = vec![first.clone(), second.clone(), duplicate.clone()];

    let entries = service
        .index_file_digests(&files, false)
        .await
        .expect("批量摘要");

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].path, first);
    assert_eq!(entries[1].path, second);
    assert_eq!(entries[2].path, duplicate);
    assert_eq!(entries[0].size_bytes, 12);
    assert_eq!(entries[1].size_bytes, 5);
    assert_eq!(entries[0].sha256, entries[2].sha256);
    assert_ne!(entries[0].sha256, entries[1].sha256);
}

#[tokio::test]
async fn cleanup_expired_removes_old_rows() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let clock = cratestack_common::time::Clock::new(|| {
        DateTime::from_timestamp_millis(TEST_NOW_MS).expect("固定毫秒时间戳必须可转换")
    });
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone())
        .with_clock(clock);
    let now = TEST_NOW_MS;
    let fresh = root.join("fresh.crate");
    write_file(&fresh, b"fresh");
    // 先写入并命中内存缓存，后续用来验证清理只失效过期键。
    let fresh_digest = service.sha256(&fresh, true).await.expect("写入新记录");
    let fresh_row = Sha256CacheEntity::find()
        .filter(sha256_mtime_cache::Column::FilePath.eq("fresh.crate"))
        .one(&database)
        .await
        .expect("查询新记录")
        .expect("新记录应存在");
    // 篡改数据库摘要但保持 mtime/size 不变：若内存未被清理就会继续返回旧摘要。
    let mut tampered: sha256_mtime_cache::ActiveModel = fresh_row.into();
    tampered.sha256 = Set("c".repeat(64));
    tampered.update(&database).await.expect("篡改数据库摘要");
    sha256_mtime_cache::ActiveModel {
        file_path: Set("stale.crate".to_owned()),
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
    assert_eq!(rows[0].file_path, "fresh.crate");
    assert_eq!(rows[0].sha256, "c".repeat(64));
    let still_cached = service.sha256(&fresh, false).await.expect("再次读取摘要");
    assert_eq!(
        still_cached, fresh_digest,
        "清理过期键不应失效未过期内存缓存"
    );
}

#[tokio::test]
async fn sha256_cache_skips_files_outside_storage_root() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let outside = std::env::temp_dir().join(format!(
        "cratestack-sha256-outside-{}-{}.crate",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default()
    ));
    write_file(&outside, b"outside-root");
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root);

    let digest = service
        .sha256(&outside, true)
        .await
        .expect("越界文件仍应计算摘要");
    assert_eq!(digest.len(), 64);
    assert_eq!(cache_rows(&all_rows(&database).await), 0);
    let _ = std::fs::remove_file(&outside);
}

#[tokio::test]
async fn cache_hit_refreshes_last_accessed_at_and_survives_cleanup() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let file = root.join("active.crate");
    write_file(&file, b"active");
    let seed = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone());
    let digest = seed.sha256(&file, true).await.expect("写入缓存");
    let row = Sha256CacheEntity::find()
        .filter(sha256_mtime_cache::Column::FilePath.eq("active.crate"))
        .one(&database)
        .await
        .expect("查询缓存")
        .expect("缓存行应存在");
    let mut stale: sha256_mtime_cache::ActiveModel = row.into();
    stale.last_accessed_at = Set(TEST_NOW_MS - CACHE_TTL_MS + 1);
    stale.update(&database).await.expect("回拨访问时间");

    let clock = cratestack_common::time::Clock::new(|| {
        DateTime::from_timestamp_millis(TEST_NOW_MS).expect("固定毫秒时间戳必须可转换")
    });
    let service = Sha256MtimeCache::new(database.clone(), &LocalScanConfig::default())
        .with_storage_root(root.clone())
        .with_clock(clock);
    let hit = service.sha256(&file, true).await.expect("缓存命中");
    assert_eq!(hit, digest);
    let rows = all_rows(&database).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].last_accessed_at, TEST_NOW_MS);

    let removed = service.cleanup_expired().await.expect("清理过期缓存");
    assert_eq!(removed, 0, "活跃命中应刷新访问时间，不能按 30 天过期清理");
    assert_eq!(cache_rows(&all_rows(&database).await), 1);
}

#[tokio::test]
async fn index_files_by_sha256_batches_cache_writes_and_refreshes_access() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let config = LocalScanConfig {
        sha256_parallelism: 4,
        ..Default::default()
    };
    let service = Sha256MtimeCache::new(database.clone(), &config).with_storage_root(root.clone());
    let mut files = Vec::new();
    for index in 0..12 {
        let file = root.join(format!("batch-{index}.crate"));
        write_file(&file, format!("batch-content-{index}").as_bytes());
        files.push(file);
    }
    let first = service
        .index_files_by_sha256(&files, true)
        .await
        .expect("批量写入缓存");
    assert_eq!(first.len(), 12);
    assert_eq!(cache_rows(&all_rows(&database).await), 12);

    // 回拨全部访问时间，并篡改 batch-0 的摘要但保持 mtime/size 不变。
    let old_access = TEST_NOW_MS - 2 * 60 * 60 * 1000;
    for row in all_rows(&database).await {
        let mut active: sha256_mtime_cache::ActiveModel = row.into();
        active.last_accessed_at = Set(old_access);
        active.update(&database).await.expect("回拨访问时间");
    }
    let row = Sha256CacheEntity::find()
        .filter(sha256_mtime_cache::Column::FilePath.eq("batch-0.crate"))
        .one(&database)
        .await
        .expect("查询缓存")
        .expect("batch-0 缓存行");
    let mut tampered: sha256_mtime_cache::ActiveModel = row.into();
    tampered.sha256 = Set("d".repeat(64));
    tampered.last_accessed_at = Set(old_access);
    tampered.update(&database).await.expect("篡改 batch-0 摘要");

    let clock = cratestack_common::time::Clock::new(|| {
        DateTime::from_timestamp_millis(TEST_NOW_MS).expect("固定毫秒时间戳必须可转换")
    });
    let fresh = Sha256MtimeCache::new(database.clone(), &config)
        .with_storage_root(root.clone())
        .with_clock(clock);
    let reused = fresh
        .index_files_by_sha256(&files, false)
        .await
        .expect("批量命中数据库缓存");
    assert_eq!(reused.len(), 12);
    assert_eq!(
        reused.get(&"d".repeat(64)),
        Some(&files[0]),
        "内存为空时应复用数据库缓存摘要"
    );
    let rows = all_rows(&database).await;
    assert_eq!(rows.len(), 12, "dry-run 命中不应写入新缓存行");
    assert!(
        rows.iter().all(|row| row.last_accessed_at == TEST_NOW_MS),
        "批量命中应按批刷新全部访问时间"
    );
    let tampered_row = rows
        .iter()
        .find(|row| row.file_path == "batch-0.crate")
        .expect("batch-0 缓存行");
    assert_eq!(
        tampered_row.sha256,
        "d".repeat(64),
        "dry-run 不应覆盖缓存中的摘要"
    );
}

#[tokio::test]
async fn index_files_by_sha256_dry_run_does_not_write_cache() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let config = LocalScanConfig {
        sha256_parallelism: 4,
        ..Default::default()
    };
    let service = Sha256MtimeCache::new(database.clone(), &config).with_storage_root(root.clone());
    let mut files = Vec::new();
    for index in 0..12 {
        let file = root.join(format!("dry-batch-{index}.crate"));
        write_file(&file, format!("dry-content-{index}").as_bytes());
        files.push(file);
    }
    let index = service
        .index_files_by_sha256(&files, false)
        .await
        .expect("批量预检索引");
    assert_eq!(index.len(), 12);
    assert_eq!(cache_rows(&all_rows(&database).await), 0);

    service
        .index_files_by_sha256(&files, true)
        .await
        .expect("批量正式索引");
    assert_eq!(cache_rows(&all_rows(&database).await), 12);
}

#[tokio::test]
async fn index_files_by_sha256_deduplicates_cache_rows_for_repeated_paths() {
    let Some((database, root)) = prepare().await else {
        return;
    };
    let config = LocalScanConfig {
        sha256_parallelism: 4,
        ..Default::default()
    };
    let service = Sha256MtimeCache::new(database.clone(), &config).with_storage_root(root.clone());
    let mut files = Vec::new();
    for index in 0..10 {
        let file = root.join(format!("repeat-{index}.crate"));
        write_file(&file, format!("repeat-content-{index}").as_bytes());
        files.push(file);
    }
    files.push(files[0].clone());
    files.push(files[1].clone());
    let index = service
        .index_files_by_sha256(&files, true)
        .await
        .expect("重复路径批量索引");
    assert_eq!(index.len(), 10);
    assert_eq!(
        cache_rows(&all_rows(&database).await),
        10,
        "重复路径不能产生重复缓存行或 upsert 冲突"
    );
}

#[test]
fn local() {
    assert_eq!(parallelism_for(-1, 8), 7);
    assert_eq!(parallelism_for(-1, 1), 1);
    assert_eq!(parallelism_for(0, 8), 1);
    assert_eq!(parallelism_for(4, 8), 4);
    assert_eq!(parallelism_for(64, 8), 32);
}
