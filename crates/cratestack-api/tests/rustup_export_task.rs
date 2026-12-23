//! rustup 导出任务集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{rustup_package_file, rustup_snapshot};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 导出任务集成测试",
            "cratestack_rustup_export_task_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

async fn seed_snapshot(database: &DatabaseConnection, root: &std::path::Path, version: &str) {
    let now = cratestack_common::time::now().fixed_offset();
    let package = format!("rust-package-{version}").into_bytes();
    let package_relative =
        format!("rustup/dist-cache/dist/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, &package).expect("写入包文件失败");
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
            "https://static.rust-lang.org/dist/{version}/rustc-{version}-x86_64.tar.xz"
        )),
        storage_path: Set(Some(package_relative)),
        sha256: Set(Some(sha256_hex(&package))),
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
}

/// 轮询任务直到终态，返回任务视图。
async fn wait_task(server: &TestServer, job_id: i64) -> Value {
    for _ in 0..100 {
        let response = server
            .get(&format!("/api/rustup/export-tasks/{job_id}"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        let status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("rustup 导出任务在超时内未结束");
}

#[tokio::test]
async fn create_export_task_rejects_versions_mode_without_versions() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 2 }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

#[tokio::test]
async fn create_export_task_rejects_small_volume_size() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1, "maxVolumeSizeBytes": 1024 }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

#[tokio::test]
async fn export_task_not_found_returns_error() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup/export-tasks/9999").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}

#[tokio::test]
async fn export_task_download_requires_success() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1 }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("任务 ID");
    assert_eq!(body["data"]["type"], json!(4));

    let finished = wait_task(&server, job_id).await;
    assert_eq!(finished["data"]["status"], json!(3), "导出任务应成功");
    let result: Value =
        serde_json::from_str(finished["data"]["resultJson"].as_str().expect("结果 JSON"))
            .expect("解析结果 JSON 失败");
    assert!(result["fileName"].as_str().is_some());
    assert_eq!(result["snapshotCount"], json!(1));
    assert_eq!(result["artifacts"][0]["kind"], json!(1));

    let downloaded = server
        .get(&format!("/api/rustup/export-tasks/{job_id}/download"))
        .await;
    downloaded.assert_status_ok();
    let bytes = downloaded.as_bytes().to_vec();
    assert!(bytes.len() > 512, "导出的 tar 包过小");

    let file_name = result["fileName"].as_str().expect("文件名");
    let artifact = server
        .get(&format!(
            "/api/rustup/export-tasks/{job_id}/artifacts/{file_name}/download"
        ))
        .await;
    artifact.assert_status_ok();
    assert_eq!(artifact.as_bytes().to_vec(), bytes);
}

#[tokio::test]
async fn export_task_multivolume_artifacts_have_size_and_sha256() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1, "maxVolumeSizeBytes": 67_108_864 }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("任务 ID");
    let finished = wait_task(&server, job_id).await;
    assert_eq!(finished["data"]["status"], json!(3), "多卷导出任务应成功");
    let result: Value =
        serde_json::from_str(finished["data"]["resultJson"].as_str().expect("结果 JSON"))
            .expect("解析结果 JSON 失败");
    let artifacts = result["artifacts"].as_array().expect("产物列表");
    assert!(artifacts.len() >= 2, "多卷导出应包含清单与至少一个分卷");
    let manifest = &artifacts[0];
    assert_eq!(manifest["kind"], json!(2));
    assert!(manifest["sizeBytes"].as_i64().unwrap_or_default() > 0);
    let manifest_sha = manifest["sha256"].as_str().expect("清单摘要");
    assert_eq!(result["sha256"], json!(manifest_sha));
    for artifact in artifacts {
        let size = artifact["sizeBytes"].as_i64().expect("产物字节数");
        let sha = artifact["sha256"].as_str().expect("产物摘要");
        assert!(size > 0, "产物字节数必须真实");
        assert!(!sha.is_empty(), "产物摘要必须真实");
        let file_name = artifact["fileName"].as_str().expect("产物文件名");
        let downloaded = server
            .get(&format!(
                "/api/rustup/export-tasks/{job_id}/artifacts/{file_name}/download"
            ))
            .await;
        downloaded.assert_status_ok();
        let etag = downloaded
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok());
        assert_eq!(
            etag,
            Some(format!("\"{sha}\"").as_str()),
            "ETag 应来自产物摘要"
        );
        let bytes = downloaded.as_bytes().to_vec();
        assert_eq!(bytes.len() as i64, size, "产物字节数应与下载内容一致");
        assert_eq!(sha256_hex(&bytes), sha, "产物摘要应与下载内容一致");
    }
}

#[tokio::test]
async fn export_task_artifact_name_is_validated() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/rustup/export-tasks")
        .json(&json!({ "mode": 1 }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("任务 ID");
    let finished = wait_task(&server, job_id).await;
    assert_eq!(finished["data"]["status"], json!(3));

    let response = server
        .get(&format!(
            "/api/rustup/export-tasks/{job_id}/artifacts/..%2Fevil/download"
        ))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}
