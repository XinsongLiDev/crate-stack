//! rustup 快照查询与删除集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{
    proxy_cache_entry, rustup_channel_pointer, rustup_package_file, rustup_snapshot,
    rustup_snapshot_scope, rustup_sync_task, rustup_target_matrix,
};
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup snapshot 集成测试",
            "cratestack_rustup_snapshot_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 插入快照、一个包文件与两条矩阵项，返回快照 ID。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
    status: i32,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let package = b"fake-rust-package";
    let package_relative = format!("rustup/dist-cache/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, package).expect("写入包文件失败");
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        status: Set(status),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(1),
        downloaded_files: Set(1),
        failed_files: Set(0),
        total_bytes: Set(package.len() as i64),
        downloaded_bytes: Set(package.len() as i64),
        manifest_path: Set(None),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入快照失败");
    rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set(format!("rustc-{version}-x86_64.tar.xz")),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/{version}/rustc.tar.xz"
        )),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some("b".repeat(64))),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入包文件失败");
    for (target, component) in [
        ("x86_64-unknown-linux-gnu", "rustc"),
        ("aarch64-unknown-linux-gnu", "cargo"),
    ] {
        rustup_target_matrix::ActiveModel {
            snapshot_id: Set(snapshot.id),
            host_triple: Set("x86_64-unknown-linux-gnu".to_owned()),
            target_triple: Set(target.to_owned()),
            component_name: Set(component.to_owned()),
            component_kind: Set("target".to_owned()),
            available: Set(true),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(database)
        .await
        .expect("插入矩阵项失败");
    }
    snapshot.id
}

/// 绑定 channel 指针，使快照被引用。
async fn seed_pointer(database: &DatabaseConnection, snapshot_id: i64, version: &str) {
    let now = cratestack_common::time::now().fixed_offset();
    rustup_channel_pointer::ActiveModel {
        channel: Set("stable".to_owned()),
        version: Set(version.to_owned()),
        snapshot_id: Set(snapshot_id),
        status: Set(4),
        manifest_path: Set(None),
        description: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入 channel 指针失败");
}

#[tokio::test]
async fn list_and_detail_return_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let list = server.get("/api/rustup/snapshots?page=1&size=20").await;
    list.assert_status_ok();
    let body: Value = list.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["hasNext"], json!(false));
    assert_eq!(body["data"]["items"][0]["version"], "1.79.0");
    assert_eq!(body["data"]["items"][0]["releaseStatus"], json!(3));

    let detail = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    detail.assert_status_ok();
    let body: Value = detail.json();
    assert_eq!(body["data"]["id"], json!(snapshot_id));
    assert_eq!(body["data"]["totalFiles"], json!(1));
}

#[tokio::test]
async fn version_platforms_uses_snapshot_and_resolves_channel_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    seed_pointer(&database, snapshot_id, "1.79.0").await;
    let server = server(state);

    let response = server.get("/api/rustup/versions/1.79.0/platforms").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["version"], json!("1.79.0"));
    assert_eq!(data["resolvedVersion"], json!("1.79.0"));
    assert_eq!(data["source"], json!("snapshot"));
    let targets = data["targetPlatforms"]
        .as_array()
        .expect("targetPlatforms 数组");
    assert!(
        targets.iter().any(|item| {
            item["triple"] == "x86_64-unknown-linux-gnu"
                && item["components"] == json!(["rustc"])
                && item["available"] == true
        }),
        "目标平台应包含 x86_64-unknown-linux-gnu: {targets:?}"
    );

    let response = server.get("/api/rustup/versions/stable/platforms").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["version"], json!("stable"));
    assert_eq!(data["resolvedVersion"], json!("1.79.0"));
    assert_eq!(data["source"], json!("snapshot"));
}

#[tokio::test]
async fn list_filters_by_keyword() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0", 3).await;
    seed_snapshot(&database, &root, "1.80.0", 3).await;
    let server = server(state);
    let response = server
        .get("/api/rustup/snapshots?keyword=1.80&page=1&size=20")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["items"][0]["version"], "1.80.0");
}

#[tokio::test]
async fn detail_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/snapshots/999999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}

#[tokio::test]
async fn files_returns_package_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/files"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["page"]["total"], json!(1));
    assert_eq!(body["data"]["summary"]["totalFiles"], json!(1));
    assert_eq!(body["data"]["summary"]["cachedFiles"], json!(1));
    let item = &body["data"]["page"]["items"][0];
    assert_eq!(item["packageName"], "rustc");
    assert_eq!(item["sizeBytes"], json!(17));
    assert_eq!(item["available"], json!(true));
    assert_eq!(item["cacheState"], json!(1));
    assert_eq!(item["storageSizeBytes"], json!(17));

    let filtered = server
        .get(&format!(
            "/api/rustup/snapshots/{snapshot_id}/files?keyword=cargo"
        ))
        .await;
    filtered.assert_status_ok();
    let body: Value = filtered.json();
    assert_eq!(body["data"]["page"]["total"], json!(0));
}

#[tokio::test]
async fn files_show_client_pulled_dist_cache() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let now = cratestack_common::time::now().fixed_offset();
    let version = "1.80.0";
    let file_name = "rustc-1.80.0-x86_64-unknown-linux-gnu.tar.xz";
    let payload = b"client-pulled-cache";
    let relative = format!("rustup/dist-cache/dist/{version}/{file_name}");
    let absolute = root.join(&relative);
    std::fs::create_dir_all(absolute.parent().expect("缓存目录")).expect("创建缓存目录失败");
    std::fs::write(&absolute, payload).expect("写入客户端缓存失败");
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-07-25".to_owned())),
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
        created_at: Set(now),
        updated_at: Set(now),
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
            "https://static.rust-lang.org/dist/{version}/{file_name}"
        )),
        storage_path: Set(None),
        sha256: Set(Some("c".repeat(64))),
        size_bytes: Set(payload.len() as i64),
        available: Set(true),
        status: Set(3),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照包文件失败");
    let cache_now = cratestack_common::time::now().timestamp_millis();
    let entry = proxy_cache_entry::ActiveModel {
        namespace: Set(4),
        repository_code: Set("rustup".to_owned()),
        cache_key: Set(format!("dist/{version}/{file_name}")),
        storage_path: Set(relative.clone()),
        size_bytes: Set(payload.len() as i64),
        sha256: Set("c".repeat(64)),
        source_proxy_repository_id: Set(None),
        source_proxy_code: Set(None),
        content_type: Set(None),
        state: Set(1),
        verified: Set(true),
        domain_registered: Set(false),
        file_modified_at: Set(cache_now),
        fetched_at: Set(cache_now),
        last_validated_at: Set(cache_now),
        last_access_at: Set(cache_now),
        expires_at: Set(cache_now),
        created_at: Set(cache_now),
        updated_at: Set(cache_now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入客户端缓存条目失败");
    let response = server(state)
        .get(&format!(
            "/api/rustup/snapshots/{}/files?cacheState=1",
            snapshot.id
        ))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["page"]["total"], json!(1));
    assert_eq!(body["data"]["summary"]["cachedFiles"], json!(1));
    assert_eq!(
        body["data"]["summary"]["cachedBytes"],
        json!(payload.len() as i64)
    );
    let item = &body["data"]["page"]["items"][0];
    assert_eq!(item["cacheState"], json!(1));
    assert_eq!(item["cacheSource"], json!(2));
    assert_eq!(item["cacheEntryId"], json!(entry.id));
    assert_eq!(item["storageSizeBytes"], json!(payload.len() as i64));
    assert_eq!(item["storagePath"], Value::Null);
}

#[tokio::test]
async fn imports_cached_manifest_version_into_snapshots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    let version = "1.81.0";
    let file_name = "rust-1.81.0-x86_64-unknown-linux-gnu.tar.xz";
    let payload = b"cached-rust-package";
    let relative = format!("rustup/dist-cache/dist/{version}/{file_name}");
    let absolute = root.join(&relative);
    std::fs::create_dir_all(absolute.parent().expect("缓存目录")).expect("创建缓存目录失败");
    std::fs::write(&absolute, payload).expect("写入缓存文件失败");
    let rust_hash = "d".repeat(64);
    let rustfmt_hash = "e".repeat(64);
    let manifest = format!(
        "date = \"2024-09-05\"\n\
[pkg.rust]\nversion = \"{version} (abcdef 2024-09-05)\"\n\
        [pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n\
        xz_url = \"https://static.rust-lang.org/dist/{version}/{file_name}\"\n\
        xz_hash = \"{rust_hash}\"\n\
        [pkg.rustfmt]\nversion = \"{version}\"\n\
        [pkg.rustfmt.target.x86_64-unknown-linux-gnu]\navailable = true\n\
        xz_url = \"https://static.rust-lang.org/dist/{version}/rustfmt-{version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
        xz_hash = \"{rustfmt_hash}\"\n",
    );
    let manifest_path = root.join(format!(
        "rustup/dist-cache/dist/channel-rust-{version}.toml"
    ));
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, manifest).expect("写入 manifest 失败");
    // 只有 manifest、没有任何包文件缓存的版本也应生成快照，供缓存页补拉补下。
    let manifest_only_version = "1.82.0";
    let manifest_only = format!(
        "date = \"2024-10-17\"\n\
[pkg.rust]\nversion = \"{manifest_only_version} (123456 2024-10-17)\"\n\
[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n\
xz_url = \"https://static.rust-lang.org/dist/{manifest_only_version}/rust-{manifest_only_version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
xz_hash = \"{}\"\nxz_size = 128\n",
        "f".repeat(64)
    );
    let manifest_only_path = root.join(format!(
        "rustup/dist-cache/dist/channel-rust-{manifest_only_version}.toml"
    ));
    std::fs::write(&manifest_only_path, manifest_only).expect("写入仅 manifest 版本失败");

    let response = server(state.clone()).get("/api/rustup/snapshots").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(2));
    let items = body["data"]["items"].as_array().expect("快照列表");
    let snapshot = items
        .iter()
        .find(|item| item["version"] == json!(version))
        .expect("含缓存文件的快照");
    assert_eq!(snapshot["version"], json!(version));
    assert_eq!(snapshot["syncMode"], json!(2));
    assert_eq!(snapshot["status"], json!(3));
    assert_eq!(snapshot["totalFiles"], json!(1));
    assert_eq!(snapshot["downloadedFiles"], json!(1));
    assert_eq!(snapshot["totalBytes"], json!(payload.len() as i64));
    assert_eq!(snapshot["downloadedBytes"], json!(payload.len() as i64));
    let snapshot_id = snapshot["id"].as_i64().expect("快照 ID");
    let manifest_only_snapshot = items
        .iter()
        .find(|item| item["version"] == json!(manifest_only_version))
        .expect("仅 manifest 的快照");
    assert_eq!(manifest_only_snapshot["status"], json!(3));
    assert_eq!(manifest_only_snapshot["totalFiles"], json!(1));
    assert_eq!(manifest_only_snapshot["downloadedFiles"], json!(0));
    let manifest_only_snapshot_id = manifest_only_snapshot["id"]
        .as_i64()
        .expect("仅 manifest 快照 ID");

    let response = server(state.clone())
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/files"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["page"]["total"], json!(2));
    assert_eq!(body["data"]["summary"]["selectedFiles"], json!(1));
    assert_eq!(body["data"]["summary"]["cachedFiles"], json!(1));
    let items = body["data"]["page"]["items"]
        .as_array()
        .expect("items 数组");
    let rust = items
        .iter()
        .find(|item| item["packageName"] == json!("rust"))
        .expect("rust 包文件");
    assert_eq!(rust["selected"], json!(true));
    assert_eq!(rust["status"], json!(3));
    assert_eq!(rust["storagePath"], json!(relative));
    assert_eq!(rust["sizeBytes"], json!(payload.len() as i64));
    assert_eq!(rust["cacheState"], json!(1));
    let rustfmt = items
        .iter()
        .find(|item| item["packageName"] == json!("rustfmt"))
        .expect("rustfmt 包文件");
    assert_eq!(rustfmt["selected"], json!(false));

    let response = server(state.clone())
        .post(&format!(
            "/api/rustup/snapshots/{snapshot_id}/supplement/preview"
        ))
        .json(&json!({"mode": 2, "components": ["rustfmt"]}))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["existingFileCount"], json!(1));
    assert_eq!(body["data"]["newFileCount"], json!(1));
    assert_eq!(body["data"]["alreadyCachedCount"], json!(1));

    let response = server(state.clone())
        .post(&format!(
            "/api/rustup/snapshots/{manifest_only_snapshot_id}/supplement/preview"
        ))
        .json(&json!({"mode": 3}))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["existingFileCount"], json!(1));
    assert_eq!(body["data"]["alreadyCachedCount"], json!(0));
    assert_eq!(body["data"]["estimatedDownloadBytes"], json!(128));
}

/// 写入本地缓存的 rust-src 与 1.88.0 manifest，返回包文件相对路径。
fn write_cached_rust_src_manifest(root: &std::path::Path, manifest_relative: &str) -> String {
    let version = "1.88.0";
    let payload = b"cached-rust-src";
    let file_name = format!("rust-src-{version}.tar.xz");
    let relative = format!("rustup/dist-cache/dist/2025-04-17/{file_name}");
    let package_path = root.join(&relative);
    std::fs::create_dir_all(package_path.parent().expect("缓存目录")).expect("创建缓存目录失败");
    std::fs::write(&package_path, payload).expect("写入缓存文件失败");
    let manifest = format!(
        "date = \"2025-04-17\"\n\
[pkg.rust]\nversion = \"{version}\"\n\
[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n\
xz_url = \"https://static.rust-lang.org/dist/2025-04-17/rustc-{version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
xz_hash = \"{}\"\nxz_size = 5\n\
[pkg.rust-src]\nversion = \"{version}\"\n\
[pkg.rust-src.target.\"*\"]\navailable = true\n\
xz_url = \"https://static.rust-lang.org/dist/2025-04-17/{file_name}\"\n\
xz_hash = \"{}\"\nxz_size = {}\n",
        "a".repeat(64),
        "b".repeat(64),
        payload.len()
    );
    let manifest_path = root.join("rustup/dist-cache/dist").join(manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, manifest).expect("写入 manifest 失败");
    relative
}

#[tokio::test]
async fn imports_cached_rolling_manifest_with_rust_src() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    let relative = write_cached_rust_src_manifest(&root, "channel-rust-stable.toml");
    let server = server(state);
    let response = server.get("/api/rustup/snapshots").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    let snapshot = &body["data"]["items"][0];
    assert_eq!(snapshot["requestedVersion"], json!("stable"));
    assert_eq!(snapshot["version"], json!("1.88.0"));
    assert_eq!(snapshot["syncMode"], json!(2));
    assert_eq!(snapshot["status"], json!(3));
    assert_eq!(snapshot["totalFiles"], json!(1));
    assert_eq!(snapshot["downloadedFiles"], json!(1));
    let snapshot_id = snapshot["id"].as_i64().expect("快照 ID");

    let response = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/files"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["page"]["total"], json!(2));
    assert_eq!(body["data"]["summary"]["selectedFiles"], json!(1));
    assert_eq!(body["data"]["summary"]["cachedFiles"], json!(1));
    let items = body["data"]["page"]["items"]
        .as_array()
        .expect("items 数组");
    let rust_src = items
        .iter()
        .find(|item| item["packageName"] == json!("rust-src"))
        .expect("rust-src 包文件");
    assert_eq!(rust_src["selected"], json!(true));
    assert_eq!(rust_src["status"], json!(3));
    assert_eq!(rust_src["storagePath"], json!(relative));
    assert_eq!(rust_src["cacheState"], json!(1));

    let response = server
        .post(&format!(
            "/api/rustup/snapshots/{snapshot_id}/supplement/preview"
        ))
        .json(&json!({}))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["existingFileCount"], json!(1));
    assert_eq!(body["data"]["alreadyCachedCount"], json!(1));
}

#[tokio::test]
async fn imports_cached_dated_manifest_with_dated_identity() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    write_cached_rust_src_manifest(&root, "2025-04-17/channel-rust-stable.toml");
    let response = server(state).get("/api/rustup/snapshots").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    let snapshot = &body["data"]["items"][0];
    assert_eq!(snapshot["requestedVersion"], json!("stable-2025-04-17"));
    assert_eq!(snapshot["version"], json!("1.88.0"));
    assert_eq!(snapshot["status"], json!(3));
}

#[tokio::test]
async fn matrix_returns_full_axis_and_filtered_entries() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!(
            "/api/rustup/snapshots/{snapshot_id}/matrix?keyword=cargo"
        ))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["entries"][0]["componentName"], "cargo");
    let targets = body["data"]["targets"].as_array().expect("targets 数组");
    assert_eq!(targets.len(), 2);
    let hosts = body["data"]["hosts"].as_array().expect("hosts 数组");
    assert_eq!(hosts.len(), 1);
}

#[tokio::test]
async fn options_return_sorted_distinct_values() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let server = server(state);
    let response = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/options"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["packages"], json!(["rustc"]));
    let components = body["data"]["components"]
        .as_array()
        .expect("components 数组");
    assert_eq!(components[0], "cargo");
    assert_eq!(components[1], "rustc");
}

#[tokio::test]
async fn delete_removes_metadata_and_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    let package_path = root.join("rustup/dist-cache/1.79.0/rustc-1.79.0-x86_64.tar.xz");
    assert!(package_path.exists());
    let now = cratestack_common::time::now().fixed_offset();
    rustup_snapshot_scope::ActiveModel {
        snapshot_id: Set(snapshot_id),
        sync_mode: Set(3),
        host_triples: Set("[]".to_owned()),
        target_triples: Set("[]".to_owned()),
        components: Set("[]".to_owned()),
        include_rustup: Set(false),
        last_task_id: Set(None),
        scope_updated_at: Set(now),
    }
    .insert(&database)
    .await
    .expect("插入快照范围");
    let task = rustup_sync_task::ActiveModel {
        snapshot_id: Set(Some(snapshot_id)),
        requested_version: Set("1.79.0".to_owned()),
        sync_mode: Set(3),
        include_rustup: Set(false),
        status: Set(cratestack_rustup::TASK_STATUS_SUCCESS),
        phase: Set(cratestack_rustup::TASK_PHASE_COMPLETED),
        proxy_selection_mode: Set(2),
        total_files: Set(0),
        finished_files: Set(0),
        failed_files: Set(0),
        skipped_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        pause_requested: Set(false),
        stop_requested: Set(false),
        preserve_selected: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入同步任务");
    let task_tmp = root.join(format!("tmp/rustup-download/{}", task.id));
    std::fs::create_dir_all(&task_tmp).expect("创建任务临时目录");
    std::fs::write(task_tmp.join("part.bin"), b"partial").expect("写入临时文件");
    let server = server(state);
    let response = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["snapshotId"], json!(snapshot_id));
    assert_eq!(body["data"]["deletedFiles"], json!(1));
    assert_eq!(body["data"]["deletedBytes"], json!(17));
    assert!(!package_path.exists());
    assert!(
        !task_tmp.exists(),
        "删除快照应清理对应同步任务的临时下载目录"
    );
    let scope = rustup_snapshot_scope::Entity::find_by_id(snapshot_id)
        .one(&database)
        .await
        .expect("查询快照范围");
    assert!(scope.is_none(), "删除快照应同步清理快照范围");

    let detail = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    detail.assert_status_not_found();
}

#[tokio::test]
async fn delete_rejects_referenced_snapshot_without_force() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0", 3).await;
    seed_pointer(&database, snapshot_id, "1.79.0").await;
    let server = server(state);
    let response = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");

    let forced = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}?force=true"))
        .await;
    forced.assert_status_ok();
    let body: Value = forced.json();
    assert_eq!(body["data"]["deletedFiles"], json!(1));
}

#[tokio::test]
async fn delete_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.delete("/api/rustup/snapshots/999999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}
