//! rustup 仓库离线包（导出 / 导入 / 多卷上传会话）集成测试。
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
use axum_test::multipart::{MultipartForm, Part};
use cratestack_api::AppState;
use cratestack_infra::entity::{
    artifact, rustup_channel_pointer, rustup_package_file, rustup_snapshot,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 仓库离线包集成测试",
            "cratestack_rustup_repository_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 轮询 rustup 导入任务直到终态，返回 resultJson 解析出的导入结果数组。
async fn wait_rustup_import_job(server: &TestServer, job_id: i64) -> Value {
    let mut status = 0;
    let mut payload: Value = Value::Null;
    for _ in 0..200 {
        let fetched = server.get(&format!("/api/jobs/{job_id}")).await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            payload = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "rustup 导入任务未成功: {payload}");
    let result = payload["resultJson"].as_str().unwrap_or("[]");
    serde_json::from_str(result).expect("解析导入任务结果失败")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 下载导出目录下的单个文件。
async fn download_export_file(server: &TestServer, file_name: &str) -> Vec<u8> {
    let response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{file_name}"
        ))
        .await;
    response.assert_status_ok();
    response.as_bytes().to_vec()
}

/// 导出多卷包并取回清单字节与全部分卷（文件名、内容）。
async fn export_multi_volume_parts(
    server: &TestServer,
    query: &str,
) -> (Value, Vec<u8>, Vec<(String, Vec<u8>)>) {
    let path = if query.is_empty() {
        "/api/rustup-repositories/rustup/export-multivolume".to_owned()
    } else {
        format!("/api/rustup-repositories/rustup/export-multivolume?{query}")
    };
    let exported = server.get(&path).await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    let manifest_name = body["data"]["manifestFileName"]
        .as_str()
        .expect("清单文件名")
        .to_owned();
    let manifest = download_export_file(server, &manifest_name).await;
    let mut volumes = Vec::new();
    for name in body["data"]["volumeFileNames"]
        .as_array()
        .expect("分卷文件名数组")
    {
        let name = name.as_str().expect("分卷文件名").to_owned();
        let bytes = download_export_file(server, &name).await;
        volumes.push((name, bytes));
    }
    (body, manifest, volumes)
}

/// 构造多卷直传 multipart 表单。
fn multi_volume_form(manifest: &[u8], volumes: Vec<(String, Vec<u8>)>) -> MultipartForm {
    let mut form = MultipartForm::new().add_part(
        "manifest",
        Part::bytes(manifest.to_vec()).file_name("manifest.json"),
    );
    for (name, bytes) in volumes {
        form = form.add_part("volumes", Part::bytes(bytes).file_name(name));
    }
    form
}

/// 构造仅用于匹配阶段校验的多卷清单（内容无需是合法 tar）。
fn synthetic_multi_volume_manifest(volumes: &[(&str, &[u8])]) -> Vec<u8> {
    let entries: Vec<Value> = volumes
        .iter()
        .enumerate()
        .map(|(index, (name, bytes))| {
            json!({
                "volumeIndex": index,
                "fileName": name,
                "sizeBytes": bytes.len(),
                "sha256": sha256_hex(bytes),
            })
        })
        .collect();
    serde_json::to_vec(&json!({
        "format": "cratestack-rustup-repository-v2-multivolume",
        "version": 1,
        "totalVolumes": volumes.len(),
        "maxVolumeSizeBytes": 67108864,
        "volumes": entries,
    }))
    .expect("序列化多卷清单失败")
}

/// 写入包文件与 dist manifest，并插入快照与包文件记录，返回快照 ID。
async fn seed_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
) -> i64 {
    let package = format!("rust-package-{version}").into_bytes();
    seed_snapshot_with_package(database, root, version, package).await
}

/// 与 seed_snapshot 相同，但包文件内容由调用方给定，便于构造超过分片阈值的大包。
async fn seed_snapshot_with_package(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
    package: Vec<u8>,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let package_relative =
        format!("rustup/dist-cache/dist/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, &package).expect("写入包文件失败");
    let manifest_relative = format!("rustup/dist-cache/dist/channel-rust-{version}.toml");
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("清单目录")).expect("创建清单目录失败");
    std::fs::write(&manifest_path, format!("manifest-{version}")).expect("写入清单失败");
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
    snapshot.id
}

/// 清空快照与包文件，模拟空库导入。
async fn clear_snapshots(database: &DatabaseConnection) {
    rustup_package_file::Entity::delete_many()
        .exec(database)
        .await
        .expect("清理包文件失败");
    rustup_snapshot::Entity::delete_many()
        .exec(database)
        .await
        .expect("清理快照失败");
}

#[tokio::test]
async fn export_rejects_unknown_repository_code() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup-repositories/cargo/export").await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}

#[tokio::test]
async fn export_without_snapshots_reports_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server.get("/api/rustup-repositories/rustup/export").await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

#[tokio::test]
async fn export_and_import_single_bundle_round_trip() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    assert!(bundle.len() > 512, "导出的 tar 包过小");

    clear_snapshots(&database).await;

    let form = MultipartForm::new().add_part("file", Part::bytes(bundle).file_name("bundle.tar"));
    let imported = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.79.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.79.0");
    assert_eq!(
        rows[0].manifest_path.as_deref(),
        Some("rustup/dist-cache/dist/channel-rust-1.79.0.toml")
    );
    assert_eq!(rows[0].downloaded_files, 1);
}

#[tokio::test]
async fn import_multi_volume_requires_volumes() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_part(
        "manifest",
        Part::bytes(b"{\"format\":\"x\"}".to_vec()).file_name("manifest.json"),
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

/// 非法筛选条件必须让单卷导入失败，而不是静默退化为全量导入。
#[tokio::test]
async fn import_single_bundle_rejects_invalid_selection() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    clear_snapshots(&database).await;

    for payload in [
        "{\"bogus\":true}".to_owned(),
        "{ not json".to_owned(),
        // mode 与 versions 都不是后端字段，未知字段必须拒绝。
        "{\"mode\":1,\"versions\":[]}".to_owned(),
    ] {
        let form = MultipartForm::new()
            .add_part("file", Part::bytes(bundle.clone()).file_name("bundle.tar"))
            .add_part("selection", Part::bytes(payload.into_bytes()));
        let response = server
            .post("/api/rustup-repositories/rustup/import")
            .multipart(form)
            .await;
        response.assert_status_bad_request();
        let body: Value = response.json();
        assert_eq!(body["code"], "40008");
    }

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert!(rows.is_empty(), "非法筛选条件不得写入快照");
}

/// 合法筛选条件在单卷导入中必须真正生效（此处筛选不存在的版本，导入结果为空）。
#[tokio::test]
async fn import_single_bundle_applies_valid_selection() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.79.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    clear_snapshots(&database).await;

    let form = MultipartForm::new()
        .add_part("file", Part::bytes(bundle).file_name("bundle.tar"))
        .add_part(
            "selection",
            Part::bytes(b"{\"versionSelections\":[{\"version\":\"9.9.9\"}]}".to_vec()),
        );
    let response = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"].as_array().map(|items| items.len()), Some(0));

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert!(rows.is_empty(), "筛选后不应导入任何快照");
}
/// 预检只统计不落盘：返回体积信息，且不产生任何导出文件。
#[tokio::test]
async fn import_promotes_newer_version_and_keeps_newer_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.84.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    clear_snapshots(&database).await;

    let form = MultipartForm::new()
        .add_part("file", Part::bytes(bundle.clone()).file_name("bundle.tar"))
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let imported = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"][0]["promotedChannels"], json!(["stable"]));
    let pointer = rustup_channel_pointer::Entity::find()
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("导入后应写入 channel 指针");
    assert_eq!(pointer.channel, "stable");
    assert_eq!(pointer.version, "1.84.0");
    assert_eq!(pointer.status, 4);

    // 再次导入更低版本：已有指针版本更新时必须跳过，不覆盖。
    clear_snapshots(&database).await;
    seed_snapshot(&database, &root, "1.70.0").await;
    let older = server.get("/api/rustup-repositories/rustup/export").await;
    older.assert_status_ok();
    let older_bundle = older.as_bytes().to_vec();
    clear_snapshots(&database).await;
    let form = MultipartForm::new()
        .add_part("file", Part::bytes(older_bundle).file_name("older.tar"))
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let imported = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"][0]["promotedChannels"], json!([]));
    let pointer = rustup_channel_pointer::Entity::find()
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("指针应仍然存在");
    assert_eq!(pointer.version, "1.84.0", "更新版本不应被旧版本覆盖");
}

/// 重复导入同一个包：快照不新增、包文件复用同一存储路径、已是最新的 channel 不再提升。
#[tokio::test]
async fn repeated_import_is_idempotent() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.85.0").await;
    let server = server(Arc::clone(&state));
    let exported = server.get("/api/rustup-repositories/rustup/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    clear_snapshots(&database).await;

    let form = MultipartForm::new()
        .add_part("file", Part::bytes(bundle.clone()).file_name("bundle.tar"))
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let first = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"][0]["importedFiles"], json!(1));
    assert_eq!(body["data"][0]["promotedChannels"], json!(["stable"]));

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    let snapshot_id = rows[0].id;
    let files = rustup_package_file::Entity::find()
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    let first_storage_path = files[0].storage_path.clone();
    let first_sha = files[0].sha256.clone();
    assert_eq!(files[0].status, 3);

    // 第二次导入同一个包：命中可复用分支，不重写 blob、不新增行。
    let form = MultipartForm::new()
        .add_part("file", Part::bytes(bundle).file_name("bundle.tar"))
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let second = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    second.assert_status_ok();
    let body: Value = second.json();
    assert_eq!(body["data"][0]["importedFiles"], json!(0));
    assert_eq!(body["data"][0]["reusedFiles"], json!(1));
    assert_eq!(body["data"][0]["duplicateFiles"], json!(0));
    assert_eq!(
        body["data"][0]["promotedChannels"],
        json!([]),
        "channel 已指向同版本时重复导入不应再次提升"
    );

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1, "重复导入不应新增快照");
    assert_eq!(rows[0].id, snapshot_id, "重复导入应复用同一快照");
    assert_eq!(rows[0].downloaded_files, 1);

    let files = rustup_package_file::Entity::find()
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1, "重复导入不应新增包文件行");
    assert_eq!(files[0].storage_path, first_storage_path);
    assert_eq!(files[0].sha256, first_sha);
    let relative = files[0]
        .storage_path
        .as_deref()
        .expect("包文件应有存储路径");
    assert!(
        root.join(relative).is_file(),
        "复用分支必须保留磁盘上的包文件"
    );
}

#[tokio::test]
async fn export_precheck_reports_volume_without_writing_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.82.0").await;
    let server = server(Arc::clone(&state));

    let response = server
        .post("/api/rustup-repositories/rustup/export-precheck?maxVolumeSizeBytes=67108864")
        .json(&json!({ "mode": 1, "downloadedOnly": true }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["snapshotCount"], json!(1));
    assert_eq!(body["data"]["packageFiles"], json!(1));
    assert_eq!(body["data"]["blobFiles"], json!(2));
    assert!(body["data"]["estimatedBytes"].as_i64().unwrap_or(0) > 0);
    assert_eq!(body["data"]["estimatedVolumes"], json!(1));

    let exports = root.join("exports");
    let created = std::fs::read_dir(&exports)
        .map(|dir| dir.count())
        .unwrap_or(0);
    assert_eq!(created, 0, "预检不得生成导出文件");
}

/// 同一 storage_path 的上游镜像重复行只打一份 blob，避免包体翻倍。
#[tokio::test]
async fn export_deduplicates_blobs_shared_by_upstream_mirrors() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let snapshot_id = seed_snapshot(&database, &root, "1.83.0").await;
    let existing = rustup_package_file::Entity::find()
        .one(&database)
        .await
        .expect("查询包文件失败")
        .expect("包文件应存在");
    let now = cratestack_common::time::now().fixed_offset();
    rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot_id),
        package_name: Set(existing.package_name.clone()),
        component_kind: Set(existing.component_kind.clone()),
        host_triple: Set(existing.host_triple.clone()),
        target_triple: Set(existing.target_triple.clone()),
        file_name: Set(existing.file_name.clone()),
        upstream_url: Set("https://mirrors.example.com/dist/rustc-mirror.tar.xz".to_owned()),
        storage_path: Set(existing.storage_path.clone()),
        sha256: Set(existing.sha256.clone()),
        size_bytes: Set(existing.size_bytes),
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
    .expect("插入镜像重复行失败");

    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/rustup-repositories/rustup/export-precheck")
        .json(&json!({ "mode": 1, "downloadedOnly": true }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["packageFiles"], json!(2));
    assert_eq!(body["data"]["metadataOnlyFiles"], json!(1));
    assert_eq!(
        body["data"]["blobFiles"],
        json!(2),
        "重复行不得重复计入 blob"
    );
}

#[tokio::test]
async fn download_export_file_rejects_unsafe_name() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let response = server
        .get("/api/rustup-repositories/rustup/exports/bad..name.tar")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}
#[tokio::test]
async fn multi_volume_export_and_upload_session_round_trip() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.80.0").await;
    let server = server(Arc::clone(&state));
    let exported = server
        .get("/api/rustup-repositories/rustup/export-multivolume")
        .await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["totalVolumes"], json!(1));
    let manifest_name = body["data"]["manifestFileName"]
        .as_str()
        .expect("清单文件名")
        .to_owned();
    let volume_name = body["data"]["volumeFileNames"][0]
        .as_str()
        .expect("分卷文件名")
        .to_owned();

    let manifest_response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{manifest_name}"
        ))
        .await;
    manifest_response.assert_status_ok();
    let manifest: Value =
        serde_json::from_slice(manifest_response.as_bytes()).expect("解析多卷清单失败");
    assert_eq!(manifest["totalVolumes"], json!(1));

    let volume_response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{volume_name}"
        ))
        .await;
    volume_response.assert_status_ok();
    let volume = volume_response.as_bytes().to_vec();

    let created = server
        .post("/api/rustup-repositories/rustup/import-multivolume-sessions")
        .json(&json!({ "manifest": manifest }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["code"], "OK");
    let upload_id = body["data"]["uploadId"]
        .as_str()
        .expect("上传会话 ID")
        .to_owned();
    assert_eq!(body["data"]["uploadedVolumes"], json!([]));

    let form =
        MultipartForm::new().add_part("file", Part::bytes(volume).file_name(volume_name.clone()));
    let uploaded = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0"
        ))
        .multipart(form)
        .await;
    uploaded.assert_status_ok();
    let body: Value = uploaded.json();
    assert_eq!(body["data"]["uploadedVolumes"], json!([0]));

    clear_snapshots(&database).await;

    let completed = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/complete"
        ))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    assert_eq!(body["code"], "OK");
    // 会话完成后只创建后台任务，必须轮询任务结果才能拿到导入明细。
    assert_eq!(body["data"]["type"], json!(9));
    let job_id = body["data"]["id"].as_i64().expect("缺少导入任务 ID");
    let results = wait_rustup_import_job(&server, job_id).await;
    assert_eq!(results[0]["version"], "1.80.0");

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.80.0");

    let missing = server
        .get(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}"
        ))
        .await;
    // ErrorCode.RUSTUP_UPLOAD_NOT_FOUND 为 404，会话在 complete 后已清理。
    missing.assert_status_not_found();
    let body: Value = missing.json();
    assert_eq!(body["code"], "40402");
}
/// 多卷导入的后续卷只含 blob 与继承的包文件记录，必须按既有快照补齐引用，
/// 否则 blob 落盘后包文件仍停留在 PENDING 且不会登记制品。
#[tokio::test]
async fn multi_volume_import_updates_package_file_from_headless_volume() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let package_len = 65 * 1024 * 1024;
    let package = vec![0_u8; package_len];
    seed_snapshot_with_package(&database, &root, "1.81.0", package.clone()).await;
    let server = server(Arc::clone(&state));

    let exported = server
        .get("/api/rustup-repositories/rustup/export-multivolume?maxVolumeSizeBytes=67108864")
        .await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["totalVolumes"], json!(2));
    let manifest_name = body["data"]["manifestFileName"]
        .as_str()
        .expect("清单文件名")
        .to_owned();
    let volume_names: Vec<String> = body["data"]["volumeFileNames"]
        .as_array()
        .expect("分卷文件名数组")
        .iter()
        .map(|value| value.as_str().expect("分卷文件名").to_owned())
        .collect();

    let manifest_response = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{manifest_name}"
        ))
        .await;
    manifest_response.assert_status_ok();
    let manifest: Value =
        serde_json::from_slice(manifest_response.as_bytes()).expect("解析多卷清单失败");
    assert_eq!(manifest["totalVolumes"], json!(2));

    let created = server
        .post("/api/rustup-repositories/rustup/import-multivolume-sessions")
        .json(&json!({ "manifest": manifest }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let upload_id = body["data"]["uploadId"]
        .as_str()
        .expect("上传会话 ID")
        .to_owned();

    for (index, volume_name) in volume_names.iter().enumerate() {
        let volume_response = server
            .get(&format!(
                "/api/rustup-repositories/rustup/exports/{volume_name}"
            ))
            .await;
        volume_response.assert_status_ok();
        let volume = volume_response.as_bytes().to_vec();
        let form = MultipartForm::new()
            .add_part("file", Part::bytes(volume).file_name(volume_name.clone()));
        let uploaded = server
            .post(&format!(
                "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/{index}"
            ))
            .multipart(form)
            .await;
        uploaded.assert_status_ok();
    }

    clear_snapshots(&database).await;

    let completed = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/complete"
        ))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少导入任务 ID");
    let results = wait_rustup_import_job(&server, job_id).await;
    assert_eq!(results[0]["version"], "1.81.0");
    assert_eq!(
        results[0]["importedFiles"],
        json!(1),
        "后续卷的包 blob 必须计入导入文件数: {results:?}"
    );

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.81.0");
    assert_eq!(rows[0].total_files, 1);
    assert_eq!(rows[0].downloaded_files, 1);
    assert_eq!(rows[0].downloaded_bytes, package_len as i64);

    let files = rustup_package_file::Entity::find()
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 3, "后续卷导入后包文件应为已下载");
    assert!(files[0].storage_path.is_some());

    let artifacts = artifact::Entity::find()
        .filter(artifact::Column::FileName.eq("rustc-1.81.0-x86_64.tar.xz"))
        .all(&database)
        .await
        .expect("查询制品失败");
    assert_eq!(artifacts.len(), 1, "后续卷导入必须登记包文件制品");
    assert_eq!(artifacts[0].kind, 2);
    assert_eq!(artifacts[0].source, 4);
}

/// 多卷导出的单卷上限只能走查询参数：请求体只接受选择字段。
#[tokio::test]
async fn multi_volume_export_takes_volume_limit_from_query() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.80.0").await;
    let server = server(Arc::clone(&state));

    let exported = server
        .post(
            "/api/rustup-repositories/rustup/export-multivolume?maxVolumeSizeBytes=134217728&downloadedOnly=true",
        )
        .json(&json!({ "mode": 1, "downloadedOnly": true }))
        .await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["maxVolumeSizeBytes"], json!(134217728_i64));
    assert_eq!(body["data"]["downloadedOnly"], json!(true));

    let rejected = server
        .post("/api/rustup-repositories/rustup/export-multivolume")
        .json(&json!({ "mode": 1, "maxVolumeSizeBytes": 134217728 }))
        .await;
    rejected.assert_status_unprocessable_entity();
    let text = rejected.text();
    assert!(
        text.contains("maxVolumeSizeBytes"),
        "请求体出现未声明字段时必须由 serde 拒绝，实际响应：{text}"
    );
}

/// 分卷可以按服务端下发的分片大小逐片上传：进度查询只返回已落盘分片，
/// 合并完成后分卷才计入 uploadedVolumes，会话 complete 仍走正常导入。
#[tokio::test]
async fn multi_volume_upload_accepts_chunked_volume() {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 仓库离线包集成测试",
            "cratestack_rustup_repository_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.server.public_base_url = Some("https://mirror.example.com".to_owned());
            config.export_capacity.min_free_bytes = 0;
            // 1 MiB 分片，配合 2.5 MiB 包文件即可覆盖多分片合并。
            config.chunk_upload.default_chunk_size = 1024 * 1024;
        },
    )
    .await;
    let Some(env) = env else {
        return;
    };
    let (state, database, root) = (env.state, env.database, env.root);
    let package: Vec<u8> = (0..2_500_000u32).map(|value| (value % 251) as u8).collect();
    seed_snapshot_with_package(&database, &root, "1.81.0", package).await;
    let server = server(Arc::clone(&state));

    let exported = server
        .get("/api/rustup-repositories/rustup/export-multivolume")
        .await;
    exported.assert_status_ok();
    let body: Value = exported.json();
    assert_eq!(body["data"]["totalVolumes"], json!(1));
    let manifest_name = body["data"]["manifestFileName"]
        .as_str()
        .expect("清单文件名")
        .to_owned();
    let volume_name = body["data"]["volumeFileNames"][0]
        .as_str()
        .expect("分卷文件名")
        .to_owned();

    let manifest: Value = serde_json::from_slice(
        server
            .get(&format!(
                "/api/rustup-repositories/rustup/exports/{manifest_name}"
            ))
            .await
            .as_bytes(),
    )
    .expect("解析多卷清单失败");
    let volume = server
        .get(&format!(
            "/api/rustup-repositories/rustup/exports/{volume_name}"
        ))
        .await
        .as_bytes()
        .to_vec();

    let created = server
        .post("/api/rustup-repositories/rustup/import-multivolume-sessions")
        .json(&json!({ "manifest": manifest }))
        .await;
    created.assert_status_ok();
    let upload_id = created.json::<Value>()["data"]["uploadId"]
        .as_str()
        .expect("上传会话 ID")
        .to_owned();
    let chunks_url = format!(
        "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0/chunks"
    );

    let progress = server.get(&chunks_url).await;
    progress.assert_status_ok();
    let body: Value = progress.json();
    assert_eq!(body["data"]["uploadedChunks"], json!([]));
    assert_eq!(body["data"]["uploadedBytes"], json!(0));
    assert_eq!(body["data"]["totalBytes"], json!(volume.len() as i64));
    let chunk_size = body["data"]["chunkSize"].as_i64().expect("分片大小");
    assert_eq!(chunk_size, 1024 * 1024);
    let total_chunks = body["data"]["totalChunks"].as_i64().expect("分片总数");
    assert_eq!(
        total_chunks,
        (volume.len() as i64 + chunk_size - 1) / chunk_size
    );
    assert!(total_chunks > 1, "包文件必须跨多个分片才能覆盖合并路径");

    let slices: Vec<&[u8]> = volume.chunks(chunk_size as usize).collect();
    let first =
        MultipartForm::new().add_part("file", Part::bytes(slices[0].to_vec()).file_name("chunk-0"));
    let uploaded = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0/chunks/0"
        ))
        .multipart(first)
        .await;
    uploaded.assert_status_ok();
    // 分片未齐时整卷不算已上传。
    let body: Value = uploaded.json();
    assert_eq!(body["data"]["uploadedVolumes"], json!([]));

    let progress = server.get(&chunks_url).await;
    progress.assert_status_ok();
    let body: Value = progress.json();
    assert_eq!(body["data"]["uploadedChunks"], json!([0]));
    assert_eq!(body["data"]["uploadedBytes"], json!(slices[0].len() as i64));

    for (index, slice) in slices.iter().enumerate().skip(1) {
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes((*slice).to_vec()).file_name(format!("chunk-{index}")),
        );
        let uploaded = server
            .post(&format!(
                "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0/chunks/{index}"
            ))
            .multipart(form)
            .await;
        uploaded.assert_status_ok();
    }

    // 越界分片必须在落盘前被拒绝。
    let out_of_range =
        MultipartForm::new().add_part("file", Part::bytes(vec![0u8; 8]).file_name("chunk-extra"));
    let rejected = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0/chunks/{total_chunks}"
        ))
        .multipart(out_of_range)
        .await;
    rejected.assert_status_bad_request();
    let body: Value = rejected.json();
    assert_eq!(body["code"], "40003");

    let merged = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/volumes/0/complete"
        ))
        .await;
    merged.assert_status_ok();
    let body: Value = merged.json();
    assert_eq!(body["data"]["uploadedVolumes"], json!([0]));

    clear_snapshots(&database).await;
    let completed = server
        .post(&format!(
            "/api/rustup-repositories/rustup/import-multivolume-sessions/{upload_id}/complete"
        ))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    assert_eq!(body["data"]["type"], json!(9));
    let job_id = body["data"]["id"].as_i64().expect("缺少导入任务 ID");
    let results = wait_rustup_import_job(&server, job_id).await;
    assert_eq!(results[0]["version"], "1.81.0");

    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.81.0");
}

/// 导入携带旧 channel 指针的离线包时，本地指针不得回退，快照的提升标记也要与指针一致。
#[tokio::test]
async fn importing_stale_bundle_keeps_newer_channel_pointer() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));

    // 1. 造 1.70.0，导入并提升为 stable，再次导出得到「内含 stable -> 1.70.0 指针」的旧包。
    seed_snapshot(&database, &root, "1.70.0").await;
    let first_bundle = server.get("/api/rustup-repositories/rustup/export").await;
    first_bundle.assert_status_ok();
    let form = MultipartForm::new()
        .add_part(
            "file",
            Part::bytes(first_bundle.as_bytes().to_vec()).file_name("old.tar"),
        )
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let first = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    first.assert_status_ok();
    assert_eq!(
        first.json::<Value>()["data"][0]["promotedChannels"],
        json!(["stable"])
    );
    let stale_bundle = server.get("/api/rustup-repositories/rustup/export").await;
    stale_bundle.assert_status_ok();
    let stale_bundle = stale_bundle.as_bytes().to_vec();

    // 2. 换成 1.84.0 并提升为 stable，指针前进到新版本。
    clear_snapshots(&database).await;
    seed_snapshot(&database, &root, "1.84.0").await;
    let newer = server.get("/api/rustup-repositories/rustup/export").await;
    newer.assert_status_ok();
    let form = MultipartForm::new()
        .add_part(
            "file",
            Part::bytes(newer.as_bytes().to_vec()).file_name("new.tar"),
        )
        .add_part(
            "selection",
            Part::bytes(br#"{"promoteChannels":["stable"]}"#.to_vec()),
        );
    let second = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    second.assert_status_ok();
    let pointer = rustup_channel_pointer::Entity::find()
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("指针应存在");
    assert_eq!(pointer.version, "1.84.0");
    assert_eq!(pointer.status, 4);

    // 3. 再导入旧包：包内指针指向 1.70.0，但本地已提升 1.84.0，不能回退。
    let form =
        MultipartForm::new().add_part("file", Part::bytes(stale_bundle).file_name("old.tar"));
    let third = server
        .post("/api/rustup-repositories/rustup/import")
        .multipart(form)
        .await;
    third.assert_status_ok();
    let body = third.json::<Value>();
    assert_eq!(body["data"][0]["importedFiles"], json!(1));
    assert_eq!(body["data"][0]["promotedChannels"], json!([]));

    let pointer = rustup_channel_pointer::Entity::find()
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("指针应仍然存在");
    assert_eq!(pointer.version, "1.84.0", "导入旧包不得让 stable 指针回退");
    assert_eq!(pointer.status, 4);

    // 旧快照不得谎称自己已被提升。
    let stale = rustup_snapshot::Entity::find()
        .filter(rustup_snapshot::Column::Version.eq("1.70.0"))
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("旧版本快照应被导入");
    assert_eq!(stale.promoted_channel, None, "旧快照不应记录为 stable");
    assert_eq!(stale.release_status, Some(3), "旧快照应回到 ready 状态");
}

/// 直传多卷保持原精确文件名可成功，改名后也能按内容 SHA-256 匹配成功且统计不变。
#[tokio::test]
async fn import_multi_volume_direct_upload_accepts_exact_and_renamed_volume() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_snapshot(&database, &root, "1.82.0").await;
    let server = server(Arc::clone(&state));
    let (exported, manifest, volumes) = export_multi_volume_parts(&server, "").await;
    assert_eq!(exported["data"]["totalVolumes"], json!(1));
    assert_eq!(volumes.len(), 1);
    let exact_name = volumes[0].0.clone();
    let volume_bytes = volumes[0].1.clone();

    clear_snapshots(&database).await;
    let form = multi_volume_form(&manifest, vec![(exact_name, volume_bytes.clone())]);
    let imported = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.82.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));

    clear_snapshots(&database).await;
    let form = multi_volume_form(&manifest, vec![("volume-0.tar".to_owned(), volume_bytes)]);
    let imported = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.82.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));
    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.82.0");
}

/// 两卷包改名后：按上传顺序可成功；逆序上传时按内容 SHA-256 仍可成功。
#[tokio::test]
async fn import_multi_volume_direct_upload_matches_renamed_multi_volume_by_order_and_sha() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let package_len = 65 * 1024 * 1024;
    seed_snapshot_with_package(&database, &root, "1.83.0", vec![0_u8; package_len]).await;
    let server = server(Arc::clone(&state));
    let (exported, manifest, volumes) =
        export_multi_volume_parts(&server, "maxVolumeSizeBytes=67108864").await;
    assert_eq!(exported["data"]["totalVolumes"], json!(2));
    assert_eq!(volumes.len(), 2);

    clear_snapshots(&database).await;
    let ordered: Vec<(String, Vec<u8>)> = volumes
        .iter()
        .enumerate()
        .map(|(index, (_, bytes))| (format!("ordered-{index}.tar"), bytes.clone()))
        .collect();
    let form = multi_volume_form(&manifest, ordered);
    let imported = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.83.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));

    clear_snapshots(&database).await;
    let reversed: Vec<(String, Vec<u8>)> = volumes
        .iter()
        .rev()
        .enumerate()
        .map(|(index, (_, bytes))| (format!("reversed-{index}.tar"), bytes.clone()))
        .collect();
    let form = multi_volume_form(&manifest, reversed);
    let imported = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"][0]["version"], "1.83.0");
    assert_eq!(body["data"][0]["importedFiles"], json!(1));
    let rows = rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.83.0");
}

/// 直传多卷的拒绝路径：摘要命中多候选、重复上传、内容不符与缺卷。
#[tokio::test]
async fn import_multi_volume_direct_upload_rejects_conflicts_duplicates_and_missing() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    // 同一摘要命中两个未占用候选分卷。
    let manifest = synthetic_multi_volume_manifest(&[("vol-a.tar", b"aaa"), ("vol-b.tar", b"aaa")]);
    let form = multi_volume_form(
        &manifest,
        vec![
            ("renamed-a.tar".to_owned(), b"aaa".to_vec()),
            ("renamed-b.tar".to_owned(), b"bbb".to_vec()),
        ],
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("命中多个候选分卷"),
        "错误信息应说明多候选冲突: {body}"
    );

    // 重复上传同一内容（即使改名或同名）必须拒绝，不能重复占用。
    let manifest = synthetic_multi_volume_manifest(&[("vol-a.tar", b"aaa"), ("vol-b.tar", b"bbb")]);
    let form = multi_volume_form(
        &manifest,
        vec![
            ("dup.tar".to_owned(), b"aaa".to_vec()),
            ("dup.tar".to_owned(), b"aaa".to_vec()),
        ],
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("重复上传分卷内容"),
        "错误信息应说明重复上传: {body}"
    );

    // 精确文件名重复上传也必须拒绝。
    let manifest = synthetic_multi_volume_manifest(&[("vol-a.tar", b"aaa"), ("vol-b.tar", b"bbb")]);
    let form = multi_volume_form(
        &manifest,
        vec![
            ("vol-a.tar".to_owned(), b"aaa".to_vec()),
            ("vol-a.tar".to_owned(), b"bbb".to_vec()),
        ],
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("重复上传分卷"),
        "错误信息应说明重复上传分卷: {body}"
    );

    // 摘要与大小均不符，顺序兜底也必须严格校验并拒绝。
    let manifest = synthetic_multi_volume_manifest(&[("vol-a.tar", b"aaa"), ("vol-b.tar", b"bbb")]);
    let form = multi_volume_form(
        &manifest,
        vec![
            ("renamed-a.tar".to_owned(), b"ccc".to_vec()),
            ("renamed-b.tar".to_owned(), b"ddd".to_vec()),
        ],
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("内容与清单不匹配"),
        "错误信息应说明内容不匹配: {body}"
    );

    // 少于清单声明的卷数属于缺卷，返回 40004。
    let manifest = synthetic_multi_volume_manifest(&[("vol-a.tar", b"aaa"), ("vol-b.tar", b"bbb")]);
    let form = multi_volume_form(
        &manifest,
        vec![("renamed-a.tar".to_owned(), b"aaa".to_vec())],
    );
    let response = server
        .post("/api/rustup-repositories/rustup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40004");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("缺少清单声明的分卷"),
        "错误信息应说明缺卷: {body}"
    );
}
