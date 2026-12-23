//! Cargo 发布、owner、用户与认证集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

mod common;

use std::io::Write;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use cratestack_infra::entity::{artifact, cargo_crate_owner, cargo_user, crate_version};
use sea_orm::{DatabaseConnection, EntityTrait, PaginatorTrait};
use serde_json::{Value, json};

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    prepare_with(|_| {}).await
}

/// 按需调整配置后准备集成测试环境。
async fn prepare_with<F>(adjust: F) -> Option<(Arc<AppState>, DatabaseConnection)>
where
    F: FnOnce(&mut Config),
{
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 Cargo 发布集成测试", "cratestack_publish_it"),
        |config| {
            // 发布受部署模式直传开关约束，固定为 mixed 避免 auto 探测带来的不确定性。
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            adjust(config);
        },
    )
    .await?;
    Some((env.state, env.database))
}

fn server(state: Arc<AppState>) -> TestServer {
    // 真实请求一定带 Host 头，axum-test 默认不发；对外地址推导依赖它。
    let mut server =
        TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败");
    server.add_header(http::header::HOST, "localhost");
    server
}

/// 构造 Cargo publish 请求体：小端 u32 元数据长度 + JSON + 小端 u32 crate 长度 + crate 字节。
fn publish_body(metadata: &Value, crate_bytes: &[u8]) -> Vec<u8> {
    let metadata = serde_json::to_vec(metadata).expect("元数据序列化失败");
    let mut body = Vec::new();
    body.extend_from_slice(&(metadata.len() as u32).to_le_bytes());
    body.extend_from_slice(&metadata);
    body.extend_from_slice(&(crate_bytes.len() as u32).to_le_bytes());
    body.extend_from_slice(crate_bytes);
    body
}

/// 构造一个合法的 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    crate_archive_with(name, version, "")
}

/// 构造带额外 `package` 元数据的 `.crate` 包。
fn crate_archive_with(name: &str, version: &str, extra: &str) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n{extra}\n[dependencies]\nserde = \"1.0\"\n"
    );
    let mut tar_bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_bytes);
        let mut header = tar::Header::new_gnu();
        header.set_size(manifest.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(
                &mut header,
                format!("{name}-{version}/Cargo.toml"),
                manifest.as_bytes(),
            )
            .expect("写入 tar 失败");
        builder.finish().expect("结束 tar 失败");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("写入 gzip 失败");
    encoder.finish().expect("结束 gzip 失败")
}

fn metadata(name: &str, version: &str) -> Value {
    json!({
        "name": name,
        "vers": version,
        "deps": [],
        "features": {},
        "authors": [],
        "description": "测试 crate",
        "categories": ["development-tools", "not-a-category"],
        "badges": { "appveyor": { "repository": "owner/repo", "url": "http://ci.example.com/badge" } }
    })
}

async fn seed_user(database: &DatabaseConnection, username: &str, raw_token: &str) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    cargo_user::Entity::insert(cargo_user::ActiveModel {
        username: sea_orm::Set(username.to_owned()),
        token: sea_orm::Set(cratestack_cargo::hash_token(raw_token)),
        enabled: sea_orm::Set(true),
        description: sea_orm::Set(None),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        last_used_at: sea_orm::Set(None),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入 cargo 用户失败")
    .id
}

async fn seed_version(database: &DatabaseConnection, crate_name: &str, version: &str) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set(crate_name.to_owned()),
        crate_display_name: sea_orm::Set(Some(crate_name.to_owned())),
        crate_version: sea_orm::Set(version.to_owned()),
        semver_key: sea_orm::Set(Some(version.to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(None),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(16),
        sha256: sea_orm::Set("b".repeat(64)),
        file_name: sea_orm::Set(format!("{crate_name}-{version}.crate")),
        storage_path: sea_orm::Set(format!(
            "cargo/hosted/hosted/{crate_name}/{version}/{crate_name}-{version}.crate"
        )),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入 crate 版本失败")
    .id
}

/// 插入一条带 description 与 keywords 的本地版本记录。
async fn seed_version_with_metadata(
    database: &DatabaseConnection,
    crate_name: &str,
    version: &str,
    description: Option<&str>,
    keywords: Option<&str>,
) {
    let now = cratestack_common::time::now().fixed_offset();
    let keywords_json = keywords.map(|value| {
        let items: Vec<&str> = value.split(',').map(str::trim).collect();
        serde_json::to_string(&items).expect("keywords 序列化失败")
    });
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set(crate_name.to_owned()),
        crate_display_name: sea_orm::Set(Some(crate_name.to_owned())),
        crate_version: sea_orm::Set(version.to_owned()),
        semver_key: sea_orm::Set(Some(version.to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        description: sea_orm::Set(description.map(str::to_owned)),
        keywords_json: sea_orm::Set(keywords_json),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(16),
        sha256: sea_orm::Set("d".repeat(64)),
        file_name: sea_orm::Set(format!("{crate_name}-{version}.crate")),
        storage_path: sea_orm::Set(format!(
            "cargo/hosted/hosted/{crate_name}/{version}/{crate_name}-{version}.crate"
        )),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(database)
    .await
    .expect("插入 crate 版本失败");
}

/// 插入一条代理缓存版本记录（source = 4）。
async fn seed_proxy_version(database: &DatabaseConnection, crate_name: &str, version: &str) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set(crate_name.to_owned()),
        crate_display_name: sea_orm::Set(Some(crate_name.to_owned())),
        crate_version: sea_orm::Set(version.to_owned()),
        semver_key: sea_orm::Set(Some(version.to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(Some("代理缓存".to_owned())),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(8),
        sha256: sea_orm::Set("c".repeat(64)),
        file_name: sea_orm::Set(format!("{crate_name}-{version}.crate")),
        storage_path: sea_orm::Set(format!(
            "cargo/proxy-cache/hosted/crates/{crate_name}/{version}.crate"
        )),
        source: sea_orm::Set(4),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入代理缓存版本失败")
    .id
}

#[tokio::test]
async fn publish_stores_crate_and_reports_warnings() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let body = publish_body(&metadata("demo", "0.1.0"), &crate_archive("demo", "0.1.0"));
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let invalid_categories = body["warnings"]["invalid_categories"]
        .as_array()
        .expect("缺少 invalid_categories");
    assert_eq!(invalid_categories.len(), 1);
    assert_eq!(invalid_categories[0], json!("not-a-category"));
    let invalid_badges = body["warnings"]["invalid_badges"]
        .as_array()
        .expect("缺少 invalid_badges");
    assert_eq!(invalid_badges.len(), 1);
    assert_eq!(invalid_badges[0], json!("http://ci.example.com/badge"));

    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计失败");
    assert_eq!(stored, 1);
}

#[tokio::test]
async fn published_crate_downloads_back_with_relative_storage_path() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let archive = crate_archive("demo", "0.1.0");
    let body = publish_body(&metadata("demo", "0.1.0"), &archive);
    let server = server(state);
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_ok();

    // 数据库只保存相对路径，绝对路径会让下载侧的越界校验拒绝请求。
    let version = crate_version::Entity::find()
        .one(&database)
        .await
        .expect("查询 crate 版本失败")
        .expect("缺少 crate 版本记录");
    assert_relative_storage_path(&version.storage_path);
    assert_eq!(version.size_bytes, archive.len() as i64);
    let artifact = artifact::Entity::find()
        .one(&database)
        .await
        .expect("查询制品失败")
        .expect("缺少制品记录");
    assert_relative_storage_path(&artifact.storage_path);

    // 发布后的 crate 必须能按 Cargo 协议下载回来，且字节与上传一致。
    let response = server
        .get("/api/cargo/hosted/api/v1/crates/demo/0.1.0/download")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().to_vec(), archive);
}

/// 断言入库路径是存储根下的相对路径。
fn assert_relative_storage_path(path: &str) {
    assert!(!path.is_empty(), "存储路径为空");
    assert!(!path.starts_with('/'), "存储路径是绝对路径: {path}");
    assert!(
        !path.contains(":\\") && !path.contains(":/"),
        "存储路径含盘符: {path}"
    );
    assert!(
        !path.split('/').any(|segment| segment == ".."),
        "存储路径含上级目录: {path}"
    );
}

#[tokio::test]
async fn publish_is_rejected_in_intranet_mode() {
    let Some((state, _database)) = prepare_with(|config| {
        config.deployment.mode = cratestack_config::DeploymentMode::Intranet;
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let body = publish_body(&metadata("demo", "0.1.0"), &crate_archive("demo", "0.1.0"));
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    let (status, detail) = status_detail(response);
    assert_eq!(status, 400);
    assert!(detail.contains("禁止直传"), "unexpected detail: {detail}");
}

#[tokio::test]
async fn publish_rejects_metadata_mismatch() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let body = publish_body(&metadata("demo", "0.1.0"), &crate_archive("other", "0.1.0"));
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(
        body["errors"][0]["detail"],
        json!("publish 元数据与 Cargo.toml 不一致")
    );
}

#[tokio::test]
async fn publish_duplicate_version_is_rejected() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "demo", "0.1.0").await;
    let server = server(state);
    let body = publish_body(&metadata("demo", "0.1.0"), &crate_archive("demo", "0.1.0"));
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["errors"][0]["detail"], json!("crate 版本已存在"));
}

#[tokio::test]
async fn publish_rejects_truncated_body() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(vec![1u8, 0].into())
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(
        body["errors"][0]["detail"],
        json!("Cargo publish 请求体长度不完整")
    );
}

#[tokio::test]
async fn owners_are_listed_and_added() {
    // owner 变更依赖认证中间件注入的 Cargo 用户，需启用 cargo.auth。
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    seed_user(&database, "alice", "token-alice").await;
    let owner_id = seed_user(&database, "bob", "token-bob").await;
    seed_version(&database, "demo", "0.1.0").await;
    let server = server(state);

    let response = server
        .put("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-alice")
        .json(&json!({ "users": ["bob"] }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["ok"], json!(true));

    let response = server
        .get("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-alice")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let users = body["users"].as_array().expect("缺少 users");
    let logins: Vec<&str> = users
        .iter()
        .filter_map(|item| item["login"].as_str())
        .collect();
    assert_eq!(logins, vec!["alice", "bob"]);
    assert_eq!(users[1]["id"], json!(owner_id));

    let owners = cargo_crate_owner::Entity::find()
        .count(&database)
        .await
        .expect("统计失败");
    assert_eq!(owners, 2);
}

#[tokio::test]
async fn owners_require_manage_permission() {
    // owner 变更依赖认证中间件注入的 Cargo 用户，需启用 cargo.auth。
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    seed_user(&database, "alice", "token-alice").await;
    seed_user(&database, "bob", "token-bob").await;
    let _carol_id = seed_user(&database, "carol", "token-carol").await;
    seed_version(&database, "demo", "0.1.0").await;
    let server = server(state);

    let response = server
        .put("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-alice")
        .json(&json!({ "users": ["bob"] }))
        .await;
    response.assert_status_ok();

    // carol 不是 owner，无权继续管理 owner 列表。
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-carol")
        .json(&json!({ "users": ["alice"] }))
        .await;
    response.assert_status_forbidden();
    let body: Value = response.json();
    assert_eq!(
        body["errors"][0]["detail"],
        json!("当前用户无权管理该 crate 的 owner")
    );
}

#[tokio::test]
async fn owners_cannot_remove_last_owner() {
    // owner 变更依赖认证中间件注入的 Cargo 用户，需启用 cargo.auth。
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    seed_user(&database, "alice", "token-alice").await;
    seed_version(&database, "demo", "0.1.0").await;
    let server = server(state);

    let response = server
        .put("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-alice")
        .json(&json!({ "users": [] }))
        .await;
    response.assert_status_bad_request();

    let response = server
        .delete("/api/cargo/hosted/api/v1/crates/demo/owners")
        .add_header("authorization", "token-alice")
        .json(&json!({ "users": ["alice"] }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(
        body["errors"][0]["detail"],
        json!("不能删除 crate 的最后一个 owner")
    );
}

#[tokio::test]
async fn cargo_write_requires_token_when_auth_enabled() {
    let Some((state, _database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
        config.cargo.auth.login_url = String::new();
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let response = server
        .delete("/api/cargo/hosted/api/v1/crates/demo/0.1.0/yank")
        .await;
    response.assert_status_forbidden();
    assert!(
        response
            .headers()
            .get("www-authenticate")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("Cargo login_url=\""))
    );
    let body: Value = response.json();
    assert_eq!(body["errors"][0]["detail"], json!("40302"));
}

#[tokio::test]
async fn cargo_config_json_stays_public_when_auth_enabled() {
    let Some((state, _database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/cargo/hosted/config.json").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["auth-required"], json!(true));
}

#[tokio::test]
async fn current_user_requires_token() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    seed_user(&database, "alice", "token-alice").await;
    let server = server(state);

    let response = server.get("/api/cargo/hosted/api/v1/me").await;
    response.assert_status_forbidden();

    let response = server
        .get("/api/cargo/hosted/api/v1/me")
        .add_header("authorization", "token-alice")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["username"], json!("alice"));
    assert!(body.get("token").is_none());
}

#[tokio::test]
async fn admin_cargo_user_lifecycle() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);

    let response = server
        .post("/api/admin/cargo-users")
        .json(&json!({ "username": "alice", "description": "测试用户" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], json!("OK"));
    let token = body["data"]["token"]
        .as_str()
        .expect("创建用户应返回 token")
        .to_owned();
    assert_eq!(token.len(), 36);

    let response = server.get("/api/admin/cargo-users").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert!(body["data"]["items"][0].get("token").is_none());
    // 时间字段必须是 camelCase，前端页面直接读取 createdAt/updatedAt。
    assert!(body["data"]["items"][0]["createdAt"].is_string());
    assert!(body["data"]["items"][0]["updatedAt"].is_string());
    assert!(body["data"]["items"][0].get("created_at").is_none());

    let response = server
        .post("/api/admin/cargo-users/alice/regenerate-token")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let rotated = body["data"]["token"]
        .as_str()
        .expect("重置应返回新 token")
        .to_owned();
    assert_ne!(rotated, token);

    let response = server.put("/api/admin/cargo-users/alice/disable").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"], json!("用户已禁用"));

    let response = server
        .patch("/api/admin/cargo-users/alice")
        .json(&json!({ "description": "已更新" }))
        .await;
    response.assert_status_ok();

    let response = server.delete("/api/admin/cargo-users/alice").await;
    response.assert_status_ok();

    let response = server.get("/api/admin/cargo-users/alice").await;
    response.assert_status_not_found();
}

#[tokio::test]
async fn admin_cargo_user_rejects_duplicate_and_invalid_username() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .post("/api/admin/cargo-users")
        .json(&json!({ "username": "alice" }))
        .await;
    response.assert_status_ok();

    let response = server
        .post("/api/admin/cargo-users")
        .json(&json!({ "username": "alice" }))
        .await;
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], json!("40901"));

    let response = server
        .post("/api/admin/cargo-users")
        .json(&json!({ "username": "a" }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["message"], json!("用户名长度必须在 3-128 之间"));
}

#[tokio::test]
async fn search_merges_proxy_cache_when_index_merge_enabled() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "serde", "1.0.0").await;
    seed_version(&database, "serde", "1.0.1").await;
    seed_proxy_version(&database, "serde", "9.9.9").await;
    let server = server(state);

    // 索引合并开启（默认）：本地检索与稀疏索引同口径，代理缓存行参与检索。
    let response = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["meta"]["total"], json!(1));
    assert_eq!(body["crates"][0]["name"], json!("serde"));
    assert_eq!(body["crates"][0]["max_version"], json!("9.9.9"));

    let response = server
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=ser")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["crates"][0]["max_version"], json!("9.9.9"));
}

/// 关闭索引合并时，本地检索恢复为只查本地行，代理缓存行不参与。
#[tokio::test]
async fn search_excludes_proxy_cache_when_index_merge_disabled() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.merge.proxy_index_enabled = false;
    })
    .await
    else {
        return;
    };
    seed_version(&database, "serde", "1.0.0").await;
    seed_version(&database, "serde", "1.0.1").await;
    seed_proxy_version(&database, "serde", "9.9.9").await;
    let server = server(state);

    let response = server.get("/api/cargo/hosted/api/v1/crates?q=ser").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["meta"]["total"], json!(1));
    assert_eq!(body["crates"][0]["max_version"], json!("1.0.1"));

    // 代理检索不受索引合并开关影响。
    let response = server
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=ser")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["crates"][0]["max_version"], json!("9.9.9"));
}

/// 检索关键字里的 `%` 与 `_` 按字面量匹配，不再被当成 LIKE 通配符。
#[tokio::test]
async fn search_escapes_like_wildcards() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "serde", "1.0.0").await;
    let server = server(state);

    for keyword in ["%25", "_"] {
        let response = server
            .get(&format!("/api/cargo/hosted/api/v1/crates?q={keyword}"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        assert_eq!(
            body["meta"]["total"],
            json!(0),
            "关键字 {keyword} 不应匹配任何 crate"
        );
        assert_eq!(body["crates"].as_array().map(Vec::len), Some(0));
    }

    // 版本列表接口同样转义。
    let response = server.get("/api/cargo/hosted/versions?keyword=%25").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(0));
}

/// 检索同时命中 description 与 keywords。
#[tokio::test]
async fn search_matches_description_and_keywords() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version_with_metadata(
        &database,
        "probe",
        "0.1.0",
        Some("retrieving random data"),
        Some("rng, entropy"),
    )
    .await;
    seed_version(&database, "serde", "1.0.0").await;
    let server = server(state);

    for keyword in ["random", "entropy"] {
        let response = server
            .get(&format!("/api/cargo/hosted/api/v1/crates?q={keyword}"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        assert_eq!(body["meta"]["total"], json!(1), "关键字 {keyword}");
        assert_eq!(body["crates"][0]["name"], json!("probe"));
    }
}

/// 查询串无法反序列化时返回 Cargo 原生错误体而不是纯文本 400。
#[tokio::test]
async fn search_rejects_malformed_query_with_cargo_error_body() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);

    let response = server
        .get("/api/cargo/hosted/api/v1/crates?per_page=abc")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("错误体必须含 errors[0].detail");
    assert_eq!(detail, "查询参数无法解析", "错误详情应为稳定提示: {detail}");

    let response = server
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?per_page=abc")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert!(body["errors"][0]["detail"].is_string());
}

#[tokio::test]
async fn search_versions_filters_by_keyword() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_version(&database, "serde", "1.0.0").await;
    seed_version(&database, "tokio", "1.2.3").await;
    let server = server(state);

    let response = server.get("/api/cargo/hosted/versions?keyword=tok").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["total"], json!(1));
    assert_eq!(body["data"]["items"][0]["crateName"], json!("tokio"));
    assert_eq!(body["data"]["items"][0]["crateVersion"], json!("1.2.3"));
}

#[tokio::test]
async fn proxy_config_points_at_proxy_api() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/cargo/hosted/proxy/config.json").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["api"],
        json!("http://localhost/api/cargo/hosted/proxy-api")
    );
    assert_eq!(
        body["dl"],
        json!("http://localhost/api/cargo/hosted/proxy-api/v1/crates/{crate}/{version}/download")
    );
}

#[tokio::test]
async fn publish_records_presentation_metadata_and_counts_downloads() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let extra = "license = \"MIT OR Apache-2.0\"\nlicense-file = \"LICENSE\"\nreadme = \"README.md\"\ndocumentation = \"https://docs.rs/demo\"\nhomepage = \"https://example.com/demo\"\nrepository = \"https://example.com/demo.git\"\nkeywords = [\"demo\"]\ncategories = [\"development-tools\"]\n";
    let archive = crate_archive_with("demo", "0.1.0", extra);
    let body = publish_body(&metadata("demo", "0.1.0"), &archive);
    let server = server(state);
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_ok();

    let version = crate_version::Entity::find()
        .one(&database)
        .await
        .expect("查询 crate 版本失败")
        .expect("缺少 crate 版本记录");
    assert_eq!(version.license.as_deref(), Some("MIT OR Apache-2.0"));
    assert_eq!(version.license_file.as_deref(), Some("LICENSE"));
    assert_eq!(version.readme.as_deref(), Some("README.md"));
    assert_eq!(
        version.documentation.as_deref(),
        Some("https://docs.rs/demo")
    );
    assert_eq!(
        version.homepage.as_deref(),
        Some("https://example.com/demo")
    );
    assert_eq!(
        version.repository.as_deref(),
        Some("https://example.com/demo.git")
    );
    assert_eq!(version.keywords_json.as_deref(), Some("[\"demo\"]"));
    assert_eq!(
        version.categories_json.as_deref(),
        Some("[\"development-tools\"]")
    );
    assert_eq!(version.downloads, 0);
    assert!(version.last_downloaded_at.is_none());

    // 下载成功后异步累加计数，轮询等待避免依赖调度时序。
    let response = server
        .get("/api/cargo/hosted/api/v1/crates/demo/0.1.0/download")
        .await;
    response.assert_status_ok();
    let mut counted = 0;
    for _ in 0..100 {
        let found = crate_version::Entity::find()
            .one(&database)
            .await
            .expect("查询 crate 版本失败")
            .expect("缺少 crate 版本记录");
        if found.downloads >= 1 {
            assert!(found.last_downloaded_at.is_some());
            counted = found.downloads;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(counted, 1, "下载计数未累加");

    let response = server.get("/api/cargo/hosted/versions").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["data"]["items"][0]["license"],
        json!("MIT OR Apache-2.0")
    );
    assert_eq!(body["data"]["items"][0]["downloads"], json!(1));
    assert_eq!(body["data"]["items"][0]["keywords"][0], json!("demo"));
}

/// 将 Cargo 错误响应转换成便于断言的状态码与 detail。
fn status_detail(response: axum_test::TestResponse) -> (u16, String) {
    let status = response.status_code().as_u16();
    let body: Value = response.json();
    let detail = body["errors"][0]["detail"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (status, detail)
}

/// 并发发布一个新 crate 的两个版本：两个请求都必须成功，owner 只登记一条。
///
/// 回归缺陷 1：两个事务同时读到空 owner 列表并各自插入同一发布者，
/// 唯一键冲突曾让其中一个版本回滚成 500。
#[tokio::test]
async fn concurrent_publish_of_new_crate_versions_succeeds() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.auth.enabled = true;
    })
    .await
    else {
        return;
    };
    seed_user(&database, "alice", "token-alice").await;
    // 直接在测试运行时上 spawn，多个请求并发落库。
    let outcomes = {
        let mut tasks = Vec::new();
        for version in ["0.1.0", "0.2.0"] {
            let state = Arc::clone(&state);
            let body = publish_body(&metadata("demo", version), &crate_archive("demo", version));
            tasks.push(tokio::spawn(async move {
                let server = server(state);
                let response = server
                    .put("/api/cargo/hosted/api/v1/crates/new")
                    .add_header("authorization", "token-alice")
                    .content_type("application/octet-stream")
                    .bytes(body.into())
                    .await;
                status_detail(response)
            }));
        }
        let mut outcomes = Vec::new();
        for task in tasks {
            outcomes.push(task.await.expect("发布任务失败"));
        }
        outcomes
    };
    assert!(
        outcomes.iter().all(|(status, _)| *status == 200),
        "并发发布出现非 200 响应：{outcomes:?}"
    );
    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 2, "两个版本都应入库");
    let owners = cargo_crate_owner::Entity::find()
        .count(&database)
        .await
        .expect("统计 owner 失败");
    assert_eq!(owners, 1, "owner 只能登记一条");
}

/// 并发发布同一版本：至多一个成功，其余必须返回 409 CrateVersionExists。
///
/// 回归缺陷 2：唯一索引兜底冲突曾因不识别 SQLite 的
/// `UNIQUE constraint failed` 而被映射成 500。
#[tokio::test]
async fn concurrent_publish_of_same_version_returns_conflict() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    // 直接在测试运行时上 spawn，4 个请求竞争同一版本。
    let outcomes = {
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let state = Arc::clone(&state);
            let body = publish_body(&metadata("demo", "0.1.0"), &crate_archive("demo", "0.1.0"));
            tasks.push(tokio::spawn(async move {
                let server = server(state);
                let response = server
                    .put("/api/cargo/hosted/api/v1/crates/new")
                    .content_type("application/octet-stream")
                    .bytes(body.into())
                    .await;
                status_detail(response)
            }));
        }
        let mut outcomes = Vec::new();
        for task in tasks {
            outcomes.push(task.await.expect("发布任务失败"));
        }
        outcomes
    };
    assert_eq!(
        outcomes.iter().filter(|(status, _)| *status == 200).count(),
        1,
        "并发发布同一版本应恰好成功一次：{outcomes:?}"
    );
    for (status, detail) in &outcomes {
        assert!(
            *status == 200 || (*status == 409 && detail == "crate 版本已存在"),
            "重复版本应返回 409 CrateVersionExists：{outcomes:?}"
        );
    }
    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 1, "同一版本只能入库一次");
}

/// 许可证过滤：表达式不满足允许清单时拒绝发布，返回 422。
#[tokio::test]
async fn publish_rejects_license_outside_allow_list() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.governance.license_filter_enabled = true;
        config.cargo.governance.license_allowed = vec!["MIT".to_owned()];
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let body = publish_body(
        &metadata("demo", "0.1.0"),
        &crate_archive_with("demo", "0.1.0", "license = \"GPL-3.0-only\"\n"),
    );
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_unprocessable_entity();
    let body: Value = response.json();
    let detail = body["errors"][0]["detail"].as_str().expect("缺少错误详情");
    assert!(detail.contains("GPL-3.0-only"), "{detail}");
    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计失败");
    assert_eq!(stored, 0);
}

/// 许可证过滤：允许清单命中时可正常发布。
#[tokio::test]
async fn publish_accepts_license_in_allow_list() {
    let Some((state, _database)) = prepare_with(|config| {
        config.cargo.governance.license_filter_enabled = true;
        config.cargo.governance.license_allowed = vec!["Apache-2.0".to_owned()];
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let body = publish_body(
        &metadata("demo", "0.1.0"),
        &crate_archive_with("demo", "0.1.0", "license = \"MIT OR Apache-2.0\"\n"),
    );
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_ok();
}

/// 许可证过滤：豁免 crate 即使许可证不被允许也放行。
#[tokio::test]
async fn publish_exempt_crate_skips_license_filter() {
    let Some((state, _database)) = prepare_with(|config| {
        config.cargo.governance.license_filter_enabled = true;
        config.cargo.governance.license_allowed = vec!["MIT".to_owned()];
        config.cargo.governance.license_exempt_crates = vec!["demo".to_owned()];
    })
    .await
    else {
        return;
    };
    let server = server(state);
    let body = publish_body(
        &metadata("demo", "0.1.0"),
        &crate_archive_with("demo", "0.1.0", "license = \"GPL-3.0-only\"\n"),
    );
    let response = server
        .put("/api/cargo/hosted/api/v1/crates/new")
        .content_type("application/octet-stream")
        .bytes(body.into())
        .await;
    response.assert_status_ok();
}
