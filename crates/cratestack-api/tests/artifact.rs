//! 制品目录检索与下载集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::artifact;
use sea_orm::{DatabaseConnection, EntityTrait, PaginatorTrait, Set};
use serde_json::Value;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过制品目录集成测试",
        "cratestack_artifact_it",
    ))
    .await?;
    Some((env.state, env.database, env.root))
}

/// 写入存储文件并登记一条 artifact 记录，返回主键。
async fn seed_artifact(
    state: &AppState,
    database: &DatabaseConnection,
    name: &str,
    version: &str,
    kind: i32,
) -> i64 {
    let bytes = format!("{name}-{version}").into_bytes();
    let relative = format!("artifacts/{name}-{version}.bin");
    let storage = state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入文件失败");
    let now = cratestack_common::time::now().fixed_offset();
    let model = artifact::Entity::insert(artifact::ActiveModel {
        kind: Set(kind),
        source: Set(1),
        package_name: Set(Some(name.to_owned())),
        package_version: Set(Some(version.to_owned())),
        file_name: Set(format!("{name}-{version}.bin")),
        storage_path: Set(relative),
        size_bytes: Set(stored.size as i64),
        sha256: Set(stored.sha256),
        content_type: Set(Some("application/octet-stream".to_owned())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec_with_returning(database)
    .await
    .expect("插入制品失败");
    model.id
}

#[tokio::test]
async fn search_lists_artifacts_with_filters() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_artifact(&state, &database, "alpha", "1.0.0", 1).await;
    seed_artifact(&state, &database, "beta", "2.0.0", 2).await;
    let server = server(state);

    let listed = server.get("/api/artifacts").await;
    listed.assert_status_ok();
    let body: Value = listed.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["total"], 2);
    assert_eq!(body["data"]["items"].as_array().map(Vec::len), Some(2));

    let filtered = server.get("/api/artifacts?keyword=alpha").await;
    filtered.assert_status_ok();
    let body: Value = filtered.json();
    assert_eq!(body["data"]["total"], 1);
    assert_eq!(body["data"]["items"][0]["packageName"], "alpha");

    let by_kind = server.get("/api/artifacts?kind=2").await;
    by_kind.assert_status_ok();
    let body: Value = by_kind.json();
    assert_eq!(body["data"]["total"], 1);
    assert_eq!(body["data"]["items"][0]["packageName"], "beta");

    let missing = server.get("/api/artifacts?keyword=gamma").await;
    missing.assert_status_ok();
    let body: Value = missing.json();
    assert_eq!(body["data"]["total"], 0);
}

#[tokio::test]
async fn search_paginates_in_created_order() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    for index in 0..3 {
        seed_artifact(&state, &database, &format!("crate{index}"), "1.0.0", 1).await;
    }
    let server = server(state);
    let first = server.get("/api/artifacts?page=1&size=2").await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"]["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(body["data"]["hasNext"], true);
    assert_eq!(body["data"]["page"], 1);

    let second = server.get("/api/artifacts?page=2&size=2").await;
    second.assert_status_ok();
    let body: Value = second.json();
    assert_eq!(body["data"]["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["data"]["hasNext"], false);

    let total = artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(total, 3);
}

#[tokio::test]
async fn download_returns_file_with_quoted_etag() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let id = seed_artifact(&state, &database, "alpha", "1.0.0", 1).await;
    let server = server(state);

    let response = server.get(&format!("/api/artifacts/{id}/download")).await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), b"alpha-1.0.0");
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "ETag 必须带引号: {etag}"
    );
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(content_type, "application/octet-stream");
}

#[tokio::test]
async fn download_unknown_artifact_returns_not_found() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/artifacts/999/download").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}

#[tokio::test]
async fn download_missing_file_returns_not_found() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let now = cratestack_common::time::now().fixed_offset();
    let model = artifact::Entity::insert(artifact::ActiveModel {
        kind: Set(1),
        source: Set(1),
        package_name: Set(Some("ghost".to_owned())),
        package_version: Set(Some("1.0.0".to_owned())),
        file_name: Set("ghost-1.0.0.bin".to_owned()),
        storage_path: Set("artifacts/ghost-1.0.0.bin".to_owned()),
        size_bytes: Set(1),
        sha256: Set("0".repeat(64)),
        content_type: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec_with_returning(&database)
    .await
    .expect("插入制品失败");
    let server = server(state);
    let response = server
        .get(&format!("/api/artifacts/{}/download", model.id))
        .await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}
