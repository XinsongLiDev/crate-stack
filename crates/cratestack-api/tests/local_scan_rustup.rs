//! 本地扫描 rustup 分支集成测试。
//!
//! 覆盖收件箱 rustup 单文件导入、manifest 快照重建与 channel 指针恢复、
//! 正式存储对账三条链路。需要本地 PostgreSQL，数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::artifact::{Column as ArtifactColumn, Entity as ArtifactEntity};
use cratestack_infra::entity::rustup_channel_pointer::{
    Column as PointerColumn, Entity as PointerEntity,
};
use cratestack_infra::entity::rustup_package_file::{Column as FileColumn, Entity as FileEntity};
use cratestack_infra::entity::rustup_snapshot::{
    Column as SnapshotColumn, Entity as SnapshotEntity,
};
use cratestack_infra::entity::rustup_target_matrix::{
    Column as MatrixColumn, Entity as MatrixEntity,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    Set,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 本地扫描集成测试", "cratestack_scan_rustup_it")
            .subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.local_scan.stable_quiet_period_ms = 0;
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

fn inbox_root(state: &AppState) -> PathBuf {
    state
        .config()
        .local_scan
        .effective_import_inbox_root(&state.storage().root().to_path_buf())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

const PACKAGE_NAME: &str = "rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";

/// 生成指向本地包文件的 manifest 文本。
fn manifest_text(package_sha256: &str, package_size: usize) -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str(&format!(
        "xz_url = \"https://static.rust-lang.org/dist/2024-06-13/{PACKAGE_NAME}\"\n"
    ));
    text.push_str(&format!("xz_hash = \"{package_sha256}\"\n"));
    text.push_str(&format!("xz_size = {package_size}\n"));
    text
}

/// 规范布局下的 manifest 相对路径。
const MANIFEST_RELATIVE: &str = "rustup/dist-cache/dist/2024-06-13/channel-rust-stable.toml";
/// 规范布局下的包文件相对路径。
const PACKAGE_RELATIVE: &str =
    "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";

/// 在 dist-cache 写入 manifest 与包文件，返回包文件字节与 sha256。
///
/// 必须写在 `dist-cache/dist/` 下：代理的缓存键恒为 `dist/{rel}`。
fn write_manifest_snapshot(root: &std::path::Path) -> (Vec<u8>, String) {
    let package = b"fake-rust-package-bytes".to_vec();
    let sha = sha256_hex(&package);
    let body = manifest_text(&sha, package.len());
    let manifest_path = root.join(MANIFEST_RELATIVE);
    std::fs::create_dir_all(manifest_path.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&manifest_path, body).expect("写入 manifest 失败");
    let package_path = root.join(PACKAGE_RELATIVE);
    std::fs::write(&package_path, &package).expect("写入包文件失败");
    (package, sha)
}

#[tokio::test]
async fn import_inbox_imports_rustup_file() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let files_dir = inbox_root(&state).join("rustup-files");
    std::fs::create_dir_all(&files_dir).expect("创建收件箱目录失败");
    let file = files_dir.join(PACKAGE_NAME);
    std::fs::write(&file, b"rustup-payload").expect("写入 rustup 文件失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 1, "{body}");
    assert_eq!(body["data"]["moved"], 1);
    assert!(!file.exists(), "已导入文件应被归档");

    let artifacts = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(2))
        .all(&database)
        .await
        .expect("查询制品失败");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].file_name, PACKAGE_NAME);
    assert!(artifacts[0].storage_path.starts_with("rustup/uploads/"));
}

/// 内网离线场景：`intranet` 模式关闭出网能力，但 rustup 单文件的本地扫描导入必须照常可用。
#[tokio::test]
async fn intranet_mode_still_imports_local_rustup_file() {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过内网 rustup 本地扫描集成测试",
            "cratestack_scan_rustup_intranet_it",
        )
        .subdirs(&["cargo"]),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Intranet;
            config.local_scan.stable_quiet_period_ms = 0;
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await;
    let Some(env) = env else {
        return;
    };
    let state = env.state;
    let database = env.database;
    let server = server(Arc::clone(&state));
    let files_dir = inbox_root(&state).join("rustup-files");
    std::fs::create_dir_all(&files_dir).expect("创建收件箱目录失败");
    let file = files_dir.join(PACKAGE_NAME);
    std::fs::write(&file, b"rustup-payload").expect("写入 rustup 文件失败");

    let response = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(
        body["data"]["imported"], 1,
        "内网模式下必须能导入 rustup 文件：{body}"
    );
    assert_eq!(body["data"]["skipped"], 0);
    assert!(!file.exists(), "已导入文件应被归档");

    let artifacts = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(2))
        .all(&database)
        .await
        .expect("查询制品失败");
    assert_eq!(artifacts.len(), 1);
    assert!(artifacts[0].storage_path.starts_with("rustup/uploads/"));
}

#[tokio::test]
async fn import_inbox_reports_duplicate_rustup_file_as_skipped() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let files_dir = inbox_root(&state).join("rustup-files");
    std::fs::create_dir_all(&files_dir).expect("创建收件箱目录失败");
    let file = files_dir.join(PACKAGE_NAME);
    std::fs::write(&file, b"rustup-duplicate-payload").expect("写入 rustup 文件失败");

    let first: Value = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await
        .json();
    assert_eq!(first["data"]["imported"], 1, "{first}");
    assert_eq!(first["data"]["items"].as_array().map(Vec::len), Some(1));

    std::fs::write(&file, b"rustup-duplicate-payload").expect("再次写入 rustup 文件失败");
    let second: Value = server
        .post("/api/local-scans/import-inbox")
        .json(&json!({ "dryRun": false }))
        .await
        .json();
    assert_eq!(second["data"]["imported"], 0, "{second}");
    assert_eq!(second["data"]["skipped"], 1, "{second}");
    assert_eq!(second["data"]["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(second["data"]["items"][0]["status"], 2);
    assert!(!file.exists(), "重复文件也应归档");
}

#[tokio::test]
async fn storage_reconcile_creates_snapshot_and_promotes_channel() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    write_manifest_snapshot(&root);
    let server = server(Arc::clone(&state));

    // 从本地 manifest 重建快照只发生在存储对账流程，元数据重建只刷新已有记录。
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "{body}");
    assert!(body["data"]["imported"].as_i64().unwrap_or(0) > 0, "{body}");

    let snapshots = SnapshotEntity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(snapshots.len(), 1);
    let snapshot = &snapshots[0];
    assert_eq!(snapshot.version, "1.79.0");
    assert_eq!(
        snapshot.requested_version.as_deref(),
        Some("stable-2024-06-13")
    );
    assert_eq!(snapshot.version_key.as_deref(), Some("stable-2024-06-13"));
    assert_eq!(snapshot.channel, "stable");
    assert_eq!(snapshot.total_files, 1);
    assert_eq!(snapshot.downloaded_files, 1);
    assert_eq!(snapshot.status, 3);
    assert!(snapshot.manifest_path.is_some());

    let files = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 3);
    assert!(files[0].storage_path.is_some());

    let matrix = MatrixEntity::find()
        .filter(MatrixColumn::SnapshotId.eq(snapshot.id))
        .count(&database)
        .await
        .expect("统计矩阵失败");
    assert!(matrix >= 1);

    let pointer = PointerEntity::find()
        .filter(PointerColumn::Channel.eq("stable"))
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("未恢复 channel 指针");
    assert_eq!(pointer.version, "1.79.0");
    assert_eq!(pointer.status, 4);
}

#[tokio::test]
async fn storage_reconcile_marks_local_scope_and_promotes_scoped_channel() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let manifest_dir = root.join("rustup/dist-cache/dist/2024-06-13");
    std::fs::create_dir_all(&manifest_dir).expect("创建 manifest 目录失败");
    let mut body = String::new();
    for name in ["rust", "rustc", "cargo", "rust-std", "clippy"] {
        let file_name = format!("{name}-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
        let bytes = format!("fake-{name}-package-bytes").into_bytes();
        let sha = sha256_hex(&bytes);
        body.push_str(&format!(
            "[pkg.{name}]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n[pkg.{name}.target.x86_64-unknown-linux-gnu]\navailable = true\nxz_url = \"https://static.rust-lang.org/dist/2024-06-13/{file_name}\"\nxz_hash = \"{sha}\"\nxz_size = {}\n",
            bytes.len()
        ));
        // clippy 故意缺失，验证只有本地已发现文件进入选中范围。
        if name != "clippy" {
            std::fs::write(manifest_dir.join(&file_name), &bytes).expect("写入包文件失败");
        }
    }
    // 同文件名、不同 target/URL 的文件都必须保留，不能按文件名去重丢行。
    body.push_str("[pkg.rust-docs]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let file_name = "rust-docs-1.79.0-shared.tar.xz";
        body.push_str(&format!(
            "[pkg.rust-docs.target.{target}]\navailable = true\nxz_url = \"https://static.rust-lang.org/dist/2024-06-13/{target}/{file_name}\"\nxz_hash = \"{}\"\nxz_size = 1\n",
            sha256_hex(b"missing-rust-docs")
        ));
    }
    std::fs::write(manifest_dir.join("channel-rust-stable.toml"), body)
        .expect("写入 manifest 失败");

    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "{body}");

    let snapshot = SnapshotEntity::find()
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("缺少快照");
    assert_eq!(
        snapshot.status, 3,
        "部分本地文件也应进入 SUCCESS 待提升范围"
    );
    assert_eq!(snapshot.total_files, 4, "应只统计选中的本地文件");
    assert_eq!(snapshot.downloaded_files, 4);

    let files = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.iter().filter(|file| file.selected).count(), 4);
    assert!(
        files
            .iter()
            .any(|file| file.package_name == "clippy" && !file.selected)
    );
    assert_eq!(
        files
            .iter()
            .filter(|file| file.package_name == "rust-docs")
            .count(),
        2,
        "同文件名不同 target/URL 的包文件都必须保留"
    );
    assert!(
        files
            .iter()
            .filter(|file| !file.selected)
            .all(|file| file.error_message.is_none()),
        "未选中范围的文件不应带缺失等待重新下载提示"
    );

    let files_response = server
        .get(&format!(
            "/api/rustup/snapshots/{}/files?size=50",
            snapshot.id
        ))
        .await;
    files_response.assert_status_ok();
    let files_body: Value = files_response.json();
    assert_eq!(
        files_body["data"]["summary"]["missingFiles"],
        json!(0),
        "未选中文件的缺失不应计入范围内缺失统计: {files_body}"
    );
    let clippy_item = files_body["data"]["page"]["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["packageName"] == "clippy"))
        .expect("应返回 clippy 包文件");
    assert_eq!(clippy_item["selected"], json!(false));
    assert_eq!(clippy_item["cacheState"], json!(2));

    let pointer = PointerEntity::find()
        .filter(PointerColumn::Channel.eq("stable"))
        .one(&database)
        .await
        .expect("查询 channel 指针失败")
        .expect("未恢复 channel 指针");
    assert_eq!(pointer.version, "1.79.0");
    assert_eq!(pointer.scope_kind, 1, "部分本地缓存必须按选中范围提升");
    assert_eq!(pointer.scope_file_count, 4);
    assert_eq!(pointer.status, 4);

    // 派生清单保留选中平台的全部组件元数据（含未选中的 clippy），
    // 避免已提升通道的客户端 `rustup component add` 报组件不存在。
    let manifest_path = pointer.manifest_path.clone().expect("派生清单路径");
    let derived = std::fs::read_to_string(root.join(&manifest_path)).expect("读取派生清单失败");
    assert!(derived.contains("clippy"), "{derived}");
    assert!(derived.contains("rust-docs"), "{derived}");
    assert!(!derived.contains("aarch64-unknown-linux-gnu"), "{derived}");

    // 已选中的本地文件被删除后再次对账，应退出选中范围并清空缺失提示。
    let cargo_relative =
        "rustup/dist-cache/dist/2024-06-13/cargo-1.79.0-x86_64-unknown-linux-gnu.tar.xz";
    std::fs::remove_file(root.join(cargo_relative)).expect("删除 cargo 包文件失败");
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let cargo = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .filter(FileColumn::PackageName.eq("cargo"))
        .one(&database)
        .await
        .expect("查询 cargo 包文件失败")
        .expect("缺少 cargo 包文件");
    assert!(!cargo.selected, "缺失文件应退出选中范围");
    assert_eq!(cargo.status, 1, "缺失文件应回到待下载状态");
    assert_eq!(cargo.error_message, None, "未选中文件不应保留缺失提示");
}

#[tokio::test]
async fn storage_reconcile_reports_manifest_outside_dist_directory() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    // 少一层 dist/：即使能解析出快照，代理也读不到，必须显式报失败。
    let package = b"fake-rust-package-bytes";
    let sha = sha256_hex(package);
    let misplaced = root.join("rustup/dist-cache/2024-06-13/channel-rust-stable.toml");
    std::fs::create_dir_all(misplaced.parent().expect("manifest 目录"))
        .expect("创建 manifest 目录失败");
    std::fs::write(&misplaced, manifest_text(&sha, package.len())).expect("写入 manifest 失败");
    let server = server(Arc::clone(&state));

    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("扫描条目");
    let item = items
        .iter()
        .find(|item| {
            item["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("channel-rust-stable.toml"))
        })
        .expect("应报告放错层级的 manifest");
    assert_eq!(item["status"], 3, "{body}");
    assert!(
        item["message"]
            .as_str()
            .is_some_and(|message| message.contains("rustup/dist-cache/dist/")),
        "{body}"
    );
}

#[tokio::test]
async fn storage_reconcile_relinks_package_file_and_registers_artifact() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let (package, sha) = write_manifest_snapshot(&root);
    let now = cratestack_common::time::now().fixed_offset();
    let snapshot = cratestack_infra::entity::rustup_snapshot::ActiveModel {
        requested_version: Set(Some("1.79.0".to_owned())),
        version: Set("1.79.0".to_owned()),
        version_key: Set(Some("1.79.0".to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-06-13".to_owned())),
        sync_mode: Set(1),
        // 不能用 RUNNING(2)：统计刷新按 语义会跳过运行中的快照。
        status: Set(1),
        release_status: Set(Some(3)),
        promoted_channel: Set(None),
        total_files: Set(0),
        downloaded_files: Set(0),
        failed_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        manifest_path: Set(Some(MANIFEST_RELATIVE.to_owned())),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入快照失败");
    FileEntity::insert(cratestack_infra::entity::rustup_package_file::ActiveModel {
        snapshot_id: Set(snapshot.id),
        package_name: Set("rustc".to_owned()),
        component_kind: Set("package".to_owned()),
        host_triple: Set(Some("x86_64-unknown-linux-gnu".to_owned())),
        target_triple: Set(None),
        file_name: Set(PACKAGE_NAME.to_owned()),
        upstream_url: Set(format!(
            "https://static.rust-lang.org/dist/2024-06-13/{PACKAGE_NAME}"
        )),
        storage_path: Set(None),
        sha256: Set(Some(sha)),
        size_bytes: Set(package.len() as i64),
        available: Set(true),
        status: Set(1),
        retry_count: Set(0),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
    .exec(&database)
    .await
    .expect("插入包文件失败");

    let server = server(Arc::clone(&state));
    let response = server
        .post("/api/local-scans/storage-reconcile")
        .json(&json!({ "dryRun": false }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["failed"], 0, "{body}");

    let files = FileEntity::find()
        .filter(FileColumn::SnapshotId.eq(snapshot.id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, 3, "包文件应被关联为已下载");
    assert_eq!(files[0].storage_path.as_deref(), Some(PACKAGE_RELATIVE));

    let artifacts = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(2))
        .count(&database)
        .await
        .expect("统计制品失败");
    assert_eq!(artifacts, 1, "应补登记直接拷贝的 rustup 文件");

    let refreshed = SnapshotEntity::find()
        .filter(SnapshotColumn::Id.eq(snapshot.id))
        .one(&database)
        .await
        .expect("查询快照失败")
        .expect("快照不存在");
    assert_eq!(refreshed.downloaded_files, 1);
    assert_eq!(refreshed.status, 3);
}
