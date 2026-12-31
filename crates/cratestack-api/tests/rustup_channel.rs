//! rustup channel 指针集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

/// 用配置里的 root 账号登录并返回会话 Cookie 的原始值（name=value）。
async fn login_cookie(server: &TestServer) -> String {
    let response = server
        .post("/api/admin/session")
        .json(&serde_json::json!({ "username": "root", "password": "root-pass" }))
        .await;
    response.assert_status_ok();
    response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{
    rustup_channel_pointer, rustup_package_file, rustup_snapshot, rustup_sync_task,
};
use cratestack_infra::storage::LocalStorage;
use cratestack_rustup::RustupArtifactRegistryService;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup channel 集成测试",
            "cratestack_rustup_channel_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 最小 channel manifest，含一个 xz 下载地址。
fn manifest_text() -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str("xz_hash = \"");
    text.push_str(&"a".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text
}

/// 写入 manifest 与包文件，返回 manifest 相对路径。
fn write_snapshot_files(root: &std::path::Path, body: &str, package: &[u8]) -> (String, String) {
    let manifest_relative = "rustup/dist-cache/2024-06-13/channel-rust-stable.toml".to_owned();
    let package_relative =
        "rustup/dist-cache/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned();
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, body).expect("写入 manifest 失败");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, package).expect("写入包文件失败");
    (manifest_relative, package_relative)
}

/// 插入快照与一个可用包文件。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    status: i32,
    package_status: i32,
    version: &str,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let body = manifest_text();
    let package = b"fake-rust-package";
    let (manifest_relative, package_relative) = write_snapshot_files(root, &body, package);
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
        manifest_path: Set(Some(manifest_relative)),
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
        file_name: Set("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned()),
        upstream_url: Set("https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz".to_owned()),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(package)))),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(package_status),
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

/// 覆盖最小安装闭包的 manifest。
fn scoped_manifest_text() -> String {
    let mut text = String::new();
    for package in ["rust", "rustc", "cargo", "rust-std", "rust-docs"] {
        text.push_str(&format!(
            "[pkg.{package}]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n"
        ));
        text.push_str(&format!(
            "[pkg.{package}.target.x86_64-unknown-linux-gnu]\navailable = true\n"
        ));
        if package == "rust" {
            text.push_str(
                "extensions = [\n  { pkg = \"enzyme-preview\", target = \"x86_64-unknown-linux-gnu\" },\n  { pkg = \"offload-preview\", target = \"x86_64-unknown-linux-gnu\" },\n]\n",
            );
        }
        text.push_str(&format!(
            "xz_url = \"https://static.rust-lang.org/dist/2024-06-13/{package}-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n"
        ));
        text.push_str(&format!(
            "xz_hash = \"{}\"\nxz_size = 1234\n",
            "b".repeat(64)
        ));
    }
    text.push_str(
        "[pkg.rust.target.aarch64-unknown-linux-gnu]\navailable = true\nxz_url = \"https://static.rust-lang.org/dist/2024-06-13/rust-1.79.0-aarch64-unknown-linux-gnu.tar.xz\"\nxz_hash = \"",
    );
    text.push_str(&"b".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text.push_str("[pkg.enzyme-preview]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.enzyme-preview.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("[pkg.offload-preview]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.offload-preview.target.x86_64-unknown-linux-gnu]\navailable = false\n");
    text.push_str("[renames.enzyme]\nto = \"enzyme-preview\"\n");
    text.push_str("[renames.offload]\nto = \"offload-preview\"\n");
    text.push_str("[profiles]\nminimal = [\"rust\", \"rustc\", \"cargo\", \"rust-std\"]\ndefault = [\"rust\", \"rustc\", \"cargo\", \"rust-std\", \"rust-docs\"]\n");
    text
}

/// 写入带 4 个已选闭包包文件、1 个未选未完成包文件的快照。
async fn seed_scoped_snapshot(database: &DatabaseConnection, root: &std::path::Path) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let manifest_relative = "rustup/dist-cache/2024-06-13/channel-rust-stable.toml".to_owned();
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, scoped_manifest_text()).expect("写入 manifest 失败");
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some("1.79.0".to_owned())),
        version: Set("1.79.0".to_owned()),
        version_key: Set(Some("1.79.0".to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(2),
        status: Set(3),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(5),
        downloaded_files: Set(4),
        failed_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        manifest_path: Set(Some(manifest_relative)),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入快照失败");
    let packages = [
        ("rust", true, 3),
        ("rustc", true, 3),
        ("cargo", true, 3),
        ("rust-std", true, 3),
        ("rust-docs", false, 1),
    ];
    for (package, selected, status) in packages {
        let file_name = format!("{package}-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
        let package_relative = format!("rustup/dist-cache/2024-06-13/{file_name}");
        let package_path = root.join(&package_relative);
        std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
        let bytes = format!("package-{package}").into_bytes();
        std::fs::write(&package_path, &bytes).expect("写入包文件失败");
        rustup_package_file::ActiveModel {
            snapshot_id: Set(snapshot.id),
            package_name: Set(package.to_owned()),
            component_kind: Set("package".to_owned()),
            host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
            target_triple: Set(None),
            file_name: Set(file_name),
            upstream_url: Set(format!(
                "https://static.rust-lang.org/dist/2024-06-13/{package}-1.79.0-x86_64-unknown-linux-gnu.tar.xz"
            )),
            storage_path: Set(Some(package_relative)),
            sha256: Set(Some(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
                &bytes,
            )))),
            size_bytes: Set(bytes.len() as i64),
            available: Set(true),
            selected: Set(selected),
            status: Set(status),
            retry_count: Set(0),
            error_message: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(database)
        .await
        .expect("插入包文件失败");
    }
    snapshot.id
}

/// 插入指定状态的同步任务。
async fn insert_sync_task(database: &DatabaseConnection, snapshot_id: i64, status: i32) {
    let now = cratestack_common::time::now().fixed_offset();
    rustup_sync_task::ActiveModel {
        snapshot_id: Set(Some(snapshot_id)),
        requested_version: Set("1.79.0".to_owned()),
        resolved_version: Set(Some("1.79.0".to_owned())),
        sync_mode: Set(2),
        include_rustup: Set(false),
        status: Set(status),
        phase: Set(3),
        proxy_selection_mode: Set(0),
        total_files: Set(4),
        finished_files: Set(0),
        failed_files: Set(0),
        skipped_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        pause_requested: Set(false),
        stop_requested: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入同步任务失败");
}

#[tokio::test]
async fn promote_snapshot_creates_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let server = server(state);
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "description": "首次提升" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["channel"], "stable");
    assert_eq!(body["data"]["snapshotId"], json!(snapshot_id));
    assert_eq!(body["data"]["status"], json!(4));
    assert_eq!(body["data"]["description"], "首次提升");

    let list = server.get("/api/rustup/channels?page=1&size=20").await;
    list.assert_status_ok();
    let body: Value = list.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["items"][0]["channel"], json!("stable"));
    assert_eq!(body["data"]["hasNext"], json!(false));
}

#[tokio::test]
async fn promote_rejects_unsupported_channel() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "nightly-x86" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40008");
}

#[tokio::test]
async fn promote_rejects_missing_snapshot() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/rustup/channels/9999/promote")
        .json(&json!({ "channel": "beta" }))
        .await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}

#[tokio::test]
async fn promote_rejects_incomplete_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 1, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("快照不完整"))
    );
}

#[tokio::test]
async fn promote_rejects_failed_snapshot() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 4, 3, "1.79.0").await;
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40008");
}

#[tokio::test]
async fn promoting_second_snapshot_replaces_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let first = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let second = seed_snapshot(&database, &root, 3, 3, "1.80.0").await;
    let server = server(state.clone());
    let response = server
        .post(&format!("/api/rustup/channels/{first}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
    let response = server
        .post(&format!("/api/rustup/channels/{second}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["version"], "1.80.0");

    let pointers = rustup_channel_pointer::Entity::find()
        .all(&database)
        .await
        .expect("查询指针失败");
    assert_eq!(pointers.len(), 1);
    assert_eq!(pointers[0].snapshot_id, second);

    let first_snapshot = rustup_snapshot::Entity::find_by_id(first)
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照存在");
    assert_eq!(first_snapshot.promoted_channel, None);
    assert_eq!(first_snapshot.release_status, Some(3));
}

#[tokio::test]
async fn concurrent_first_promotions_keep_single_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let first = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let second = seed_snapshot(&database, &root, 3, 3, "1.80.0").await;
    let server = server(state);
    let first_path = format!("/api/rustup/channels/{first}/promote");
    let second_path = format!("/api/rustup/channels/{second}/promote");
    let (first_response, second_response) = tokio::join!(
        server
            .post(&first_path)
            .json(&json!({ "channel": "stable" })),
        server
            .post(&second_path)
            .json(&json!({ "channel": "stable" }))
    );
    first_response.assert_status_ok();
    second_response.assert_status_ok();

    let pointers = rustup_channel_pointer::Entity::find()
        .all(&database)
        .await
        .expect("查询指针失败");
    assert_eq!(pointers.len(), 1);
    let winner = pointers[0].snapshot_id;
    assert!(winner == first || winner == second);
    let winner_snapshot = rustup_snapshot::Entity::find_by_id(winner)
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照存在");
    assert_eq!(winner_snapshot.promoted_channel.as_deref(), Some("stable"));
    let loser = if winner == first { second } else { first };
    let loser_snapshot = rustup_snapshot::Entity::find_by_id(loser)
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照存在");
    assert_eq!(loser_snapshot.promoted_channel, None);
}

#[tokio::test]
async fn promote_requires_admin_login_when_enabled() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let mut config = (*state.config()).clone();
    config.admin.auth.enabled = true;
    config.admin.auth.session_secret = "test-session-secret-0123456789abcdef".to_owned();
    config.admin.auth.username = "root".to_owned();
    config.admin.auth.password = "root-pass".to_owned();
    let state = AppState::with_database(config, database);
    let server = server(state);
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_unauthorized();
    let body: Value = response.json();
    assert_eq!(body["code"], "40101");

    let cookie = login_cookie(&server).await;
    let response = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .add_header("cookie", cookie.as_str())
        .json(&json!({ "channel": "stable" }))
        .await;
    response.assert_status_ok();
}

#[tokio::test]
async fn promoted_channel_manifest_checksum_matches_manifest() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let server = server(state);
    let promote = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    promote.assert_status_ok();

    let manifest = server
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    manifest.assert_status_ok();
    let manifest_bytes = manifest.as_bytes().to_vec();
    let manifest_text = String::from_utf8(manifest_bytes.clone()).expect("manifest 是 UTF-8");
    assert!(!manifest_text.contains("static.rust-lang.org/dist/2024-06-13"));

    let checksum = server
        .get("/api/rustup/dist/channel-rust-stable.toml.sha256")
        .await;
    checksum.assert_status_ok();
    let checksum_text = checksum.text();
    let expected_hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&manifest_bytes));
    assert_eq!(
        checksum_text,
        format!("{expected_hash}  channel-rust-stable.toml\n")
    );
}

#[tokio::test]
async fn promoted_channel_without_manifest_path_falls_back_upstream() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let server = server(state);
    let promote = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    promote.assert_status_ok();
    rustup_channel_pointer::Entity::update_many()
        .col_expr(
            rustup_channel_pointer::Column::ManifestPath,
            sea_orm::sea_query::Expr::value(Option::<String>::None),
        )
        .filter(rustup_channel_pointer::Column::Channel.eq("stable"))
        .exec(&database)
        .await
        .expect("清空 manifest_path 失败");

    let checksum = server
        .get("/api/rustup/dist/channel-rust-stable.toml.sha256")
        .await;
    // 指针缺 manifest_path 时退回上游，上游未配置 ⇒ 400 且错误码可解释。
    checksum.assert_status_bad_request();
    let body: Value = checksum.json();
    assert_eq!(body["code"], "40004");
}

#[tokio::test]
async fn selected_scope_promotion_ignores_unselected_files_and_freezes_manifest() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_scoped_snapshot(&database, &root).await;
    let server = server(state);

    // 默认完整范围仍要求全部文件完成，精确报错给出数量与前几个文件名。
    let full = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable" }))
        .await;
    full.assert_status_conflict();
    let body: Value = full.json();
    assert_eq!(body["code"], "40901");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("rust-docs") && message.contains("5"))
    );

    // 活动同步任务未结束时不能提升范围。
    insert_sync_task(&database, snapshot_id, 2).await;
    let active = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "scopeKind": 1 }))
        .await;
    active.assert_status_conflict();
    let body: Value = active.json();
    assert_eq!(body["code"], "40901");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("同步任务"))
    );
    rustup_sync_task::Entity::update_many()
        .col_expr(
            rustup_sync_task::Column::Status,
            sea_orm::sea_query::Expr::value(9),
        )
        .filter(rustup_sync_task::Column::SnapshotId.eq(snapshot_id))
        .exec(&database)
        .await
        .expect("结束同步任务失败");

    let promoted = server
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "scopeKind": 1 }))
        .await;
    promoted.assert_status_ok();
    let body: Value = promoted.json();
    assert_eq!(body["data"]["scopeKind"], json!(1));
    assert_eq!(body["data"]["scopeFileCount"], json!(4));
    let manifest_path = body["data"]["manifestPath"]
        .as_str()
        .expect("派生 manifest 路径")
        .to_owned();
    assert!(manifest_path.starts_with("rustup/channel-scopes/"));
    assert!(
        root.join(&manifest_path).is_file(),
        "派生 manifest 应写入存储"
    );
    let checksum_relative = format!("{manifest_path}.sha256");
    let checksum_text =
        std::fs::read_to_string(root.join(&checksum_relative)).expect("派生 manifest 校验文件");
    let expected_derived_hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
        std::fs::read(root.join(&manifest_path)).expect("派生 manifest"),
    ));
    assert!(checksum_text.starts_with(&expected_derived_hash));

    let manifest = server
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    manifest.assert_status_ok();
    let text = manifest.text();
    assert!(text.contains("pkg.rust"));
    assert!(text.contains("pkg.rust-std"));
    // 选中平台上的全部组件都保留元数据（含未缓存/未选中的 rust-docs、enzyme-preview），
    // 客户端可按需执行 `rustup component add` 并回源缓存；只裁剪未选中平台。
    assert!(text.contains("rust-docs"));
    assert!(!text.contains("aarch64-unknown-linux-gnu"));
    assert!(text.contains("enzyme-preview"));
    assert!(text.contains("renames.enzyme"));
    assert!(text.contains("offload-preview"));
    assert!(text.contains("renames.offload"));

    // 修改原始 manifest 不应改变已提升指针的输出：派生文件冻结了范围。
    let snapshot_manifest = root.join("rustup/dist-cache/2024-06-13/channel-rust-stable.toml");
    std::fs::write(&snapshot_manifest, "# changed-after-promotion\n").expect("改写快照 manifest");
    let frozen = server
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    frozen.assert_status_ok();
    assert!(!frozen.text().contains("changed-after-promotion"));
}

#[tokio::test]
async fn selected_scope_promotion_rejects_missing_install_closure() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_scoped_snapshot(&database, &root).await;
    // 只留下 rust 包被选中，缺失 rustc/cargo/rust-std 闭包。
    rustup_package_file::Entity::update_many()
        .col_expr(
            rustup_package_file::Column::Selected,
            sea_orm::sea_query::Expr::value(false),
        )
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::PackageName.is_in(["rustc", "cargo", "rust-std"]))
        .exec(&database)
        .await
        .expect("清理闭包选择失败");
    let response = server(state)
        .post(&format!("/api/rustup/channels/{snapshot_id}/promote"))
        .json(&json!({ "channel": "stable", "scopeKind": 1 }))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("闭包"))
    );
}

#[tokio::test]
async fn refresh_snapshot_counters_uses_selected_scope() {
    let Some((_state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_scoped_snapshot(&database, &root).await;
    let mut snapshot: rustup_snapshot::ActiveModel =
        rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&database)
            .await
            .expect("查询快照")
            .expect("快照存在")
            .into();
    snapshot.status = Set(4);
    snapshot.error_message = Set(Some("旧的部分失败".to_owned()));
    snapshot.update(&database).await.expect("更新快照状态");
    let mut unselected: rustup_package_file::ActiveModel = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::PackageName.eq("rust-docs"))
        .one(&database)
        .await
        .expect("查询未选中文件")
        .expect("文件存在")
        .into();
    unselected.status = Set(4);
    unselected
        .update(&database)
        .await
        .expect("标记未选中文件失败");

    let registry = RustupArtifactRegistryService::new(
        database.clone(),
        LocalStorage::new(root.clone(), false),
    );
    registry
        .refresh_snapshot_counters(snapshot_id)
        .await
        .expect("刷新快照统计");
    let refreshed = rustup_snapshot::Entity::find_by_id(snapshot_id)
        .one(&database)
        .await
        .expect("查询快照")
        .expect("快照存在");
    assert_eq!(refreshed.status, 3, "未选中的旧失败行不应把快照拖成失败");
    assert_eq!(refreshed.failed_files, 0);
    assert_eq!(refreshed.total_files, 4, "仅统计选中范围");
    assert_eq!(refreshed.downloaded_files, 4);
    assert!(refreshed.total_bytes > 0);
    assert_eq!(refreshed.downloaded_bytes, refreshed.total_bytes);
    assert_eq!(refreshed.release_status, Some(3));
    assert_eq!(refreshed.error_message, None);

    let mut selected_failed: rustup_package_file::ActiveModel = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::PackageName.eq("cargo"))
        .one(&database)
        .await
        .expect("查询选中文件")
        .expect("文件存在")
        .into();
    selected_failed.status = Set(4);
    selected_failed
        .update(&database)
        .await
        .expect("标记选中文件失败");
    registry
        .refresh_snapshot_counters(snapshot_id)
        .await
        .expect("刷新快照统计");
    let failed_snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
        .one(&database)
        .await
        .expect("查询快照")
        .expect("快照存在");
    assert_eq!(failed_snapshot.status, 4, "选中范围内失败应使快照失败");
    assert_eq!(failed_snapshot.failed_files, 1);
    assert_eq!(failed_snapshot.total_files, 4);
    assert_eq!(failed_snapshot.downloaded_files, 3);
}
