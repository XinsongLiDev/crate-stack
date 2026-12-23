//! rustup 元数据预检与缓存管理集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_sync_task.rs）。数据库不可用时跳过。

mod common;

use std::sync::Arc;

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{
    proxy_cache_entry, proxy_repository, repository, repository_proxy_binding, rustup_package_file,
    rustup_snapshot,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, std::path::PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 缓存集成测试", "cratestack_rustup_cache_it"),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 启动上游桩路由，返回根地址。
async fn serve_upstream(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定上游桩端口失败");
    let address = listener.local_addr().expect("读取桩地址失败");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

/// 启动上游桩服务，返回根地址。
async fn upstream<F>(handler: F) -> String
where
    F: Fn(String) -> (u16, Vec<u8>) + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let app = Router::new().route(
        "/{*path}",
        get(
            move |axum::extract::Path(path): axum::extract::Path<String>| {
                let handler = Arc::clone(&handler);
                async move {
                    let (status, body) = handler(path);
                    let status =
                        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                    (status, body)
                }
            },
        ),
    );
    serve_upstream(app).await
}

/// 最小 channel manifest。
fn manifest_text() -> String {
    let mut text = String::from("date = \"2024-06-13\"\n[pkg.rust]\nversion = \"1.79.0\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str("xz_hash = \"");
    text.push_str(&"a".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text
}

/// 取或建 rustup 仓库，返回仓库 ID。
async fn rustup_repository(database: &DatabaseConnection) -> i64 {
    if let Some(row) = repository::Entity::find()
        .filter(repository::Column::Code.eq("rustup"))
        .one(database)
        .await
        .expect("查询仓库失败")
    {
        return row.id;
    }
    let now = cratestack_common::time::now().fixed_offset();
    repository::ActiveModel {
        code: Set("rustup".to_owned()),
        name: Set("rustup 仓库".to_owned()),
        kind: Set(2),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入仓库失败")
    .id
}

/// 插入 rustup 代理并绑定到 rustup 仓库，返回代理 ID。
async fn seed_rustup_proxy(database: &DatabaseConnection, dist_url: &str) -> i64 {
    seed_rustup_proxy_with_code(database, "rustup-official", dist_url).await
}

/// 插入指定编码的 rustup 代理并绑定，返回代理 ID。
async fn seed_rustup_proxy_with_code(
    database: &DatabaseConnection,
    code: &str,
    dist_url: &str,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let repository_id = rustup_repository(database).await;
    let proxy_id = proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(code.to_owned()),
        protocol_types: Set("2".to_owned()),
        rustup_dist_url: Set(Some(dist_url.to_owned())),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理仓库失败")
    .id;
    repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_id),
        proxy_repository_id: Set(proxy_id),
        priority: Set(10),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理绑定失败");
    proxy_id
}

/// 待插入的缓存条目描述。
struct CacheSeed<'a> {
    namespace: i32,
    cache_key: &'a str,
    storage_path: &'a str,
    size_bytes: i64,
    fetched_at: i64,
}

/// 插入一条 rustup 缓存条目并落一个占位文件，返回条目 ID。
async fn seed_cache_entry(
    database: &DatabaseConnection,
    root: &std::path::Path,
    proxy_id: i64,
    seed: CacheSeed<'_>,
) -> i64 {
    let CacheSeed {
        namespace,
        cache_key,
        storage_path,
        size_bytes,
        fetched_at,
    } = seed;
    let absolute = root.join(storage_path);
    if let Some(parent) = absolute.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .expect("创建缓存目录失败");
    }
    tokio::fs::write(
        &absolute,
        vec![0u8; usize::try_from(size_bytes).unwrap_or(0)],
    )
    .await
    .expect("写入缓存文件失败");
    proxy_cache_entry::ActiveModel {
        namespace: Set(namespace),
        repository_code: Set("rustup".to_owned()),
        cache_key: Set(cache_key.to_owned()),
        storage_path: Set(storage_path.to_owned()),
        size_bytes: Set(size_bytes),
        sha256: Set("b".repeat(64)),
        source_proxy_repository_id: Set(Some(proxy_id)),
        source_proxy_code: Set(Some("rustup-official".to_owned())),
        content_type: Set(None),
        state: Set(1),
        verified: Set(true),
        domain_registered: Set(false),
        file_modified_at: Set(fetched_at),
        fetched_at: Set(fetched_at),
        last_validated_at: Set(fetched_at),
        last_access_at: Set(fetched_at),
        expires_at: Set(fetched_at),
        created_at: Set(fetched_at),
        updated_at: Set(fetched_at),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入缓存条目失败")
    .id
}

#[tokio::test]
async fn metadata_check_reports_each_proxy() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let ok_root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let missing_root = upstream(|_path| (404, Vec::new())).await;
    let ok_proxy = seed_rustup_proxy(&database, &ok_root).await;
    let missing_proxy =
        seed_rustup_proxy_with_code(&database, "rustup-missing", &missing_root).await;

    let response = server(Arc::clone(&state))
        .post("/api/rustup/metadata-check")
        .json(&json!({
            "version": "stable",
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [ok_proxy, missing_proxy]
        }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["requestedVersion"].as_str(), Some("stable"));
    assert_eq!(
        data["manifestPath"].as_str(),
        Some("channel-rust-stable.toml")
    );
    assert_eq!(data["proxySelectionMode"].as_i64(), Some(2));
    assert_eq!(data["anySuccess"].as_bool(), Some(true));
    let items = data["items"].as_array().expect("items 必须是数组");
    assert_eq!(items.len(), 2, "应按提交顺序逐代理返回");
    assert_eq!(items[0]["proxyRepositoryId"].as_i64(), Some(ok_proxy));
    assert_eq!(items[0]["success"].as_bool(), Some(true));
    assert_eq!(items[0]["version"].as_str(), Some("1.79.0"));
    assert_eq!(items[0]["fileCount"].as_i64(), Some(1));
    assert!(items[0]["manifestUrl"].as_str().is_some());
    assert_eq!(items[1]["proxyRepositoryId"].as_i64(), Some(missing_proxy));
    assert_eq!(items[1]["success"].as_bool(), Some(false));
    assert_eq!(items[1]["statusCode"].as_i64(), Some(404));
    assert!(items[1]["message"].as_str().is_some());
}

/// 前一个代理必须等到后一个代理真正收到请求才返回；串行探测会把请求挂住，
/// 并发探测则能在超时前拿到两个代理的结果。
#[tokio::test]
async fn metadata_check_probes_proxies_concurrently() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let gate = Arc::new(tokio::sync::Notify::new());
    let slow_gate = Arc::clone(&gate);
    let slow_body = body.clone();
    let slow = Router::new().route(
        "/{*path}",
        get(move |_: axum::extract::Path<String>| {
            let gate = Arc::clone(&slow_gate);
            let body = slow_body.clone();
            async move {
                gate.notified().await;
                (StatusCode::OK, body)
            }
        }),
    );
    let fast_gate = Arc::clone(&gate);
    let fast = Router::new().route(
        "/{*path}",
        get(move |_: axum::extract::Path<String>| {
            let gate = Arc::clone(&fast_gate);
            let body = body.clone();
            async move {
                gate.notify_one();
                (StatusCode::OK, body)
            }
        }),
    );
    let slow_root = serve_upstream(slow).await;
    let fast_root = serve_upstream(fast).await;
    let slow_proxy = seed_rustup_proxy_with_code(&database, "rustup-slow", &slow_root).await;
    let fast_proxy = seed_rustup_proxy_with_code(&database, "rustup-fast", &fast_root).await;

    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        server(Arc::clone(&state))
            .post("/api/rustup/metadata-check")
            .json(&json!({
                "version": "stable",
                "proxySelectionMode": 2,
                "proxyRepositoryIds": [slow_proxy, fast_proxy]
            })),
    )
    .await
    .expect("预检应在并发模式下一次返回全部代理结果");
    response.assert_status_ok();
    let data: Value = response.json();
    let items = data["data"]["items"].as_array().expect("items 必须是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["proxyRepositoryId"].as_i64(), Some(slow_proxy));
    assert_eq!(items[0]["success"].as_bool(), Some(true));
    assert_eq!(items[1]["proxyRepositoryId"].as_i64(), Some(fast_proxy));
    assert_eq!(items[1]["success"].as_bool(), Some(true));
}

#[tokio::test]
async fn metadata_check_rejects_empty_version() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(Arc::clone(&state))
        .post("/api/rustup/metadata-check")
        .json(&json!({ "proxySelectionMode": 1 }))
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40003"));
}

#[tokio::test]
async fn metadata_check_requires_existing_proxy() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(Arc::clone(&state))
        .post("/api/rustup/metadata-check")
        .json(&json!({
            "version": "stable",
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [999_999_i64]
        }))
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40003"));
}

#[tokio::test]
async fn cache_list_exposes_rustup_namespaces_only() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let proxy_id = seed_rustup_proxy(&database, "http://127.0.0.1:1").await;
    let now = cratestack_common::time::now().timestamp_millis();
    seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 4,
            cache_key: "dist/channel-rust-stable.toml",
            storage_path: "rustup/dist-cache/dist/channel-rust-stable.toml",
            size_bytes: 16,
            fetched_at: now,
        },
    )
    .await;
    seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 6,
            cache_key: "dist/channel-rust-stable.toml.sha256",
            storage_path: "rustup/dist-cache/dist/channel-rust-stable.toml.sha256",
            size_bytes: 32,
            fetched_at: now,
        },
    )
    .await;
    // 非 rustup 命名空间不应出现在列表里。
    seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 3,
            cache_key: "memchr/2.7.4/download",
            storage_path: "cargo/proxy-cache/crates/memchr-2.7.4.crate",
            size_bytes: 64,
            fetched_at: now,
        },
    )
    .await;

    let response = server(Arc::clone(&state))
        .get("/api/rustup/cache?page=1&size=10")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let page = &body["data"]["page"];
    assert_eq!(page["total"].as_i64(), Some(2), "只应返回 rustup 命名空间");
    assert_eq!(page["page"].as_i64(), Some(1));
    let items = page["items"].as_array().expect("items 必须是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(
        body["data"]["summary"]["totalEntries"].as_i64(),
        Some(2),
        "汇总只统计 rustup 命名空间"
    );
    assert_eq!(body["data"]["summary"]["totalBytes"].as_i64(), Some(48));

    let filtered = server(Arc::clone(&state))
        .get("/api/rustup/cache?namespace=6")
        .await;
    filtered.assert_status_ok();
    let filtered: Value = filtered.json();
    assert_eq!(filtered["data"]["page"]["total"].as_i64(), Some(1));

    let rejected = server(Arc::clone(&state))
        .get("/api/rustup/cache?namespace=3")
        .await;
    assert_eq!(rejected.status_code().as_u16(), 400);
    let rejected: Value = rejected.json();
    assert_eq!(rejected["code"].as_str(), Some("40003"));
}

#[tokio::test]
async fn cache_trim_dry_run_and_delete() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let proxy_id = seed_rustup_proxy(&database, "http://127.0.0.1:1").await;
    let now = cratestack_common::time::now().timestamp_millis();
    let first = seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 4,
            cache_key: "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz",
            storage_path: "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz",
            size_bytes: 128,
            fetched_at: now,
        },
    )
    .await;
    let second = seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 5,
            cache_key: "release-stable.toml",
            storage_path: "rustup/update-cache/release-stable.toml",
            size_bytes: 256,
            fetched_at: now,
        },
    )
    .await;

    let dry = server(Arc::clone(&state))
        .post("/api/rustup/cache/trim")
        .json(&json!({ "entryIds": [first, second], "dryRun": true }))
        .await;
    dry.assert_status_ok();
    let dry: Value = dry.json();
    assert_eq!(dry["data"]["matchedEntries"].as_i64(), Some(2));
    // 演练按与真实执行相同的判据返回计划删除数；两个文件都不被引用，故计划删除 2 条。
    assert_eq!(dry["data"]["deletedEntries"].as_i64(), Some(2));
    assert_eq!(dry["data"]["retainedEntries"].as_i64(), Some(0));
    assert_eq!(dry["data"]["dryRun"].as_bool(), Some(true));
    assert!(
        root.join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
            .exists(),
        "演练不应删除文件"
    );

    let deleted = server(Arc::clone(&state))
        .post("/api/rustup/cache/trim")
        .json(&json!({ "entryIds": [first] }))
        .await;
    deleted.assert_status_ok();
    let deleted: Value = deleted.json();
    assert_eq!(deleted["data"]["matchedEntries"].as_i64(), Some(1));
    assert_eq!(deleted["data"]["deletedEntries"].as_i64(), Some(1));
    assert_eq!(deleted["data"]["retainedEntries"].as_i64(), Some(0));
    assert_eq!(deleted["data"]["bytesFreed"].as_i64(), Some(128));
    assert!(
        !root
            .join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
            .exists(),
        "精确 ID 裁剪应删除文件"
    );

    let remaining = server(Arc::clone(&state)).get("/api/rustup/cache").await;
    remaining.assert_status_ok();
    let remaining: Value = remaining.json();
    assert_eq!(remaining["data"]["page"]["total"].as_i64(), Some(1));
}

#[tokio::test]
async fn cache_trim_requires_filter_and_keeps_bootstrap() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let proxy_id = seed_rustup_proxy(&database, "http://127.0.0.1:1").await;
    let now = cratestack_common::time::now().timestamp_millis();
    let bootstrap = seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 5,
            cache_key: "dist/x86_64-unknown-linux-gnu/rustup-init",
            storage_path: "rustup/update-cache/dist/x86_64-unknown-linux-gnu/rustup-init",
            size_bytes: 512,
            fetched_at: now,
        },
    )
    .await;

    let empty = server(Arc::clone(&state))
        .post("/api/rustup/cache/trim")
        .json(&json!({}))
        .await;
    assert_eq!(empty.status_code().as_u16(), 400);
    let empty: Value = empty.json();
    assert_eq!(empty["code"].as_str(), Some("40008"));

    let kept = server(Arc::clone(&state))
        .post("/api/rustup/cache/trim")
        .json(&json!({ "entryIds": [bootstrap] }))
        .await;
    kept.assert_status_ok();
    let kept: Value = kept.json();
    assert_eq!(kept["data"]["matchedEntries"].as_i64(), Some(1));
    assert_eq!(kept["data"]["deletedEntries"].as_i64(), Some(0));
    assert_eq!(kept["data"]["retainedEntries"].as_i64(), Some(1));
    assert!(
        root.join("rustup/update-cache/dist/x86_64-unknown-linux-gnu/rustup-init")
            .exists(),
        "引导目录文件必须保留"
    );
}

#[tokio::test]
async fn cache_unifies_snapshot_files_and_supports_discovery_and_downloads() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let proxy_id = seed_rustup_proxy(&database, "http://127.0.0.1:1").await;
    let now = cratestack_common::time::now().timestamp_millis();
    let manifest = manifest_text();
    let manifest_relative = "rustup/dist-cache/dist/channel-rust-stable.toml";
    let manifest_entry = seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 4,
            cache_key: "dist/channel-rust-stable.toml",
            storage_path: manifest_relative,
            size_bytes: i64::try_from(manifest.len()).unwrap_or(0),
            fetched_at: now,
        },
    )
    .await;
    // 覆盖占位内容为真实 manifest，使发现视图能解析出声明的文件。
    tokio::fs::write(root.join(manifest_relative), manifest.as_bytes())
        .await
        .expect("写入 manifest 文件失败");

    let archive_relative =
        "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";
    let archive_absolute = root.join(archive_relative);
    tokio::fs::create_dir_all(archive_absolute.parent().expect("归档目录必须存在"))
        .await
        .expect("创建归档目录失败");
    let archive_body = vec![7u8; 1234];
    tokio::fs::write(&archive_absolute, &archive_body)
        .await
        .expect("写入归档文件失败");

    let now_dt = cratestack_common::time::now().fixed_offset();
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some("1.79.0".to_owned())),
        version: Set("1.79.0".to_owned()),
        version_key: Set(Some("1.79.0".to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        status: Set(3),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(1),
        downloaded_files: Set(1),
        failed_files: Set(0),
        total_bytes: Set(1234),
        downloaded_bytes: Set(1234),
        manifest_path: Set(Some("dist/channel-rust-stable.toml".to_owned())),
        error_message: Set(None),
        created_at: Set(now_dt),
        updated_at: Set(now_dt),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照失败");
    let package = rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned()),
        upstream_url: Set(
            "https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"
                .to_owned(),
        ),
        storage_path: Set(Some(archive_relative.to_owned())),
        sha256: Set(Some("c".repeat(64))),
        size_bytes: Set(1234),
        available: Set(true),
        selected: Set(true),
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now_dt),
        updated_at: Set(now_dt),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照包文件失败");
    let package_id = package.id;

    let listed = server(Arc::clone(&state))
        .get("/api/rustup/cache?page=1&size=10")
        .await;
    listed.assert_status_ok();
    let listed: Value = listed.json();
    assert_eq!(
        listed["data"]["page"]["total"].as_i64(),
        Some(2),
        "本地 manifest 与代理条目按存储路径去重，快照包文件应纳入统一视图"
    );
    assert_eq!(listed["data"]["summary"]["totalEntries"].as_i64(), Some(2));
    assert_eq!(
        listed["data"]["summary"]["totalBytes"].as_i64(),
        Some(i64::try_from(manifest.len()).unwrap_or(0) + 1234)
    );

    let filtered = server(Arc::clone(&state))
        .get("/api/rustup/cache?source=2&version=1.79.0&platform=x86_64-unknown-linux-gnu&component=rustc&fileType=3")
        .await;
    filtered.assert_status_ok();
    let filtered: Value = filtered.json();
    assert_eq!(filtered["data"]["page"]["total"].as_i64(), Some(1));
    let item = &filtered["data"]["page"]["items"][0];
    assert_eq!(item["source"].as_i64(), Some(2));
    assert_eq!(item["sourceLabel"].as_str(), Some("snapshot_file"));
    assert_eq!(item["packageName"].as_str(), Some("rustc"));
    assert_eq!(item["packageVersion"].as_str(), Some("1.79.0"));
    assert_eq!(
        item["hostTriple"].as_str(),
        Some("x86_64-unknown-linux-gnu")
    );
    assert_eq!(item["fileType"].as_i64(), Some(3));
    assert_eq!(
        item["downloadUrl"].as_str(),
        Some(format!("/api/rustup/cache/entries/2/{package_id}/download").as_str())
    );
    assert_eq!(
        item["pullUrl"].as_str(),
        Some("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
    );

    let by_snapshot = server(Arc::clone(&state))
        .get(&format!("/api/rustup/cache?snapshotId={}", snapshot.id))
        .await;
    by_snapshot.assert_status_ok();
    let by_snapshot: Value = by_snapshot.json();
    assert_eq!(by_snapshot["data"]["page"]["total"].as_i64(), Some(1));
    assert_eq!(
        by_snapshot["data"]["summary"]["totalEntries"].as_i64(),
        Some(1)
    );
    assert_eq!(
        by_snapshot["data"]["page"]["items"][0]["packageName"].as_str(),
        Some("rustc")
    );

    let invalid_source = server(Arc::clone(&state))
        .get("/api/rustup/cache?source=99")
        .await;
    assert_eq!(invalid_source.status_code().as_u16(), 400);
    assert_eq!(
        invalid_source.json::<Value>()["code"].as_str(),
        Some("40008")
    );
    let invalid_type = server(Arc::clone(&state))
        .get("/api/rustup/cache?fileType=9")
        .await;
    assert_eq!(invalid_type.status_code().as_u16(), 400);

    let download = server(Arc::clone(&state))
        .get(&format!(
            "/api/rustup/cache/entries/2/{package_id}/download"
        ))
        .await;
    download.assert_status_ok();
    assert_eq!(download.as_bytes().as_ref(), archive_body.as_slice());
    assert_eq!(
        download
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok()),
        Some(format!("\"{}\"", "c".repeat(64)).as_str())
    );
    let manifest_download = server(Arc::clone(&state))
        .get(&format!(
            "/api/rustup/cache/entries/1/{manifest_entry}/download"
        ))
        .await;
    manifest_download.assert_status_ok();
    assert_eq!(manifest_download.as_bytes().as_ref(), manifest.as_bytes());
    let manifest_by_path = server(Arc::clone(&state))
        .get("/api/rustup/cache/manifests/download?path=channel-rust-stable.toml")
        .await;
    manifest_by_path.assert_status_ok();
    assert_eq!(manifest_by_path.as_bytes().as_ref(), manifest.as_bytes());
    assert!(
        manifest_by_path
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.starts_with('"') && value.ends_with('"'))
            .unwrap_or(false),
        "本地 manifest 下载必须计算带引号的 ETag"
    );
    let escaped = server(Arc::clone(&state))
        .get("/api/rustup/cache/manifests/download?path=..%2Fchannel-rust-stable.toml")
        .await;
    assert_eq!(escaped.status_code().as_u16(), 404);
    assert_eq!(escaped.json::<Value>()["code"].as_str(), Some("40402"));

    let discovery = server(Arc::clone(&state))
        .get("/api/rustup/cache/discovery?version=1.79.0&platform=x86_64-unknown-linux-gnu&component=rust&fileType=3&cached=true")
        .await;
    discovery.assert_status_ok();
    let discovery: Value = discovery.json();
    assert_eq!(discovery["data"]["page"]["total"].as_i64(), Some(1));
    assert_eq!(
        discovery["data"]["summary"]["totalEntries"].as_i64(),
        Some(1)
    );
    assert_eq!(
        discovery["data"]["summary"]["cachedEntries"].as_i64(),
        Some(1)
    );
    assert_eq!(
        discovery["data"]["summary"]["cachedBytes"].as_i64(),
        Some(1234)
    );
    let found = &discovery["data"]["page"]["items"][0];
    assert_eq!(found["manifestVersion"].as_str(), Some("1.79.0"));
    assert_eq!(found["releaseDate"].as_str(), Some("2024-06-13"));
    assert_eq!(found["packageName"].as_str(), Some("rust"));
    assert_eq!(found["cached"].as_bool(), Some(true));
    assert_eq!(found["cacheSource"].as_i64(), Some(2));
    assert_eq!(found["cacheEntryId"].as_i64(), Some(package_id));
    assert_eq!(
        found["downloadUrl"].as_str(),
        Some(format!("/api/rustup/cache/entries/2/{package_id}/download").as_str())
    );
    assert_eq!(
        found["pullUrl"].as_str(),
        Some("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
    );
    let uncached = server(Arc::clone(&state))
        .get("/api/rustup/cache/discovery?cached=false")
        .await;
    uncached.assert_status_ok();
    let snapshot_discovery = server(Arc::clone(&state))
        .get(&format!(
            "/api/rustup/cache/discovery?snapshotId={}",
            snapshot.id
        ))
        .await;
    snapshot_discovery.assert_status_ok();
    let snapshot_discovery: Value = snapshot_discovery.json();
    assert_eq!(
        snapshot_discovery["data"]["page"]["total"].as_i64(),
        Some(1)
    );
    assert_eq!(
        snapshot_discovery["data"]["page"]["items"][0]["packageName"].as_str(),
        Some("rustc")
    );
    let uncached: Value = uncached.json();
    assert_eq!(uncached["data"]["page"]["total"].as_i64(), Some(0));
}

#[tokio::test]
async fn snapshot_cache_views_include_client_pulled_dist_cache() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let proxy_id = seed_rustup_proxy(&database, "http://127.0.0.1:1").await;
    let now = cratestack_common::time::now().timestamp_millis();
    let version = "1.81.0";
    let file_name = "rustc-1.81.0-x86_64-unknown-linux-gnu.tar.xz";
    let relative = format!("rustup/dist-cache/dist/2024-09-05/{file_name}");
    let payload = b"client-pulled-cache";
    let absolute = root.join(&relative);
    tokio::fs::create_dir_all(absolute.parent().expect("缓存目录必须存在"))
        .await
        .expect("创建缓存目录失败");
    tokio::fs::write(&absolute, payload)
        .await
        .expect("写入客户端缓存失败");
    let entry = seed_cache_entry(
        &database,
        &root,
        proxy_id,
        CacheSeed {
            namespace: 4,
            cache_key: &format!("dist/2024-09-05/{file_name}"),
            storage_path: &relative,
            size_bytes: i64::try_from(payload.len()).unwrap_or(0),
            fetched_at: now,
        },
    )
    .await;
    let now_dt = cratestack_common::time::now().fixed_offset();
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-09-05".to_owned())),
        sync_mode: Set(1),
        status: Set(3),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(1),
        downloaded_files: Set(0),
        failed_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        manifest_path: Set(None),
        error_message: Set(None),
        created_at: Set(now_dt),
        updated_at: Set(now_dt),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照失败");
    rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set(file_name.to_owned()),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/2024-09-05/{file_name}"
        )),
        storage_path: Set(None),
        sha256: Set(Some("c".repeat(64))),
        size_bytes: Set(payload.len() as i64),
        available: Set(true),
        selected: Set(true),
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now_dt),
        updated_at: Set(now_dt),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照包文件失败");

    let listed = server(Arc::clone(&state))
        .get(&format!("/api/rustup/cache?snapshotId={}", snapshot.id))
        .await;
    listed.assert_status_ok();
    let listed: Value = listed.json();
    assert_eq!(listed["data"]["page"]["total"].as_i64(), Some(1));
    let item = &listed["data"]["page"]["items"][0];
    assert_eq!(item["source"].as_i64(), Some(1));
    assert_eq!(
        item["cacheKey"].as_str(),
        Some("dist/2024-09-05/rustc-1.81.0-x86_64-unknown-linux-gnu.tar.xz")
    );
    assert_eq!(item["storagePath"].as_str(), Some(relative.as_str()));
    assert_eq!(item["packageName"].as_str(), Some("rustc"));
    assert_eq!(item["packageVersion"].as_str(), Some(version));

    let discovery = server(Arc::clone(&state))
        .get(&format!(
            "/api/rustup/cache/discovery?snapshotId={}&cached=true",
            snapshot.id
        ))
        .await;
    discovery.assert_status_ok();
    let discovery: Value = discovery.json();
    assert_eq!(discovery["data"]["page"]["total"].as_i64(), Some(1));
    let found = &discovery["data"]["page"]["items"][0];
    assert_eq!(found["cached"].as_bool(), Some(true));
    assert_eq!(found["cacheSource"].as_i64(), Some(1));
    assert_eq!(found["cacheEntryId"].as_i64(), Some(entry));
    assert_eq!(found["packageName"].as_str(), Some("rustc"));
    assert_eq!(found["manifestVersion"].as_str(), Some(version));
}
