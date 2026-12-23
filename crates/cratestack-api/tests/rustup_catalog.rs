//! rustup 候选值目录集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_snapshot.rs）。数据库不可用时跳过。

mod common;

use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{rustup_package_file, rustup_target_matrix};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup catalog 集成测试",
            "cratestack_rustup_catalog_it",
        ),
        |_| {},
    )
    .await?;
    Some((env.state, env.database))
}

/// 插入矩阵行，覆盖通配符与不可用行。
async fn seed_matrix(database: &DatabaseConnection) {
    let now = cratestack_common::time::now().fixed_offset();
    for (host, target, component, available) in [
        (
            "x86_64-unknown-linux-gnu",
            "x86_64-unknown-linux-gnu",
            "rustc",
            true,
        ),
        (
            "aarch64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "cargo",
            true,
        ),
        ("*", "*", "rust-src", true),
        (
            "x86_64-pc-windows-msvc",
            "wasm32-unknown-unknown",
            "rust-std",
            false,
        ),
    ] {
        rustup_target_matrix::ActiveModel {
            snapshot_id: Set(1),
            host_triple: Set(host.to_owned()),
            target_triple: Set(target.to_owned()),
            component_name: Set(component.to_owned()),
            component_kind: Set("target".to_owned()),
            available: Set(available),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(database)
        .await
        .expect("插入矩阵行失败");
    }
}

async fn seed_package(database: &DatabaseConnection, name: &str, available: bool) {
    let now = cratestack_common::time::now().fixed_offset();
    rustup_package_file::ActiveModel {
        snapshot_id: Set(1),
        package_name: Set(name.to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set(format!("{name}.tar.xz")),
        upstream_url: Set(format!("https://static.rust-lang.org/dist/{name}.tar.xz")),
        storage_path: Set(None),
        sha256: Set(None),
        size_bytes: Set(0),
        available: Set(available),
        status: Set(1),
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

#[tokio::test]
async fn catalog_returns_sorted_candidates_without_wildcard() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    seed_matrix(&database).await;
    seed_package(&database, "rustc", true).await;
    seed_package(&database, "rust-src", true).await;
    seed_package(&database, "cargo", false).await;

    let server = server(state);
    let response = server.get("/api/rustup/catalog").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];

    assert_eq!(
        data["hosts"],
        json!(["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"])
    );
    assert_eq!(
        data["targets"],
        json!(["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"])
    );
    assert_eq!(
        data["platforms"],
        json!([
            {
                "triple": "aarch64-unknown-linux-gnu",
                "arch": "aarch64",
                "system": "linux",
                "systemLabel": "Linux",
                "environment": "gnu",
                "environmentLabel": "GNU (glibc)",
                "rustupInit": true,
            },
            {
                "triple": "x86_64-unknown-linux-gnu",
                "arch": "x86_64",
                "system": "linux",
                "systemLabel": "Linux",
                "environment": "gnu",
                "environmentLabel": "GNU (glibc)",
                "rustupInit": true,
            },
        ])
    );
    assert_eq!(data["platformsSource"], json!("matrix"));
    assert_eq!(data["components"], json!(["cargo", "rust-src", "rustc"]));
    assert_eq!(data["packages"], json!(["rust-src", "rustc"]));
    assert_eq!(data["channels"], json!(["stable", "beta", "nightly"]));
    assert_eq!(data["archiveFormats"], json!(["xz", "gz", "zst"]));

    let platform_groups = data["platformGroups"]
        .as_array()
        .expect("platformGroups 数组");
    assert!(!platform_groups.is_empty());
    assert_eq!(platform_groups[0]["name"], "all");
    assert_eq!(platform_groups[0]["values"], json!(["*"]));

    let component_groups = data["componentGroups"]
        .as_array()
        .expect("componentGroups 数组");
    assert_eq!(component_groups[0]["name"], "minimal");
    let full = component_groups
        .iter()
        .find(|item| item["name"] == "full")
        .expect("full 组件组");
    assert_eq!(full["values"], json!([]));
}

#[tokio::test]
async fn client_config_infers_addresses_from_request() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/catalog/client-config").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["configured"], json!(false));
    let dist_server = data["distServer"].as_str().expect("distServer");
    assert!(dist_server.starts_with("http://"), "{dist_server}");
    assert!(dist_server.ends_with("/api/rustup"), "{dist_server}");
    assert_eq!(
        data["updateRoot"].as_str(),
        Some(format!("{dist_server}/update").as_str())
    );
    assert_eq!(data["manifestDistServer"].as_str(), Some(dist_server));
}

#[tokio::test]
async fn client_config_prefers_public_base_url() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 客户端配置集成测试",
            "cratestack_rustup_client_config_it",
        ),
        |config| {
            config.server.public_base_url = Some("https://cratestack.example.com".to_owned());
        },
    )
    .await
    else {
        return;
    };
    let server = server(env.state);
    let response = server.get("/api/rustup/catalog/client-config").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["data"]["distServer"],
        json!("https://cratestack.example.com/api/rustup")
    );
    assert_eq!(
        body["data"]["updateRoot"],
        json!("https://cratestack.example.com/api/rustup/update")
    );
    assert_eq!(body["data"]["configured"], json!(true));
}

#[tokio::test]
async fn catalog_falls_back_to_builtin_platforms_without_snapshots() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/catalog").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];

    // 矩阵为空时平台候选回落到内置白名单，保证新建同步任务时选择器有候选项。
    assert_eq!(data["platformsSource"], json!("builtin"));
    let targets = data["targets"].as_array().expect("targets 数组");
    assert!(!targets.is_empty());
    assert!(
        targets
            .iter()
            .any(|triple| triple == "x86_64-unknown-linux-gnu")
    );
    assert!(!targets.iter().any(|triple| triple == "*"));
    assert_eq!(data["hosts"], data["targets"]);
    let platforms = data["platforms"].as_array().expect("platforms 数组");
    assert_eq!(platforms.len(), targets.len());
    assert_eq!(data["components"], json!([]));
    assert_eq!(data["packages"], json!([]));
    assert!(
        !body["data"]["platformGroups"]
            .as_array()
            .expect("platformGroups 数组")
            .is_empty()
    );
}
