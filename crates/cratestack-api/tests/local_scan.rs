//! 本地扫描集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, PaginatorTrait};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过本地扫描集成测试", "cratestack_scan_it").subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.local_scan.stable_quiet_period_ms = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 准备内网模式（`intranet`）的集成测试环境。
async fn prepare_with_intranet() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过内网本地扫描集成测试", "cratestack_scan_intranet_it")
            .subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Intranet;
            config.local_scan.stable_quiet_period_ms = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 构造合法 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    crate_archive_with_description(name, version, "测试 crate")
}

/// 构造带指定描述、摘要不同的 `.crate` 包，用于制造同版本不同内容的冲突。
fn crate_archive_with_description(name: &str, version: &str, description: &str) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"{description}\"\n"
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

async fn build_bundle(state: &AppState) -> Vec<u8> {
    let service = cratestack_cargo::CargoRepositoryExportService::new(
        state.require_database().expect("数据库未初始化").clone(),
        state.storage().clone(),
        state.export_capacity().clone(),
    );
    let archive = crate_archive("beta", "0.1.0");
    let file = state
        .storage()
        .resolve(Path::new("tmp/local-scan-test-beta-0.1.0.crate"))
        .expect("解析测试包路径失败");
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("创建测试包目录失败");
    }
    std::fs::write(&file, &archive).expect("写入测试包失败");
    let files = vec![("beta-0.1.0.crate".to_owned(), file.clone())];
    let packed = service
        .pack(Some("hosted"), files)
        .await
        .expect("打包离线包失败");
    let _ = std::fs::remove_file(&file);
    let path = state
        .storage()
        .resolve(Path::new(&packed.relative_path))
        .expect("解析离线包路径失败");
    std::fs::read(path).expect("读取离线包失败")
}

fn inbox_root(state: &AppState) -> PathBuf {
    state
        .config()
        .local_scan
        .effective_import_inbox_root(&state.storage().root().to_path_buf())
}

#[tokio::test]
async fn config_reports_storage_and_inbox_roots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let response = server.get("/api/local-scans/config").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["enabled"], false);
    assert_eq!(body["data"]["stableQuietPeriodMillis"], 0);
    let inbox = body["data"]["importInboxRoot"]
        .as_str()
        .expect("缺少收件箱路径");
    assert!(
        inbox.ends_with("/import-inbox"),
        "unexpected inbox: {inbox}"
    );
    let storage = body["data"]["storageRoot"].as_str().expect("缺少存储路径");
    assert_eq!(storage, root.to_string_lossy().replace('\\', "/").as_str());
    assert_eq!(body["data"]["fixedDelay"], "PT3600S");
    // prepare() 预建了 cargo/，因此存储根可用、只有 rustup/ 缺失。
    assert_eq!(body["data"]["storageRootExists"], true);
    assert_eq!(body["data"]["hasCargoDir"], true);
    assert_eq!(body["data"]["hasRustupDir"], false);
}

#[tokio::test]
async fn config_reports_missing_storage_root_and_scan_rejects_it() {
    let Some(database) = common::prepare_database(common::EnvOptions::new(
        "跳过本地扫描集成测试",
        "cratestack_scan_missing",
    ))
    .await
    else {
        return;
    };
    let mut config = cratestack_config::Config::default();
    config.database.url = cratestack_infra::testing::database_url();
    config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
    config.local_scan.stable_quiet_period_ms = 0;
    // 故意指向一个不存在的目录：模拟 storage.root 用相对路径、进程工作目录又不对的情况。
    let missing = std::env::temp_dir().join(format!(
        "cratestack-scan-missing-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default()
    ));
    config.storage.root = missing.clone();
    let state = Arc::new(AppState::with_database(config, database));
    let server = server(Arc::clone(&state));

    let response = server.get("/api/local-scans/config").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["storageRootExists"], false);
    assert_eq!(body["data"]["hasCargoDir"], false);
    assert_eq!(body["data"]["hasRustupDir"], false);

    for path in [
        "/api/local-scans/rebuild-metadata",
        "/api/local-scans/storage-reconcile",
    ] {
        let response = server.post(path).json(&json!({ "dryRun": true })).await;
        response.assert_status_conflict();
        let body: Value = response.json();
        assert_eq!(body["code"], "40905");
        let message = body["message"].as_str().expect("缺少错误消息");
        assert!(
            message.contains("存储根目录不存在"),
            "unexpected message: {message}"
        );
        assert!(
            message.contains(missing.to_string_lossy().replace('\\', "/").as_str()),
            "message should carry the resolved path: {message}"
        );
        assert!(
            message.contains("CRATESTACK_STORAGE__ROOT"),
            "message should tell how to override: {message}"
        );
    }
}

/// 空收件箱不应逐个目录空等静默期（4 个子目录 × 静默期）。
#[tokio::test]
async fn empty_inbox_scan_does_not_wait_for_quiet_period() {
    let Some((state, _database, _root)) = common::prepare_with(
        common::EnvOptions::new("跳过空收件箱扫描集成测试", "cratestack_scan_empty_it")
            .subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            // 刻意保留默认量级的静默期：空目录必须立即返回。
            config.local_scan.stable_quiet_period_ms = 3_000;
        },
    )
    .await
    .map(|env| (env.state, env.database, env.root)) else {
        return;
    };
    let server = server(Arc::clone(&state));
    // 先让收件箱的四个子目录都建好，确保扫描真的遍历到它们。
    server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await
        .assert_status_ok();

    let started = std::time::Instant::now();
    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFiles"], 0);
    assert!(
        started.elapsed() < std::time::Duration::from_millis(3_000),
        "空收件箱扫描不应等待静默期，实际耗时 {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn import_inbox_dry_run_reports_candidates() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let inbox = inbox_root(&state);
    let crate_dir = inbox.join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    std::fs::write(
        crate_dir.join("alpha-0.1.0.crate"),
        crate_archive("alpha", "0.1.0"),
    )
    .expect("写入 crate 失败");

    let response = server.post("/api/local-scans/import-inbox").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scanType"], 1);
    assert_eq!(body["data"]["dryRun"], true);
    assert_eq!(body["data"]["scannedFiles"], 1);
    assert_eq!(body["data"]["skipped"], 1);
    assert_eq!(body["data"]["imported"], 0);
    assert_eq!(body["data"]["items"][0]["status"], 2);
    assert_eq!(body["data"]["items"][0]["fileType"], 1);
    // 预检模式不得移动文件。
    assert!(crate_dir.join("alpha-0.1.0.crate").is_file());
}

#[tokio::test]
async fn import_inbox_imports_crate_and_archives_it() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let inbox = inbox_root(&state);
    let crate_dir = inbox.join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    let file = crate_dir.join("alpha-0.1.0.crate");
    std::fs::write(&file, crate_archive("alpha", "0.1.0")).expect("写入 crate 失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["moved"], 1);
    assert!(!file.exists(), "已导入文件应被归档");

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 1);
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 1);
}

/// 同一内容重复放入收件箱：应跳过导入、归档源文件，且不在存储中留下孤儿副本。
#[tokio::test]
async fn import_inbox_duplicate_crate_is_skipped_without_orphan_file() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let crate_dir = inbox_root(&state).join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    let file = crate_dir.join("alpha-0.1.0.crate");
    let archive = crate_archive("alpha", "0.1.0");

    std::fs::write(&file, &archive).expect("写入 crate 失败");
    let first = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 0);

    std::fs::write(&file, &archive).expect("再次写入 crate 失败");
    let second = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    second.assert_status_ok();
    let body: Value = second.json();
    assert_eq!(body["data"]["imported"], 0, "重复导入不得重复入库: {body}");
    assert_eq!(body["data"]["skipped"], 1, "重复导入应计为跳过: {body}");
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["failed"], 0);
    assert_eq!(body["data"]["moved"], 1);
    assert!(!file.exists(), "重复文件应被归档而不是留在收件箱");

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 1);
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 1);
    let imports_dir = root.join("cargo/hosted/imports");
    let stored_files = std::fs::read_dir(&imports_dir)
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);
    assert_eq!(stored_files, 1, "跳过导入不应在 imports 目录留下孤儿副本");
}

/// 不同子目录出现同版本但内容不同：保留本地版本，响应报告冲突并清掉重复副本。
#[tokio::test]
async fn import_inbox_same_version_different_content_reports_conflict() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let crate_dir = inbox_root(&state).join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    let first_file = crate_dir.join("alpha-0.1.0.crate");
    std::fs::write(
        &first_file,
        crate_archive_with_description("alpha", "0.1.0", "本地版本"),
    )
    .expect("写入 crate 失败");
    let first = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    first.assert_status_ok();
    let body: Value = first.json();
    assert_eq!(body["data"]["imported"], 1);

    let original = cratestack_infra::entity::artifact::Entity::find()
        .one(&database)
        .await
        .expect("读取制品失败")
        .expect("缺少制品记录");
    let original_sha = original.sha256.clone();

    let nested = crate_dir.join("nested");
    std::fs::create_dir_all(&nested).expect("创建子目录失败");
    let conflict_file = nested.join("alpha-0.1.0.crate");
    std::fs::write(
        &conflict_file,
        crate_archive_with_description("alpha", "0.1.0", "另一个版本"),
    )
    .expect("写入冲突 crate 失败");

    let second = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    second.assert_status_ok();
    let body: Value = second.json();
    assert_eq!(body["data"]["imported"], 0, "冲突不得覆盖本地版本: {body}");
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 1, "不同内容应计入冲突: {body}");
    assert_eq!(body["data"]["failed"], 0);
    assert_eq!(body["data"]["moved"], 1);
    assert!(!conflict_file.exists(), "冲突文件应被归档而不是留在收件箱");
    let item_message = body["data"]["items"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        item_message.contains("同版本已存在且内容不同"),
        "冲突条目的说明应明确原因: {item_message}"
    );

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .all(&database)
        .await
        .expect("读取版本失败");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].sha256, original_sha, "本地版本摘要不得被替换");
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .all(&database)
        .await
        .expect("读取制品失败");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].sha256, original_sha);
}

/// 文件名与包内元数据不一致时跳过，不登记数据库，也不在存储中留下副本。
#[tokio::test]
async fn import_inbox_filename_mismatch_is_skipped_and_archived() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let crate_dir = inbox_root(&state).join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    let file = crate_dir.join("alpha-0.1.0.crate");
    std::fs::write(&file, crate_archive("beta", "0.1.0")).expect("写入 crate 失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 0);
    assert_eq!(body["data"]["skipped"], 1);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["failed"], 0);
    assert_eq!(body["data"]["moved"], 1);
    assert!(!file.exists(), "文件名不符的文件应被归档");
    let message = body["data"]["items"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.contains("文件名") && message.contains("不一致"),
        "应说明文件名与元数据不一致: {message}"
    );

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 0);
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 0);
    let imports_dir = root.join("cargo/hosted/imports");
    let stored_files = std::fs::read_dir(&imports_dir)
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);
    assert_eq!(stored_files, 0, "跳过文件不应留下孤儿存储副本");
}

/// 内网离线场景：`intranet` 模式关闭出网能力，但本地扫描导入必须照常可用。
#[tokio::test]
async fn intranet_mode_still_imports_local_crates() {
    let Some((state, database, _root)) = prepare_with_intranet().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let crate_dir = inbox_root(&state).join("cargo-crates");
    std::fs::create_dir_all(&crate_dir).expect("创建收件箱目录失败");
    let file = crate_dir.join("offline-0.1.0.crate");
    std::fs::write(&file, crate_archive("offline", "0.1.0")).expect("写入 crate 失败");

    // 先确认环境判定确实是内网：出网能力全部关闭。
    let environment: Value = server.get("/api/system/network-environment").await.json();
    assert_eq!(environment["data"]["environment"], 1);
    assert_eq!(environment["data"]["directUploadAllowed"], false);
    assert_eq!(environment["data"]["onlineRustupAllowed"], false);
    assert_eq!(environment["data"]["cargoProxyFetchAllowed"], false);

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["data"]["imported"], 1,
        "内网模式下本地扫描必须能导入：{body}"
    );
    assert_eq!(body["data"]["failed"], 0);
    assert!(!file.exists(), "已导入文件应被归档");

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 1);
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 1);
}

#[tokio::test]
async fn import_inbox_imports_bundle_directory() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let bundle = build_bundle(&state).await;
    let bundle_dir = inbox_root(&state).join("cargo-bundles");
    std::fs::create_dir_all(&bundle_dir).expect("创建收件箱目录失败");
    std::fs::write(bundle_dir.join("bundle.zip"), bundle).expect("写入离线包失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["items"][0]["fileType"], 2);

    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 1);
}

#[tokio::test]
async fn rebuild_metadata_rejects_foreign_storage_root() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "rootPath": "/tmp", "dryRun": true }))
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "40008");
}

#[tokio::test]
async fn import_inbox_rejects_foreign_root() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "rootPath": "/tmp", "dryRun": true }))
        .await;
    assert_eq!(response.status_code().as_u16(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "40008");
}

#[tokio::test]
async fn rebuild_metadata_reports_missing_records() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    // 先登记一条 artifact，但不落盘文件，模拟本地文件缺失。
    cratestack_infra::entity::artifact::ActiveModel {
        kind: sea_orm::Set(1),
        source: sea_orm::Set(2),
        package_name: sea_orm::Set(Some("ghost".to_owned())),
        package_version: sea_orm::Set(Some("0.1.0".to_owned())),
        file_name: sea_orm::Set("ghost-0.1.0.crate".to_owned()),
        storage_path: sea_orm::Set("cargo/hosted/ghost/0.1.0/ghost-0.1.0.crate".to_owned()),
        size_bytes: sea_orm::Set(10),
        sha256: sea_orm::Set("0".repeat(64)),
        content_type: sea_orm::Set(Some("application/gzip".to_owned())),
        created_at: sea_orm::Set(cratestack_common::time::now().fixed_offset()),
        updated_at: sea_orm::Set(cratestack_common::time::now().fixed_offset()),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入制品失败");

    let response = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "dryRun": true }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFiles"], 1);
    // 元数据重建不删除缺失记录（rebuildArtifactMetadata 传 removeMissingRecords=false），
    // 只把缺失文件记为失败条目并保留数据库记录。
    assert_eq!(body["data"]["failed"], 1);
    assert_eq!(body["data"]["deleted"], 0);
    assert_eq!(body["data"]["items"][0]["status"], 3);
    // 预检不得真正删除记录。
    let count = cratestack_infra::entity::artifact::Entity::find()
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn storage_reconcile_registers_copied_crate() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let target = root.join("cargo/hosted/gamma/0.2.0/gamma-0.2.0.crate");
    std::fs::create_dir_all(target.parent().expect("缺少父目录")).expect("创建目录失败");
    std::fs::write(&target, crate_archive("gamma", "0.2.0")).expect("写入 crate 失败");

    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scanType"], 3);
    assert!(body["data"]["imported"].as_i64().unwrap_or_default() >= 1);
    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(versions, 1);
}

#[tokio::test]
async fn scan_task_runs_and_reports_result() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/local-scans/tasks")
        .json(&json!({ "scanType": 1, "dryRun": true }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["data"]["type"], 5);
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let mut status = 0;
    for _ in 0..200 {
        let fetched = server
            .get(&format!("/api/local-scans/tasks/{job_id}"))
            .await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status, 3, "本地扫描任务应成功结束");
}

#[tokio::test]
async fn scan_task_requires_type_and_rejects_unknown() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let missing = server.post("/api/local-scans/tasks").json(&json!({})).await;
    assert_eq!(missing.status_code().as_u16(), 400);
    let body: Value = missing.json();
    assert_eq!(body["code"], "40006");

    let unknown = server
        .post("/api/local-scans/tasks")
        .json(&json!({ "scanType": 99 }))
        .await;
    assert_eq!(unknown.status_code().as_u16(), 400);
    let body: Value = unknown.json();
    assert_eq!(body["code"], "40003");

    let missing_job = server.get("/api/local-scans/tasks/999999").await;
    assert_eq!(missing_job.status_code().as_u16(), 404);
    let body: Value = missing_job.json();
    assert_eq!(body["code"], "40404");
}

#[tokio::test]
async fn scan_task_cancel_marks_terminal() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let created = server
        .post("/api/local-scans/tasks")
        .json(&json!({ "scanType": 2, "dryRun": true }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let canceled = server
        .post(&format!("/api/local-scans/tasks/{job_id}/cancel"))
        .await;
    canceled.assert_status_ok();
    let body: Value = canceled.json();
    let status = body["data"]["status"].as_i64().unwrap_or_default();
    assert!(status == 5 || status == 3, "unexpected status: {status}");
}

#[tokio::test]
async fn rebuild_metadata_refreshes_crate_version_after_file_change() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let target = root.join("cargo/hosted/hosted/delta/0.1.0/delta-0.1.0.crate");
    std::fs::create_dir_all(target.parent().expect("缺少父目录")).expect("创建目录失败");
    std::fs::write(
        &target,
        crate_archive_with_description("delta", "0.1.0", "v1"),
    )
    .expect("写入 crate 失败");
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let before_artifacts = cratestack_infra::entity::artifact::Entity::find()
        .all(&database)
        .await
        .expect("读取制品失败");
    let artifact_id = before_artifacts[0].id;
    let old_sha = before_artifacts[0].sha256.clone();

    std::fs::write(
        &target,
        crate_archive_with_description("delta", "0.1.0", "v2"),
    )
    .expect("覆盖 crate 失败");
    let response = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "重建不应失败: {body}");

    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .all(&database)
        .await
        .expect("读取制品失败");
    let artifact = artifacts
        .iter()
        .find(|item| item.id == artifact_id)
        .expect("缺少制品");
    assert_ne!(artifact.sha256, old_sha, "制品摘要应随磁盘内容更新");
    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .all(&database)
        .await
        .expect("读取版本失败");
    let version = versions
        .iter()
        .find(|item| item.registry_code == "hosted" && item.crate_name == "delta")
        .expect("缺少版本记录");
    assert_eq!(version.sha256, artifact.sha256, "版本摘要应与制品保持一致");
    assert_eq!(version.size_bytes, artifact.size_bytes);
    assert_eq!(version.storage_path, artifact.storage_path);
}

#[tokio::test]
async fn storage_reconcile_rebuilds_non_default_registry_index() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let target = root.join("cargo/mirror/team/echo/0.1.0/echo-0.1.0.crate");
    std::fs::create_dir_all(target.parent().expect("缺少父目录")).expect("创建目录失败");
    std::fs::write(&target, crate_archive("echo", "0.1.0")).expect("写入 crate 失败");
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let versions = cratestack_infra::entity::crate_version::Entity::find()
        .all(&database)
        .await
        .expect("读取版本失败");
    assert!(
        versions.iter().any(|item| item.registry_code == "team"),
        "应登记非默认 registry 的版本"
    );
    let index_root = root.join("cargo/index/team");
    assert!(index_root.is_dir(), "应重建非默认 registry 的稀疏索引");
    let index_file = index_root.join("ec/ho/echo");
    let content =
        std::fs::read_to_string(&index_file).expect("缺少非默认 registry 的 crate 索引文件");
    let line: Value = serde_json::from_str(content.trim()).expect("索引行不是合法 JSON");
    assert_eq!(line["name"], "echo");
    assert_eq!(line["vers"], "0.1.0");

    // 重建元数据同样应按数据库中已有版本所属的 registry 刷新稀疏索引。
    std::fs::remove_dir_all(&index_root).expect("删除索引目录失败");
    let rebuilt = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "dryRun": false }))
        .await;
    rebuilt.assert_status_ok();
    let content =
        std::fs::read_to_string(&index_file).expect("重建元数据应恢复非默认 registry 索引");
    assert!(
        content.contains("\"vers\":\"0.1.0\""),
        "索引内容应包含版本 0.1.0"
    );
}

#[tokio::test]
async fn storage_reconcile_keeps_missing_record_when_kind_root_is_empty() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let target = root.join("cargo/hosted/gamma/0.2.0/gamma-0.2.0.crate");
    std::fs::create_dir_all(target.parent().expect("缺少父目录")).expect("创建目录失败");
    std::fs::write(&target, crate_archive("gamma", "0.2.0")).expect("写入 crate 失败");
    cratestack_infra::entity::artifact::ActiveModel {
        kind: sea_orm::Set(2),
        source: sea_orm::Set(4),
        package_name: sea_orm::Set(None),
        package_version: sea_orm::Set(None),
        file_name: sea_orm::Set("missing-rustup.tar.xz".to_owned()),
        storage_path: sea_orm::Set("rustup/dist-cache/missing-rustup.tar.xz".to_owned()),
        size_bytes: sea_orm::Set(1),
        sha256: sea_orm::Set("1".repeat(64)),
        content_type: sea_orm::Set(Some("application/octet-stream".to_owned())),
        created_at: sea_orm::Set(cratestack_common::time::now().fixed_offset()),
        updated_at: sea_orm::Set(cratestack_common::time::now().fixed_offset()),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入 rustup 制品失败");

    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let artifacts = cratestack_infra::entity::artifact::Entity::find()
        .all(&database)
        .await
        .expect("读取制品失败");
    assert!(
        artifacts.iter().any(|item| item.kind == 2),
        "rustup 根目录没有文件时不得删除 rustup 制品"
    );
}

#[tokio::test]
async fn sync_scan_rejects_when_lease_is_held() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let now = cratestack_common::time::now().fixed_offset();
    cratestack_infra::entity::local_scan_lease::ActiveModel {
        lock_name: sea_orm::Set("global".to_owned()),
        owner_token: sea_orm::Set(Some("held-by-test".to_owned())),
        expires_at: sea_orm::Set(now.timestamp_millis() + 60_000),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入租约失败");
    let response = server
        .post("/api/local-scans/rebuild-metadata")
        .json(&json!({ "dryRun": true }))
        .await;
    assert_eq!(response.status_code().as_u16(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
}
