//! 代理缓存元数据写入回归测试。
//!
//! `ProxyCacheMetadataService::record_ready` 必须把所有 NOT NULL 列写全；此前
//! `identity()` 依赖 `..Default::default()`，导致 PostgreSQL/SQLite 都因
//! `domain_registered` 等列缺失而拒绝插入，代理文件虽落盘但缓存元数据始终为空。
//! 本测试用 SQLite 覆盖首次插入与重复写入（唯一键冲突后更新）两条路径。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{TimeZone, Utc};
use cratestack_common::ErrorCode;
use cratestack_common::time::Clock;
use cratestack_config::Config;
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_platform::proxy::{
    ProxyCacheMetadataService, ProxyCacheNamespace, ProxyCacheRequest, UpstreamMetadata,
};
use sea_orm::{ConnectionTrait, EntityTrait};

static FILE_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_paths() -> (PathBuf, PathBuf) {
    let seq = FILE_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "cratestack-proxy-cache-meta-{}-{seq}",
        std::process::id()
    ));
    (dir.join("cratestack.db"), dir.join("storage"))
}

async fn prepare() -> (Config, sea_orm::DatabaseConnection, PathBuf) {
    let (database_path, storage_root) = temp_paths();
    let mut config = Config::default();
    config.database.url = format!("sqlite://{}", database_path.display());
    config.database.max_connections = 4;
    config.storage.root = storage_root.clone();
    let database = cratestack_infra::connect(&config)
        .await
        .expect("SQLite 连接必须成功");
    cratestack_infra::run_migrations(&database)
        .await
        .expect("SQLite 迁移必须成功");
    (config, database, storage_root)
}

fn request() -> ProxyCacheRequest {
    ProxyCacheRequest::new(
        ProxyCacheNamespace::CargoCrate,
        "hosted",
        Path::new("cargo")
            .join("proxy-cache")
            .join("hosted")
            .join("crates"),
        Path::new("de/mo/demo/1.0.0/download"),
        Some("application/gzip"),
    )
    .expect("构造缓存请求失败")
}

/// `record_ready` 必须写出可查询的元数据行，且 NOT NULL 列语义正确。
#[tokio::test]
async fn record_ready_persists_cache_metadata_on_sqlite() {
    let (config, database, root) = prepare().await;
    let storage = LocalStorage::new(&root, false);
    let now_ms = 1_700_000_000_000_i64;
    let clock = Clock::new(move || {
        Utc.timestamp_millis_opt(now_ms)
            .single()
            .expect("固定毫秒时间戳必须可转换")
    });
    let service = ProxyCacheMetadataService::new(
        database.clone(),
        storage.clone(),
        config.proxy.cache.last_access_update_interval_ms,
    )
    .with_clock(clock);
    let request = request();
    let relative = request.cache_relative_path();
    let full = storage.resolve(&relative).expect("解析缓存路径失败");
    std::fs::create_dir_all(full.parent().expect("缓存父目录")).expect("创建缓存目录失败");
    std::fs::write(&full, b"crate-bytes").expect("写入缓存文件失败");
    let stored =
        StoredObject::new(&relative, 11u64, "ab".repeat(32)).expect("构造 StoredObject 失败");

    service
        .record_ready(&request, &stored, None::<&UpstreamMetadata>, 1_800_000)
        .await;

    let entries = cratestack_infra::entity::proxy_cache_entry::Entity::find()
        .all(&database)
        .await
        .expect("查询缓存条目失败");
    assert_eq!(entries.len(), 1, "必须写出一条缓存元数据");
    let entry = &entries[0];
    assert_eq!(entry.state, 1, "state 应为 ready");
    assert!(entry.verified, "verified 应为 true");
    assert!(!entry.domain_registered, "首次记录尚未登记领域表");
    assert_eq!(entry.fetched_at, now_ms, "下载时间必须使用注入时钟");
    assert_eq!(entry.last_validated_at, now_ms);
    assert_eq!(entry.last_access_at, now_ms);
    assert_eq!(entry.expires_at, now_ms + 1_800_000, "新鲜期按 TTL 计算");

    // 再次写入走唯一键冲突后的更新路径，不应新增行或丢失 NOT NULL 列。
    service
        .record_ready(&request, &stored, None::<&UpstreamMetadata>, 1_800_000)
        .await;
    let entries = cratestack_infra::entity::proxy_cache_entry::Entity::find()
        .all(&database)
        .await
        .expect("查询缓存条目失败");
    assert_eq!(entries.len(), 1, "重复写入不应新增行");

    let _ = std::fs::remove_dir_all(root.parent().expect("临时目录"));
}

/// 元数据查询失败必须返回服务端错误，不能伪装成未命中。
#[tokio::test]
async fn find_propagates_database_error_instead_of_reporting_a_miss() {
    let (config, database, root) = prepare().await;
    let storage = LocalStorage::new(&root, false);
    let service = ProxyCacheMetadataService::new(
        database.clone(),
        storage,
        config.proxy.cache.last_access_update_interval_ms,
    );
    database
        .execute_unprepared("DROP TABLE proxy_cache_entry")
        .await
        .expect("删除元数据表失败");

    let error = service
        .find(ProxyCacheNamespace::CargoCrate, "hosted", "demo/key")
        .await
        .expect_err("数据库查询失败必须向上返回错误");
    assert_eq!(error.code(), ErrorCode::InternalError);

    let _ = std::fs::remove_dir_all(root.parent().expect("临时目录"));
}

/// 清理按旧快照条件删除时必须匹配当前元数据，不能删掉并发刷新后的条目。
#[tokio::test]
async fn conditional_delete_rejects_stale_snapshot() {
    let (config, database, root) = prepare().await;
    let storage = LocalStorage::new(&root, false);
    let service = ProxyCacheMetadataService::new(
        database.clone(),
        storage.clone(),
        config.proxy.cache.last_access_update_interval_ms,
    );
    let request = request();
    let relative = request.cache_relative_path();
    let full = storage.resolve(&relative).expect("解析缓存路径失败");
    std::fs::create_dir_all(full.parent().expect("缓存父目录")).expect("创建缓存目录失败");
    std::fs::write(&full, b"crate-bytes").expect("写入缓存文件失败");
    let stored =
        StoredObject::new(&relative, 11u64, "ab".repeat(32)).expect("构造 StoredObject 失败");
    service
        .record_ready(&request, &stored, None::<&UpstreamMetadata>, 1_800_000)
        .await;
    let stale = cratestack_infra::entity::proxy_cache_entry::Entity::find()
        .one(&database)
        .await
        .expect("查询缓存条目失败")
        .expect("缓存条目必须存在");
    database
        .execute_unprepared("UPDATE proxy_cache_entry SET last_access_at = last_access_at + 1")
        .await
        .expect("模拟并发刷新条目");
    let fresh = cratestack_infra::entity::proxy_cache_entry::Entity::find()
        .one(&database)
        .await
        .expect("查询缓存条目失败")
        .expect("缓存条目必须存在");
    assert!(
        !service.delete_if_matches(&stale).await,
        "陈旧快照不得删除条目"
    );
    assert_eq!(
        cratestack_infra::entity::proxy_cache_entry::Entity::find()
            .one(&database)
            .await
            .expect("查询缓存条目失败")
            .map(|row| row.last_access_at),
        Some(stale.last_access_at + 1),
        "刷新后的条目必须保留"
    );
    assert!(
        service.delete_if_matches(&fresh).await,
        "匹配当前条目时删除成功"
    );
    assert!(
        cratestack_infra::entity::proxy_cache_entry::Entity::find()
            .one(&database)
            .await
            .expect("查询缓存条目失败")
            .is_none()
    );
    let _ = std::fs::remove_dir_all(root.parent().expect("临时目录"));
}
