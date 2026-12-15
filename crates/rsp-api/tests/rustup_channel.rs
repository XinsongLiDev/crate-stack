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
use rsp_api::AppState;
use rsp_infra::entity::{rustup_channel_pointer, rustup_package_file, rustup_snapshot};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup channel 集成测试", "rsp_rustup_channel_it"),
        |config| {
            config.deployment.mode = rsp_config::DeploymentMode::Mixed;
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
    let now = chrono::Utc::now().fixed_offset();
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
async fn promote_requires_admin_login_when_enabled() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, 3, 3, "1.79.0").await;
    let mut config = (*state.config()).clone();
    config.admin.auth.enabled = true;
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
