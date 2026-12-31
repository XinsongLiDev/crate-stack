//! Cargo 仓库离线包导入导出与异步导出任务集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use axum_test::multipart::{MultipartForm, Part};
use cratestack_api::AppState;
use cratestack_infra::entity::crate_version;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 Cargo 仓库导入导出集成测试", "cratestack_bundle_it"),
        |config| {
            config.export_capacity.min_free_bytes = 0;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 以严格导入配置（`cargo.import.allow_partial = false`）准备环境。
async fn prepare_strict() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 Cargo 严格导入集成测试", "cratestack_strict_it"),
        |config| {
            config.export_capacity.min_free_bytes = 0;
            config.import_capacity.min_free_bytes = 0;
            config.cargo.import.allow_partial = false;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
}

/// 构造一个合法的 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    crate_archive_with_padding(name, version, 0)
}

/// 构造带二进制填充的 `.crate` 包，用于把导出结果撑到多卷。
fn crate_archive_with_padding(name: &str, version: &str, padding: usize) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n"
    );
    let mut payload = Vec::with_capacity(padding);
    let mut state = 0x9e37_79b9_u32;
    while payload.len() < padding {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        payload.extend_from_slice(&state.to_le_bytes());
    }
    payload.truncate(padding);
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
        if !payload.is_empty() {
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    format!("{name}-{version}/payload.bin"),
                    payload.as_slice(),
                )
                .expect("写入 tar 失败");
        }
        builder.finish().expect("结束 tar 失败");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("写入 gzip 失败");
    encoder.finish().expect("结束 gzip 失败")
}

/// 在存储根目录下写入 crate 文件并返回（相对路径, 大小, SHA-256）。
async fn write_crate(
    state: &AppState,
    registry: &str,
    name: &str,
    version: &str,
) -> (String, i64, String) {
    write_crate_with_padding(state, registry, name, version, 0).await
}

async fn write_crate_with_padding(
    state: &AppState,
    registry: &str,
    name: &str,
    version: &str,
    padding: usize,
) -> (String, i64, String) {
    let bytes = crate_archive_with_padding(name, version, padding);
    let relative = format!("cargo/{registry}/{name}/{version}/{name}-{version}.crate");
    let storage = state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入 crate 失败");
    (relative, stored.size as i64, stored.sha256)
}

async fn seed_version(
    database: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    version: &str,
    storage_path: &str,
    size_bytes: i64,
    sha256: &str,
) {
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set(registry.to_owned()),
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
        size_bytes: sea_orm::Set(size_bytes),
        sha256: sea_orm::Set(sha256.to_owned()),
        file_name: sea_orm::Set(format!("{crate_name}-{version}.crate")),
        storage_path: sea_orm::Set(storage_path.to_owned()),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(database)
    .await
    .expect("插入版本失败");
}

async fn seed_demo(state: &AppState, database: &DatabaseConnection) {
    let (path, size, sha) = write_crate(state, "hosted", "demo", "0.1.0").await;
    seed_version(database, "hosted", "demo", "0.1.0", &path, size, &sha).await;
}

#[tokio::test]
async fn export_then_import_roundtrip() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/cargo-repositories/hosted/export").await;
    exported.assert_status_ok();
    let content_type = exported
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(content_type, "application/octet-stream");
    let bytes = exported.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出结果必须是 zip 包");

    // 导入到同名仓库：版本已存在且摘要一致，应计入 skipped。
    let form =
        MultipartForm::new().add_part("file", Part::bytes(bytes.clone()).file_name("bundle.zip"));
    let imported = server
        .post("/api/cargo-repositories/hosted/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 0);
    assert_eq!(body["data"]["skipped"], 1);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["completeness"]["checkedVersions"], 1);

    // 导入到另一个仓库：应真正写入并登记版本。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.zip"));
    let imported = server
        .post("/api/cargo-repositories/backup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2);
}

/// 同版本不同内容再次导入：不报错、不覆盖已有版本，只把差异计入 conflicts。
#[tokio::test]
async fn repeat_import_reports_conflict_without_overwriting() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/cargo-repositories/hosted/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();

    // 目标仓库里预置同名同版本、但摘要不同的行，模拟「同一版本被重新打包」。
    seed_version(
        &database,
        "conflict",
        "demo",
        "0.1.0",
        "cargo/conflict/hosted/demo-0.1.0.crate",
        16,
        "0000000000000000000000000000000000000000000000000000000000000000",
    )
    .await;

    let form =
        MultipartForm::new().add_part("file", Part::bytes(bundle.clone()).file_name("bundle.zip"));
    let imported = server
        .post("/api/cargo-repositories/conflict/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 0);
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 1);

    // 已有版本行不得被覆盖：摘要与存储路径保持原值。
    let row = crate_version::Entity::find()
        .filter(crate_version::Column::RegistryCode.eq("conflict"))
        .one(&database)
        .await
        .expect("查询版本失败")
        .expect("版本行应仍然存在");
    assert_eq!(
        row.sha256,
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
    assert_eq!(row.storage_path, "cargo/conflict/hosted/demo-0.1.0.crate");

    // 再次导入同一个包：仍然稳定返回 conflicts=1，不会累加新行。
    let form = MultipartForm::new().add_part("file", Part::bytes(bundle).file_name("bundle.zip"));
    let again = server
        .post("/api/cargo-repositories/conflict/import")
        .multipart(form)
        .await;
    again.assert_status_ok();
    let body: Value = again.json();
    assert_eq!(body["data"]["conflicts"], 1);
    let count = crate_version::Entity::find()
        .filter(crate_version::Column::RegistryCode.eq("conflict"))
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 1, "重复导入冲突版本不得新增行");
}

#[tokio::test]
async fn pack_then_import_registers_crates() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("beta", "0.2.0")).file_name("beta-0.2.0.crate"),
        );
    let packed = server
        .post("/api/cargo-repositories/packed/bundles/pack")
        .multipart(form)
        .await;
    packed.assert_status_ok();
    let bytes = packed.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "打包结果必须是 zip 包");

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("packed.zip"));
    let imported = server
        .post("/api/cargo-repositories/packed/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 2);
    assert_eq!(body["data"]["conflicts"], 0);
}

#[tokio::test]
async fn export_task_creates_and_downloads_bundle() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let database = state.require_database().expect("数据库未初始化").clone();
    seed_demo(&state, &database).await;
    let server = server(state);

    let created = server
        .post("/api/cargo-repositories/export-tasks")
        .json(&json!({ "registryCode": "hosted" }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["type"], 8);
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let mut status = 0;
    let mut result: Value = Value::Null;
    for _ in 0..100 {
        let fetched = server
            .get(&format!("/api/cargo-repositories/export-tasks/{job_id}"))
            .await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            result = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "导出任务未成功: {result}");

    let downloaded = server
        .get(&format!(
            "/api/cargo-repositories/export-tasks/{job_id}/download"
        ))
        .await;
    downloaded.assert_status_ok();
    let bytes = downloaded.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出任务下载结果必须是 zip 包");

    let result_json = result["resultJson"].as_str().expect("缺少任务结果");
    let parsed: Value = serde_json::from_str(result_json).expect("任务结果不是合法 JSON");
    let artifacts = parsed["artifacts"].as_array().expect("缺少制品列表");
    assert_eq!(artifacts.len(), 1);
    let file_name = artifacts[0]["fileName"].as_str().expect("缺少制品文件名");
    let artifact = server
        .get(&format!(
            "/api/cargo-repositories/export-tasks/{job_id}/artifacts/{file_name}/download"
        ))
        .await;
    artifact.assert_status_ok();
    assert_eq!(&artifact.as_bytes()[..2], b"PK");
    let etag = artifact
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "ETag 必须带引号: {etag}"
    );
}

#[tokio::test]
async fn import_without_file_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_text("note", "empty");
    let response = server
        .post("/api/cargo-repositories/hosted/import")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

/// 包内某条 crate 内容损坏时默认跳过该条并继续导入其余条目。
#[tokio::test]
async fn import_skips_corrupted_entry_and_keeps_others() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let alpha = crate_archive("alpha", "0.1.0");
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(alpha.clone()).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("beta", "0.2.0")).file_name("beta-0.2.0.crate"),
        );
    let packed = server
        .post("/api/cargo-repositories/packed/bundles/pack")
        .multipart(form)
        .await;
    packed.assert_status_ok();
    let mut bytes = packed.as_bytes().to_vec();

    // 把 alpha 的落盘内容翻转一个字节：字节数不变，但摘要与 manifest 不符。
    let offset = bytes
        .windows(alpha.len())
        .position(|window| window == alpha.as_slice())
        .expect("打包结果中应包含 alpha 原始内容");
    let target = offset + alpha.len() / 2;
    bytes[target] ^= 0xff;

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("broken.zip"));
    let imported = server
        .post("/api/cargo-repositories/lenient/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 1, "beta 仍应正常导入");
    let entries = body["data"]["skippedEntries"]
        .as_array()
        .expect("需要返回跳过明细");
    assert_eq!(entries.len(), 1, "损坏的 alpha 应被跳过: {body}");
    assert_eq!(entries[0]["crateName"], "alpha");
    assert_eq!(
        entries[0]["path"], "crates/alpha/0.1.0/alpha-0.1.0.crate",
        "跳过明细必须带包内路径"
    );
    assert!(
        entries[0]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("SHA-256"),
        "内容被篡改应按摘要不符跳过: {}",
        entries[0]["reason"]
    );
}

/// 严格导入在后续条目失败时，应清理本次已解压落盘的前序条目文件。
#[tokio::test]
async fn strict_import_cleans_files_extracted_before_failure() {
    let Some((state, database, root)) = prepare_strict().await else {
        return;
    };
    let alpha = crate_archive("alpha", "0.1.0");
    let beta = crate_archive("beta", "0.2.0");
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(alpha.clone()).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(beta.clone()).file_name("beta-0.2.0.crate"),
        );
    let packed = server
        .post("/api/cargo-repositories/packed/bundles/pack")
        .multipart(form)
        .await;
    packed.assert_status_ok();
    let mut bytes = packed.as_bytes().to_vec();

    // 破坏 beta，让 alpha 先通过并落盘，随后 beta 触发严格模式失败。
    let offset = bytes
        .windows(beta.len())
        .position(|window| window == beta.as_slice())
        .expect("打包结果中应包含 beta 原始内容");
    bytes[offset + beta.len() / 2] ^= 0xff;

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("broken.zip"));
    let imported = server
        .post("/api/cargo-repositories/strict/import")
        .multipart(form)
        .await;
    assert!(
        !imported.status_code().is_success(),
        "严格导入损坏包不应成功: {}",
        imported.text()
    );

    let imports_root = root.join("cargo/strict/imports");
    let leftover: Vec<_> = match std::fs::read_dir(&imports_root) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("读取导入目录失败: {error}"),
    };
    assert!(
        leftover.is_empty(),
        "严格导入失败后不得遗留已解压文件: {leftover:?}"
    );
    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 0, "严格导入失败不得登记任何版本");
}

/// 全部文件都不是 .crate 时逐个跳过，结果为空包。
#[tokio::test]
async fn pack_skips_non_crate_files_and_fails_when_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_part(
        "files",
        Part::bytes(b"not a crate".to_vec()).file_name("readme.txt"),
    );
    let response = server
        .post("/api/cargo-repositories/hosted/bundles/pack")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("已跳过 1 个文件"),
        "空包错误需要带上跳过数量: {body}"
    );
}

/// 目录批量上传混入非 .crate 文件时：合法 crate 照常打包，跳过的文件通过响应头回传。
#[tokio::test]
async fn pack_reports_skipped_files_in_headers() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(b"# readme".to_vec()).file_name("README.md"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        );
    let packed = server
        .post("/api/cargo-repositories/hosted/bundles/pack")
        .multipart(form)
        .await;
    packed.assert_status_ok();
    let bytes = packed.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "打包结果必须是 zip 包");
    let skipped_count = packed
        .headers()
        .get("x-pack-skipped-count")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(skipped_count, "2", "README 与重复 crate 都应计入跳过");
    let skipped_files = packed
        .headers()
        .get("x-pack-skipped-files")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        skipped_files.contains("README.md"),
        "跳过头需要列出非 .crate 文件: {skipped_files}"
    );

    // 只有 alpha 进入包内。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("packed.zip"));
    let imported = server
        .post("/api/cargo-repositories/packed/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 1);
}

/// 多卷导出的最小单卷上限（64 MiB），与 MIN_VOLUME_SIZE_BYTES 一致。
const MIN_VOLUME_BYTES: i64 = 64 * 1024 * 1024;

/// 轮询导出任务直到完成，返回任务快照。
async fn wait_export_task(server: &TestServer, job_id: i64) -> Value {
    let mut status = 0;
    let mut snapshot = Value::Null;
    // 低配 Windows 或测试并发较高时导出可能超过 10 秒，放宽到 60 秒。
    for _ in 0..1200 {
        let fetched = server
            .get(&format!("/api/cargo-repositories/export-tasks/{job_id}"))
            .await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            snapshot = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "导出任务未成功: {snapshot}");
    snapshot
}

#[tokio::test]
async fn multi_volume_export_splits_and_imports() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    // 两个约 33 MiB 的 crate：单卷放得下，两卷合计超过 64 MiB，必然切成两卷。
    let payload_bytes = 33 * 1024 * 1024;
    for (name, version) in [("bulk-a", "0.1.0"), ("bulk-b", "0.2.0")] {
        let (path, size, sha) =
            write_crate_with_padding(&state, "hosted", name, version, payload_bytes).await;
        seed_version(&database, "hosted", name, version, &path, size, &sha).await;
    }
    let server = server(state);

    let created = server
        .post("/api/cargo-repositories/export-tasks")
        .json(&json!({ "registryCode": "hosted", "maxVolumeSizeBytes": MIN_VOLUME_BYTES }))
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let snapshot = wait_export_task(&server, job_id).await;
    let result_json = snapshot["resultJson"].as_str().expect("缺少任务结果");
    let parsed: Value = serde_json::from_str(result_json).expect("任务结果不是合法 JSON");
    let artifacts = parsed["artifacts"].as_array().expect("缺少制品列表");
    let manifests: Vec<&Value> = artifacts
        .iter()
        .filter(|item| item["kind"].as_i64() == Some(2))
        .collect();
    let volumes: Vec<&Value> = artifacts
        .iter()
        .filter(|item| item["kind"].as_i64() == Some(1))
        .collect();
    assert_eq!(manifests.len(), 1, "多卷导出必须产出一份卷清单");
    assert_eq!(volumes.len(), 2, "两个大 crate 应切成两卷: {parsed}");
    let crate_count = parsed["crateCount"].as_i64().unwrap_or_default();
    assert_eq!(crate_count, 2);

    // 主产物是卷清单，直接从任务下载接口取回。
    let primary = server
        .get(&format!(
            "/api/cargo-repositories/export-tasks/{job_id}/download"
        ))
        .await;
    primary.assert_status_ok();
    let manifest_bytes = primary.as_bytes().to_vec();
    let manifest_json: Value =
        serde_json::from_slice(&manifest_bytes).expect("卷清单不是合法 JSON");
    assert_eq!(
        manifest_json["format"],
        "cratestack-cargo-repository-v2-multivolume"
    );
    assert_eq!(manifest_json["version"], 1);
    assert_eq!(manifest_json["totalVolumes"], 2);

    let mut volume_bytes: Vec<Vec<u8>> = Vec::new();
    for volume in &volumes {
        let file_name = volume["fileName"].as_str().expect("缺少卷文件名");
        let downloaded = server
            .get(&format!(
                "/api/cargo-repositories/export-tasks/{job_id}/artifacts/{file_name}/download"
            ))
            .await;
        downloaded.assert_status_ok();
        let bytes = downloaded.as_bytes().to_vec();
        assert_eq!(&bytes[..2], b"PK", "每卷都必须是 zip 包");
        let digest = {
            use sha2::Digest;
            let mut hasher = sha2::Sha256::new();
            hasher.update(&bytes);
            hex::encode(hasher.finalize())
        };
        assert_eq!(
            i64::try_from(bytes.len()).unwrap_or_default(),
            volume["sizeBytes"].as_i64().unwrap_or_default(),
            "卷清单记录的字节数必须与实际下载内容一致"
        );
        assert_eq!(
            digest,
            volume["sha256"].as_str().unwrap_or_default(),
            "卷清单记录的摘要必须与实际下载内容一致"
        );
        volume_bytes.push(bytes);
    }

    // 卷数量与清单不符时应拒绝导入。
    let form = MultipartForm::new().add_part(
        "manifest",
        Part::bytes(manifest_bytes.clone()).file_name("manifest.json"),
    );
    let response = server
        .post("/api/cargo-repositories/backup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40004");

    // 卷内容与清单摘要不一致时应拒绝导入。
    let form = MultipartForm::new()
        .add_part(
            "manifest",
            Part::bytes(manifest_bytes.clone()).file_name("manifest.json"),
        )
        .add_part(
            "volumes",
            Part::bytes(volume_bytes[1].clone()).file_name("volume-1.zip"),
        )
        .add_part(
            "volumes",
            Part::bytes(volume_bytes[0].clone()).file_name("volume-2.zip"),
        );
    let response = server
        .post("/api/cargo-repositories/backup/import-multivolume")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");

    // 按清单顺序上传全部卷，应合并导入到目标仓库。
    let mut form = MultipartForm::new().add_part(
        "manifest",
        Part::bytes(manifest_bytes).file_name("manifest.json"),
    );
    for (index, bytes) in volume_bytes.into_iter().enumerate() {
        form = form.add_part(
            "volumes",
            Part::bytes(bytes).file_name(format!("volume-{}.zip", index + 1)),
        );
    }
    let imported = server
        .post("/api/cargo-repositories/backup/import-multivolume")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 2, "多卷合并导入结果: {body}");
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 0);

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 4, "原仓库 2 个版本 + 导入 2 个版本");
}

/// 轮询任意任务端点直到终态，返回任务快照。
async fn wait_job(server: &TestServer, path: &str, job_id: i64) -> Value {
    let mut status = 0;
    let mut snapshot = Value::Null;
    for _ in 0..1200 {
        let fetched = server.get(&format!("{path}/{job_id}")).await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            snapshot = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "任务未成功: {snapshot}");
    snapshot
}

/// 散装 .crate 批量导入：请求只建任务，导入在后台完成。
#[tokio::test]
async fn crate_import_task_imports_loose_files() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("beta", "0.2.0")).file_name("beta-0.2.0.crate"),
        );
    let created = server
        .post("/api/cargo-repositories/hosted/import-crates")
        .multipart(form)
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(
        body["data"]["type"], 10,
        "必须是散装 crate 导入任务: {body}"
    );
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let snapshot = wait_job(&server, "/api/jobs", job_id).await;
    let result: Value =
        serde_json::from_str(snapshot["resultJson"].as_str().expect("缺少任务结果"))
            .expect("任务结果不是合法 JSON");
    assert_eq!(result["imported"], 2, "两个 crate 都应导入: {result}");
    assert_eq!(result["skipped"], 0);
    assert_eq!(result["conflicts"], 0);

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2);
}

/// 散装导入混入非 .crate 文件时跳过该文件，其余照常导入。
#[tokio::test]
async fn crate_import_task_skips_non_crate_files() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(b"# readme".to_vec()).file_name("README.md"),
        );
    let created = server
        .post("/api/cargo-repositories/hosted/import-crates")
        .multipart(form)
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let snapshot = wait_job(&server, "/api/jobs", job_id).await;
    let result: Value =
        serde_json::from_str(snapshot["resultJson"].as_str().expect("缺少任务结果"))
            .expect("任务结果不是合法 JSON");
    assert_eq!(result["imported"], 1);
    let entries = result["skippedEntries"]
        .as_array()
        .expect("需要返回跳过明细");
    assert_eq!(entries.len(), 1, "README 应被跳过: {result}");
    assert!(
        entries[0]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains(".crate"),
        "跳过原因应说明不是 .crate 文件: {}",
        entries[0]["reason"]
    );
}

/// 没有任何 files 字段时直接拒绝，不创建任务。
#[tokio::test]
async fn crate_import_task_without_files_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_text("note", "empty");
    let response = server
        .post("/api/cargo-repositories/hosted/import-crates")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

/// 后台打包：请求只建任务，产物通过任务下载端点取回。
#[tokio::test]
async fn bundle_pack_task_creates_and_downloads_bundle() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new()
        .add_part(
            "files",
            Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
        )
        .add_part(
            "files",
            Part::bytes(crate_archive("beta", "0.2.0")).file_name("beta-0.2.0.crate"),
        );
    let created = server
        .post("/api/cargo-repositories/hosted/bundles/pack-tasks")
        .multipart(form)
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["data"]["type"], 11, "必须是打包任务: {body}");
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let snapshot = wait_job(
        &server,
        "/api/cargo-repositories/bundles/pack-tasks",
        job_id,
    )
    .await;
    let result: Value =
        serde_json::from_str(snapshot["resultJson"].as_str().expect("缺少任务结果"))
            .expect("任务结果不是合法 JSON");
    assert_eq!(result["crateCount"], 2, "两个 crate 都应打包: {result}");
    assert_eq!(result["skippedCount"], 0);
    let file_name = result["fileName"]
        .as_str()
        .expect("缺少产物文件名")
        .to_owned();
    assert!(file_name.ends_with(".zip"), "产物必须是 zip: {file_name}");

    let downloaded = server
        .get(&format!(
            "/api/cargo-repositories/bundles/pack-tasks/{job_id}/download"
        ))
        .await;
    downloaded.assert_status_ok();
    let bytes = downloaded.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "下载内容必须是 zip 包");
    assert_eq!(
        i64::try_from(bytes.len()).unwrap_or_default(),
        result["sizeBytes"].as_i64().unwrap_or_default(),
        "任务记录的字节数必须与实际下载内容一致"
    );

    // 产物可以再被同步导入端点消费。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name(file_name));
    let imported = server
        .post("/api/cargo-repositories/packed/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["data"]["imported"], 2);
}

/// 打包任务没有任何文件时直接拒绝。
#[tokio::test]
async fn bundle_pack_task_without_files_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let form = MultipartForm::new().add_text("note", "empty");
    let response = server
        .post("/api/cargo-repositories/hosted/bundles/pack-tasks")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40006");
}

/// 任务不存在与任务类型不符都要给出稳定错误码。
#[tokio::test]
async fn pack_task_rejects_missing_and_wrong_type() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);
    let missing = server
        .get("/api/cargo-repositories/bundles/pack-tasks/999999")
        .await;
    missing.assert_status_not_found();
    let body: Value = missing.json();
    assert_eq!(body["code"], "40402");

    // 先建一个散装导入任务，再用打包任务端点访问它。
    let form = MultipartForm::new().add_part(
        "files",
        Part::bytes(crate_archive("alpha", "0.1.0")).file_name("alpha-0.1.0.crate"),
    );
    let created = server
        .post("/api/cargo-repositories/hosted/import-crates")
        .multipart(form)
        .await;
    created.assert_status_ok();
    let body: Value = created.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");
    let wrong = server
        .get(&format!(
            "/api/cargo-repositories/bundles/pack-tasks/{job_id}"
        ))
        .await;
    wrong.assert_status_bad_request();
    let body: Value = wrong.json();
    assert_eq!(body["code"], "40003");
}

/// 多 registry 集合包导入：清单 + 多个 zip 一次性导入到各自 registry。
#[tokio::test]
async fn import_set_imports_each_registry() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/cargo-repositories/hosted/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    let (size_bytes, sha256) = digest_of(&bundle);
    let manifest = set_manifest(&[("backup", "bundle-1.zip", size_bytes, &sha256)]);

    let form = MultipartForm::new()
        .add_part(
            "manifest",
            Part::bytes(serde_json::to_vec(&manifest).expect("清单序列化失败"))
                .file_name("manifest.json"),
        )
        .add_part("bundles", Part::bytes(bundle).file_name("bundle-1.zip"));
    let response = server
        .post("/api/cargo-repositories/import-set")
        .multipart(form)
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 0);
    let repositories = body["data"]["repositories"]
        .as_array()
        .expect("缺少仓库结果");
    assert_eq!(repositories.len(), 1);
    assert_eq!(repositories[0]["registryCode"], "backup");
    assert_eq!(repositories[0]["fileName"], "bundle-1.zip");
    assert_eq!(repositories[0]["imported"], 1);

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2, "hosted 与 backup 各一条");
}

/// 集合包内 zip 的摘要与清单不一致时必须拒绝整次导入。
#[tokio::test]
async fn import_set_rejects_digest_mismatch() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/cargo-repositories/hosted/export").await;
    exported.assert_status_ok();
    let bundle = exported.as_bytes().to_vec();
    let (size_bytes, _sha256) = digest_of(&bundle);
    let wrong = "0".repeat(64);
    let manifest = set_manifest(&[("backup", "bundle-1.zip", size_bytes, &wrong)]);

    let form = MultipartForm::new()
        .add_part(
            "manifest",
            Part::bytes(serde_json::to_vec(&manifest).expect("清单序列化失败"))
                .file_name("manifest.json"),
        )
        .add_part("bundles", Part::bytes(bundle).file_name("bundle-1.zip"));
    let response = server
        .post("/api/cargo-repositories/import-set")
        .multipart(form)
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 1, "拒绝导入时不得写入任何版本");
}

/// 集合包内 zip 按原始文件名配对：上传顺序与清单顺序不一致时仍导入到正确的 registry。
#[tokio::test]
async fn import_set_pairs_bundles_by_file_name() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    // 两个仓库各一条不同名称的 crate，导出结果的内容与摘要都不同。
    let (alpha_path, alpha_size, alpha_sha) =
        write_crate(&state, "alpha", "alpha-crate", "0.1.0").await;
    seed_version(
        &database,
        "alpha",
        "alpha-crate",
        "0.1.0",
        &alpha_path,
        alpha_size,
        &alpha_sha,
    )
    .await;
    let (beta_path, beta_size, beta_sha) = write_crate(&state, "beta", "beta-crate", "0.1.0").await;
    seed_version(
        &database,
        "beta",
        "beta-crate",
        "0.1.0",
        &beta_path,
        beta_size,
        &beta_sha,
    )
    .await;

    let server = server(state);
    let alpha = server.get("/api/cargo-repositories/alpha/export").await;
    alpha.assert_status_ok();
    let alpha_bundle = alpha.as_bytes().to_vec();
    let beta = server.get("/api/cargo-repositories/beta/export").await;
    beta.assert_status_ok();
    let beta_bundle = beta.as_bytes().to_vec();

    let (alpha_bytes, alpha_digest) = digest_of(&alpha_bundle);
    let (beta_bytes, beta_digest) = digest_of(&beta_bundle);
    let manifest = set_manifest(&[
        ("alpha-restore", "alpha.zip", alpha_bytes, &alpha_digest),
        ("beta-restore", "beta.zip", beta_bytes, &beta_digest),
    ]);

    // 故意把 beta 排在前面上传，配对必须依据文件名而不是上传顺序。
    let form = MultipartForm::new()
        .add_part(
            "manifest",
            Part::bytes(serde_json::to_vec(&manifest).expect("清单序列化失败"))
                .file_name("manifest.json"),
        )
        .add_part("bundles", Part::bytes(beta_bundle).file_name("beta.zip"))
        .add_part("bundles", Part::bytes(alpha_bundle).file_name("alpha.zip"));
    let response = server
        .post("/api/cargo-repositories/import-set")
        .multipart(form)
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["imported"], 2);
    let repositories = body["data"]["repositories"]
        .as_array()
        .expect("缺少仓库结果");
    assert_eq!(repositories[0]["registryCode"], "alpha-restore");
    assert_eq!(repositories[0]["fileName"], "alpha.zip");
    assert_eq!(repositories[1]["registryCode"], "beta-restore");

    // 每个目标 registry 只应拿到自己的包。
    let alpha_row = crate_version::Entity::find()
        .filter(crate_version::Column::RegistryCode.eq("alpha-restore"))
        .one(&database)
        .await
        .expect("查询 alpha-restore 失败")
        .expect("alpha-restore 应有一条版本");
    assert_eq!(alpha_row.crate_name, "alpha-crate");
    let beta_row = crate_version::Entity::find()
        .filter(crate_version::Column::RegistryCode.eq("beta-restore"))
        .one(&database)
        .await
        .expect("查询 beta-restore 失败")
        .expect("beta-restore 应有一条版本");
    assert_eq!(beta_row.crate_name, "beta-crate");
}

/// 计算字节数组的（长度, SHA-256 十六进制）。
fn digest_of(bytes: &[u8]) -> (i64, String) {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    (bytes.len() as i64, hex::encode(hasher.finalize()))
}

/// 构造一份只含指定仓库条目的集合清单。
fn set_manifest(entries: &[(&str, &str, i64, &str)]) -> Value {
    let repositories: Vec<Value> = entries
        .iter()
        .map(|(registry_code, file_name, size_bytes, sha256)| {
            json!({
                "registryCode": registry_code,
                "fileName": file_name,
                "sizeBytes": size_bytes,
                "sha256": sha256,
                "crateCount": 1,
                "skippedMissingCount": 0,
            })
        })
        .collect();
    json!({
        "format": "cratestack-cargo-repository-set-v1",
        "version": 1,
        "createdAt": cratestack_common::time::now().to_rfc3339(),
        "packageName": Value::Null,
        "packageVersion": Value::Null,
        "source": Value::Null,
        "strict": false,
        "repositories": repositories,
    })
}
