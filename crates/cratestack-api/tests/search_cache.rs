//! 检索结果缓存与失效集成测试。
//!
//! 需要本地 PostgreSQL（同 artifact.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{artifact, crate_version, rustup_package_file, rustup_snapshot};
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过检索缓存集成测试", "cratestack_search_cache_it")
            .subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 直接写库登记一条 artifact（绕过 API，模拟后台写入）。
async fn seed_artifact(database: &DatabaseConnection, name: &str) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    artifact::Entity::insert(artifact::ActiveModel {
        kind: Set(1),
        source: Set(1),
        package_name: Set(Some(name.to_owned())),
        package_version: Set(Some("1.0.0".to_owned())),
        file_name: Set(format!("{name}-1.0.0.bin")),
        storage_path: Set(format!("artifacts/{name}-1.0.0.bin")),
        size_bytes: Set(8),
        // (kind, sha256) 唯一：按名称派生摘要，避免同一用例内的制品互相冲突。
        sha256: Set(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
            name.as_bytes(),
        ))),
        content_type: Set(Some("application/octet-stream".to_owned())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入制品失败")
    .id
}

/// 直接写库登记一条 crate 版本（绕过 API）。
async fn seed_crate_version(database: &DatabaseConnection, crate_name: &str) -> i64 {
    seed_crate_version_in(database, "hosted", crate_name).await
}

/// 在指定 registry 直接写库登记一条 crate 版本（绕过 API）。
async fn seed_crate_version_in(
    database: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: Set(registry.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        crate_display_name: Set(Some(crate_name.to_owned())),
        crate_version: Set("1.0.0".to_owned()),
        semver_key: Set(Some("1.0.0".to_owned())),
        dependencies_json: Set("[]".to_owned()),
        features_json: Set("{}".to_owned()),
        features2_json: Set(None),
        links: Set(None),
        rust_version: Set(None),
        description: Set(None),
        yanked: Set(false),
        size_bytes: Set(16),
        sha256: Set("b".repeat(64)),
        file_name: Set(format!("{crate_name}-1.0.0.crate")),
        storage_path: Set(format!(
            "cargo/{registry}/hosted/{crate_name}/1.0.0/{crate_name}-1.0.0.crate"
        )),
        source: Set(1),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入 crate 版本失败")
    .id
}

/// 写入磁盘并登记一条快照（含一个包文件）。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let relative = format!("rustup/dist-cache/{version}/rustc-{version}-x86_64.tar.xz");
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&path, b"cache-test-package").expect("写入包文件失败");
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        status: Set(3),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(1),
        downloaded_files: Set(1),
        failed_files: Set(0),
        total_bytes: Set(18),
        downloaded_bytes: Set(18),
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
        storage_path: Set(Some(relative)),
        sha256: Set(Some("d".repeat(64))),
        size_bytes: Set(18),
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
    snapshot.id
}

#[tokio::test]
async fn artifact_search_serves_cached_page_until_invalidated() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_artifact(&database, "alpha").await;
    let server = server(Arc::clone(&state));

    let first = server.get("/api/artifacts").await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"]["total"], json!(1));

    // 绕过 API 直接写库：缓存未失效，查询仍返回旧结果。
    seed_artifact(&database, "beta").await;
    let cached = server.get("/api/artifacts").await;
    cached.assert_status_ok();
    let body: Value = cached.json();
    assert_eq!(body["data"]["total"], json!(1));

    state.artifact_search_cache().invalidate_all();
    let refreshed = server.get("/api/artifacts").await;
    refreshed.assert_status_ok();
    let body: Value = refreshed.json();
    assert_eq!(body["data"]["total"], json!(2));
}

#[tokio::test]
async fn snapshot_delete_invalidates_snapshot_list() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));

    let listed = server.get("/api/rustup/snapshots?page=1&size=20").await;
    listed.assert_status_ok();
    let body: Value = listed.json();
    assert_eq!(body["data"]["total"], json!(1));

    let deleted = server
        .delete(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    deleted.assert_status_ok();

    // 删除路径已自动失效，不需要手工清理缓存。
    let listed = server.get("/api/rustup/snapshots?page=1&size=20").await;
    listed.assert_status_ok();
    let body: Value = listed.json();
    assert_eq!(body["data"]["total"], json!(0));
}

#[tokio::test]
async fn yank_invalidates_version_list() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_crate_version(&database, "cfg-if").await;
    let server = server(Arc::clone(&state));

    let first = server.get("/api/cargo/hosted/versions?keyword=cfg").await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["items"][0]["yanked"], json!(false));

    let yanked = server
        .delete("/api/cargo/hosted/api/v1/crates/cfg-if/1.0.0/yank")
        .await;
    yanked.assert_status_ok();

    // yank 写入后检索缓存必须已失效，否则仍会读到 yanked=false。
    let after = server.get("/api/cargo/hosted/versions?keyword=cfg").await;
    after.assert_status_ok();
    let body: Value = after.json();
    assert_eq!(body["data"]["items"][0]["yanked"], json!(true));
}

#[tokio::test]
async fn yank_only_invalidates_affected_registry_cache() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_crate_version_in(&database, "hosted", "alpha").await;
    seed_crate_version_in(&database, "mirror", "delta").await;
    let server = server(Arc::clone(&state));

    let hosted = server.get("/api/cargo/hosted/versions").await;
    hosted.assert_status_ok();
    let body: Value = hosted.json();
    assert_eq!(body["data"]["total"], json!(1));

    let mirror = server.get("/api/cargo/mirror/versions").await;
    mirror.assert_status_ok();
    let body: Value = mirror.json();
    assert_eq!(body["data"]["total"], json!(1));

    // 绕过 API 写入 mirror：缓存未失效前查询仍返回旧总数。
    seed_crate_version_in(&database, "mirror", "beta").await;

    let yanked = server
        .delete("/api/cargo/hosted/api/v1/crates/alpha/1.0.0/yank")
        .await;
    yanked.assert_status_ok();

    let hosted = server.get("/api/cargo/hosted/versions").await;
    hosted.assert_status_ok();
    let body: Value = hosted.json();
    assert_eq!(body["data"]["items"][0]["yanked"], json!(true));

    // mirror 的检索缓存与本次写入无关，不应被连带清空。
    let mirror = server.get("/api/cargo/mirror/versions").await;
    mirror.assert_status_ok();
    let body: Value = mirror.json();
    assert_eq!(body["data"]["total"], json!(1));
}

#[tokio::test]
async fn namespace_invalidation_is_isolated() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_artifact(&database, "alpha").await;
    seed_crate_version(&database, "serde").await;
    let server = server(Arc::clone(&state));

    let warmed = server.get("/api/artifacts").await;
    warmed.assert_status_ok();
    let warmed = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["meta"]["total"], json!(1));

    // 只新增数据并失效制品命名空间：Cargo 检索命名空间应保持旧值。
    seed_artifact(&database, "beta").await;
    seed_crate_version(&database, "serde-json").await;
    state.artifact_search_cache().invalidate_all();

    let artifacts = server.get("/api/artifacts").await;
    artifacts.assert_status_ok();
    let body: Value = artifacts.json();
    assert_eq!(body["data"]["total"], json!(2));

    let cargo = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    cargo.assert_status_ok();
    let body: Value = cargo.json();
    assert_eq!(body["meta"]["total"], json!(1));

    state.cargo_search_cache().invalidate_all();
    let cargo = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    cargo.assert_status_ok();
    let body: Value = cargo.json();
    assert_eq!(body["meta"]["total"], json!(2));
}

#[tokio::test]
async fn sync_local_scan_invalidates_artifact_search_cache() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_artifact(&database, "alpha").await;
    let server = server(Arc::clone(&state));

    let warmed = server.get("/api/artifacts").await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["data"]["total"], json!(1));

    // 绕过 API 再写一条：缓存未失效前查询仍返回旧总数。
    seed_artifact(&database, "beta").await;
    let cached = server.get("/api/artifacts").await;
    cached.assert_status_ok();
    let body: Value = cached.json();
    assert_eq!(body["data"]["total"], json!(1));

    // 同步扫描路由必须在返回前失效本地扫描相关缓存与 sparse index 缓存。
    let rebuilt = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "dryRun": true }))
        .await;
    rebuilt.assert_status_ok();

    let refreshed = server.get("/api/artifacts").await;
    refreshed.assert_status_ok();
    let body: Value = refreshed.json();
    assert_eq!(body["data"]["total"], json!(2));
}
