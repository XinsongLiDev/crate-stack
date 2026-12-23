//! 代理仓库域集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过代理域集成测试",
        "cratestack_proxy_it",
    ))
    .await?;
    Some((env.state, env.database))
}

/// 插入本地仓库并返回 ID。
async fn seed_repository(database: &DatabaseConnection, code: &str, kind: i32) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("仓库 {code}")),
        kind: Set(kind),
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

/// 插入代理仓库并返回 ID。
async fn seed_proxy(database: &DatabaseConnection, code: &str, protocol_type: i32) -> i64 {
    // 测试夹具直接写库，这里的 `protocol_type` 是「唯一协议 code」的简写。
    let now = cratestack_common::time::now().fixed_offset();
    proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("代理 {code}")),
        protocol_types: Set(protocol_type.to_string()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理仓库失败")
    .id
}

/// 插入代理绑定并返回 ID。
async fn seed_binding(
    database: &DatabaseConnection,
    repository_id: i64,
    proxy_repository_id: i64,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_id),
        proxy_repository_id: Set(proxy_repository_id),
        priority: Set(10),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入绑定失败")
    .id
}

#[tokio::test]
async fn list_returns_empty_page() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .get("/api/proxy-repositories?page=1&size=20")
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["total"], 0);
    assert_eq!(body["data"]["hasNext"], false);
}

#[tokio::test]
async fn create_requires_upstream_url() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/proxy-repositories")
        .json(&json!({
            "code": "mirror",
            "name": "镜像",
            "protocolTypes": [1],
            "enabled": true
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40004");
}

#[tokio::test]
async fn create_with_urls_returns_view() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/proxy-repositories")
        .json(&json!({
            "code": " Mirror ",
            "name": " 镜像 ",
            "protocolTypes": [1],
            "cargoIndexUrl": "https://mirror.local/index/",
            "cargoCratesUrl": "https://mirror.local/api/v1/crates",
            "enabled": true
        }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["code"], "mirror");
    assert_eq!(body["data"]["name"], "镜像");
    assert_eq!(body["data"]["protocolTypes"], json!([1]));
    assert_eq!(body["data"]["connectTimeoutMs"], 10000);
    assert_eq!(body["data"]["retryCount"], 1);
    assert_eq!(body["data"]["maxConcurrentDownloads"], 64);
    assert_eq!(body["data"]["tlsVerify"], true);
}

#[tokio::test]
async fn create_duplicate_code_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let payload = json!({
        "code": "mirror",
        "name": "镜像",
        "protocolTypes": [1],
        "cargoIndexUrl": "https://mirror.local/index/",
        "enabled": true
    });
    server
        .post("/api/proxy-repositories")
        .json(&payload)
        .await
        .assert_status_ok();
    let response = server.post("/api/proxy-repositories").json(&payload).await;
    // PROXY_REPOSITORY_CODE_EXISTS 为 409。
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
}

#[tokio::test]
async fn update_protocol_conflicts_with_binding() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let repository_id = seed_repository(&database, "hosted", 1).await;
    let proxy_id = seed_proxy(&database, "crates-io", 1).await;
    seed_binding(&database, repository_id, proxy_id).await;

    let response = server(state)
        .put(&format!("/api/proxy-repositories/{proxy_id}"))
        .json(&json!({
            "name": "crates.io",
            "protocolTypes": [2],
            "rustupDistUrl": "https://static.rust-lang.org",
            "enabled": true
        }))
        .await;
    // PROXY_REPOSITORY_PROTOCOL_MISMATCH 为 409。
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40905");
}

#[tokio::test]
async fn presets_are_listed() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/proxy-repositories/presets").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let presets = body["data"].as_array().expect("预设应为数组");
    assert_eq!(presets.len(), 13);
    assert_eq!(presets[0]["id"], "rsproxy");
    assert_eq!(presets[0]["baseUrl"], "https://rsproxy.cn");
    assert_eq!(presets[0]["protocolTypes"], json!([1, 2]));
    let huawei = presets
        .iter()
        .find(|item| item["id"] == "huawei")
        .expect("内置预设应包含 huawei");
    let warnings = huawei["warnings"].as_array().expect("预设应回吐限制说明");
    assert!(!warnings.is_empty(), "huawei 的制品覆盖不全必须给出警告");
}

#[tokio::test]
async fn discover_uses_preset_without_network() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/proxy-repositories/discover")
        .json(&json!({ "url": "https://rsproxy.cn/index/" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["upstreamBaseUrl"], "https://rsproxy.cn");
    assert_eq!(body["data"]["source"], 1);
    assert_eq!(body["data"]["confidence"], 1);
    assert_eq!(body["data"]["endpoints"].as_array().map(Vec::len), Some(4));
}

/// 写入外部预设文件并返回其路径。
fn write_external_presets(name: &str, body: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "cratestack-proxy-presets-{}-{name}.toml",
        std::process::id()
    ));
    std::fs::write(&path, body).expect("写入外部预设文件失败");
    path
}

const EXTERNAL_PRESETS: &str = r#"
[[presets]]
id = "internal"
name = "内网镜像"
hosts = ["mirror.internal.example"]
cargo_index_url = "{origin}/crates.io-index/"
cargo_crates_url = "{origin}/api/v1/crates"
rustup_dist_url = "{origin}/rustup"
rustup_update_url = "{origin}/rustup/rustup"
warnings = ["内网镜像由运维维护"]
"#;

#[tokio::test]
async fn external_presets_replace_builtin_presets() {
    let path = write_external_presets("replace", EXTERNAL_PRESETS);
    let mut config = Config::default();
    config.proxy.presets.external_path = path.display().to_string();
    let state = cratestack_api::install_proxy_presets(AppState::new(config))
        .await
        .expect("外部预设应加载成功");

    let response = server(state).get("/api/proxy-repositories/presets").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let presets = body["data"].as_array().expect("预设应为数组");
    assert_eq!(presets.len(), 1);
    assert_eq!(presets[0]["id"], "internal");
    assert_eq!(presets[0]["baseUrl"], "https://mirror.internal.example");
    assert_eq!(presets[0]["protocolTypes"], json!([1, 2]));
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn external_presets_drive_discovery() {
    let path = write_external_presets("discover", EXTERNAL_PRESETS);
    let mut config = Config::default();
    config.proxy.presets.external_path = path.display().to_string();
    let state = cratestack_api::install_proxy_presets(AppState::new(config))
        .await
        .expect("外部预设应加载成功");

    let response = server(state)
        .post("/api/proxy-repositories/discover")
        .json(&json!({ "url": "https://mirror.internal.example/index/" }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["data"]["upstreamBaseUrl"],
        "https://mirror.internal.example"
    );
    assert_eq!(body["data"]["source"], 1);
    assert_eq!(body["data"]["confidence"], 1);
    assert_eq!(body["data"]["warnings"], json!(["内网镜像由运维维护"]));
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn missing_external_preset_file_falls_back_to_builtin() {
    let mut config = Config::default();
    config.proxy.presets.external_path = std::env::temp_dir()
        .join("cratestack-proxy-presets-does-not-exist.toml")
        .display()
        .to_string();
    let state = cratestack_api::install_proxy_presets(AppState::new(config))
        .await
        .expect("文件缺失应回退内置预设");

    let response = server(state).get("/api/proxy-repositories/presets").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"].as_array().map(Vec::len), Some(13));
}

#[tokio::test]
async fn invalid_external_presets_fail_fast() {
    let path = write_external_presets(
        "invalid",
        r#"
[[presets]]
id = "broken"
name = "缺端点"
hosts = ["broken.example"]
cargo_index_url = "{origin}/index/"
cargo_crates_url = ""
rustup_dist_url = "{origin}"
rustup_update_url = "{origin}/rustup"
"#,
    );
    let mut config = Config::default();
    config.proxy.presets.external_path = path.display().to_string();
    let error = cratestack_api::install_proxy_presets(AppState::new(config))
        .await
        .expect_err("缺少端点应加载失败");
    assert_eq!(error.code().as_code(), 50002);
    assert!(error.to_string().contains("四个端点"));
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn bindings_create_and_list() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let repository_id = seed_repository(&database, "hosted", 1).await;
    let proxy_id = seed_proxy(&database, "crates-io", 1).await;
    let server = server(state);

    let created = server
        .post("/api/proxy-repositories/bindings")
        .json(&json!({
            "repositoryId": repository_id,
            "proxyRepositoryId": proxy_id,
            "priority": 10,
            "enabled": true
        }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["data"]["failoverPolicy"], "FIRST_SUCCESS");
    assert_eq!(body["data"]["proxyRepository"]["code"], "crates-io");

    let listed = server
        .get(&format!(
            "/api/proxy-repositories/bindings?repositoryId={repository_id}"
        ))
        .await;
    listed.assert_status_ok();
    let body: Value = listed.json();
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1));

    let paged = server
        .get(&format!(
            "/api/proxy-repositories/bindings?repositoryId={repository_id}&page=1&size=20"
        ))
        .await;
    paged.assert_status_ok();
    let body: Value = paged.json();
    assert_eq!(body["data"]["total"], 1);
    assert_eq!(body["data"]["items"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn delete_default_proxy_is_denied() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let proxy_id = seed_proxy(&database, "rsproxy", 1).await;
    let response = server(state)
        .delete(&format!("/api/proxy-repositories/{proxy_id}"))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40002");
}

#[tokio::test]
async fn delete_default_binding_is_denied() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let repository_id = seed_repository(&database, "hosted", 1).await;
    let proxy_id = seed_proxy(&database, "rsproxy", 1).await;
    let binding_id = seed_binding(&database, repository_id, proxy_id).await;
    let response = server(state)
        .delete(&format!("/api/proxy-repositories/bindings/{binding_id}"))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40002");
}

#[tokio::test]
async fn test_proxy_without_upstream_is_skipped() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let proxy_id = seed_proxy(&database, "mirror", 1).await;
    let response = server(state)
        .get(&format!("/api/proxy-repositories/{proxy_id}/test"))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["enabled"], true);
    let endpoints = body["data"]["endpoints"].as_array().expect("端点应为数组");
    assert_eq!(endpoints.len(), 2);
    assert_eq!(endpoints[0]["success"], false);
    assert_eq!(endpoints[0]["message"], "上游根地址未配置");
}
