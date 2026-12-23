//! 仓库级离线包导入导出集成测试（`/api/repositories/{kind}/export|import`）。
//!
//! 需要本地 PostgreSQL（同 cargo_repository.rs）。数据库不可用时跳过。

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
use sea_orm::{DatabaseConnection, EntityTrait, PaginatorTrait};
use serde_json::Value;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过仓库级离线包集成测试",
        "cratestack_repo_bundle_it",
    ))
    .await?;
    Some((env.state, env.database, env.root))
}

/// 构造一个合法的 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n"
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

/// 写入 crate 文件并登记版本，返回导出所需的相对路径。
async fn seed_demo(state: &AppState, database: &DatabaseConnection) {
    let bytes = crate_archive("demo", "0.1.0");
    let relative = "cargo/hosted/demo/0.1.0/demo-0.1.0.crate".to_owned();
    let storage = state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入 crate 失败");

    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set("demo".to_owned()),
        crate_display_name: sea_orm::Set(Some("demo".to_owned())),
        crate_version: sea_orm::Set("0.1.0".to_owned()),
        semver_key: sea_orm::Set(Some("0.1.0".to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(None),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(stored.size as i64),
        sha256: sea_orm::Set(stored.sha256.clone()),
        file_name: sea_orm::Set("demo-0.1.0.crate".to_owned()),
        storage_path: sea_orm::Set(relative),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(database)
    .await
    .expect("插入版本失败");
}

/// 写入 dist manifest 与包文件，并插入快照与包文件记录。
async fn seed_rustup_snapshot(
    database: &DatabaseConnection,
    root: &std::path::Path,
    version: &str,
) {
    use cratestack_infra::entity::rustup_package_file;
    use cratestack_infra::entity::rustup_snapshot;
    use sea_orm::{ActiveModelTrait, Set};
    use sha2::{Digest, Sha256};

    let now = cratestack_common::time::now().fixed_offset();
    let package = format!("rust-package-{version}").into_bytes();
    let package_relative =
        format!("rustup/dist-cache/dist/{version}/rustc-{version}-x86_64.tar.xz");
    let package_path = root.join(&package_relative);
    std::fs::create_dir_all(package_path.parent().expect("包目录")).expect("创建包目录失败");
    std::fs::write(&package_path, &package).expect("写入包文件失败");
    let manifest_relative = format!("rustup/dist-cache/dist/channel-rust-{version}.toml");
    let manifest_path = root.join(&manifest_relative);
    std::fs::create_dir_all(manifest_path.parent().expect("清单目录")).expect("创建清单目录失败");
    std::fs::write(&manifest_path, format!("manifest-{version}")).expect("写入清单失败");
    let mut hasher = Sha256::new();
    hasher.update(&package);
    let package_sha = hex::encode(hasher.finalize());
    let snapshot = rustup_snapshot::ActiveModel {
        requested_version: Set(Some(version.to_owned())),
        version: Set(version.to_owned()),
        version_key: Set(Some(version.to_owned())),
        channel: Set("stable".to_owned()),
        release_date: Set(Some("2024-07-25".to_owned())),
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
        sha256: Set(Some(package_sha)),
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

/// 清空快照与包文件，模拟空库导入。
async fn clear_rustup_snapshots(database: &DatabaseConnection) {
    use cratestack_infra::entity::rustup_package_file;
    use cratestack_infra::entity::rustup_snapshot;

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
async fn export_and_import_through_repository_kind() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_demo(&state, &database).await;
    let server = server(state);

    let exported = server.get("/api/repositories/cargo/export").await;
    exported.assert_status_ok();
    let bytes = exported.as_bytes().to_vec();
    assert_eq!(&bytes[..2], b"PK", "导出结果必须是 zip 包");

    // 导入到新仓库，仓库编码由查询参数指定。
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.zip"));
    let imported = server
        .post("/api/repositories/cargo/import?registryCode=backup")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["repositoryKind"], 1);
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["skipped"], 0);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["snapshots"], 0);
    assert_eq!(body["data"]["completeness"]["registryCode"], "backup");

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 2);
}

#[tokio::test]
async fn rustup_export_without_snapshots_reports_empty() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let exported = server.get("/api/repositories/rustup/export").await;
    exported.assert_status_bad_request();
    let body: Value = exported.json();
    assert_eq!(body["code"], "40006");
}

#[tokio::test]
async fn rustup_export_and_import_through_repository_kind() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    seed_rustup_snapshot(&database, &root, "1.80.0").await;
    let server = server(Arc::clone(&state));

    let exported = server.get("/api/repositories/rustup/export").await;
    exported.assert_status_ok();
    let bytes = exported.as_bytes().to_vec();
    assert!(bytes.len() > 512, "导出的 rustup 包过小");

    clear_rustup_snapshots(&database).await;

    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.tar"));
    let imported = server
        .post("/api/repositories/rustup/import")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["repositoryKind"], 2);
    assert_eq!(body["data"]["imported"], 1);
    assert_eq!(body["data"]["conflicts"], 0);
    assert_eq!(body["data"]["snapshots"], 1);
    assert!(body["data"].get("completeness").is_none());

    let rows = cratestack_infra::entity::rustup_snapshot::Entity::find()
        .all(&database)
        .await
        .expect("查询快照失败");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].version, "1.80.0");
}

#[tokio::test]
async fn empty_import_file_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let form = MultipartForm::new().add_part("file", Part::bytes(Vec::new()));
    let imported = server
        .post("/api/repositories/cargo/import")
        .multipart(form)
        .await;
    imported.assert_status_bad_request();
    let body: Value = imported.json();
    assert_eq!(body["code"], "40006");
    assert_eq!(body["message"], "仓库导入包不能为空");
}

/// 通用仓库导入/导出前缀使用大请求体上限与专用超时，不能被 axum 默认 2 MiB 截断。
#[tokio::test]
async fn generic_repository_bundle_allows_large_payload() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过仓库级离线包集成测试", "cratestack_repo_bundle_it"),
        |config| {
            config.server.request_body_limit_bytes = 4 * 1024 * 1024;
        },
    )
    .await
    else {
        return;
    };
    let server = server(Arc::clone(&env.state));
    let manifest = "[package]\nname = \"big\"\nversion = \"0.1.0\"\ndescription = \"x\"\n";
    // 3 MiB 伪随机内容（xorshift），gzip 几乎压不动，保证归档大于 2 MiB。
    let mut blob = vec![0u8; 3 * 1024 * 1024];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for byte in &mut blob {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    let mut tar_bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_bytes);
        for (path, data) in [
            ("big-0.1.0/Cargo.toml", manifest.as_bytes()),
            ("big-0.1.0/src/blob.bin", blob.as_slice()),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, data)
                .expect("写入 tar 失败");
        }
        builder.finish().expect("结束 tar 失败");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
    encoder.write_all(&tar_bytes).expect("写入 gzip 失败");
    let bytes = encoder.finish().expect("结束 gzip 失败");
    assert!(
        bytes.len() > 2 * 1024 * 1024,
        "测试包必须大于 axum 默认 2 MiB 上限"
    );
    let relative = "cargo/hosted/big/0.1.0/big-0.1.0.crate".to_owned();
    let storage = env.state.storage().clone();
    let path = relative.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let mut reader = std::io::Cursor::new(bytes);
        storage.save(std::path::Path::new(&path), &mut reader)
    })
    .await
    .expect("存储任务失败")
    .expect("写入 crate 失败");
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        registry_code: sea_orm::Set("hosted".to_owned()),
        crate_name: sea_orm::Set("big".to_owned()),
        crate_display_name: sea_orm::Set(Some("big".to_owned())),
        crate_version: sea_orm::Set("0.1.0".to_owned()),
        semver_key: sea_orm::Set(Some("0.1.0".to_owned())),
        dependencies_json: sea_orm::Set("[]".to_owned()),
        features_json: sea_orm::Set("{}".to_owned()),
        features2_json: sea_orm::Set(None),
        links: sea_orm::Set(None),
        rust_version: sea_orm::Set(None),
        description: sea_orm::Set(None),
        yanked: sea_orm::Set(false),
        size_bytes: sea_orm::Set(stored.size as i64),
        sha256: sea_orm::Set(stored.sha256.clone()),
        file_name: sea_orm::Set("big-0.1.0.crate".to_owned()),
        storage_path: sea_orm::Set(relative),
        source: sea_orm::Set(1),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
        ..Default::default()
    })
    .exec_without_returning(&env.database)
    .await
    .expect("插入版本失败");
    let exported = server.get("/api/repositories/cargo/export").await;
    exported.assert_status_ok();
    let bytes = exported.as_bytes().to_vec();
    assert!(bytes.len() > 2 * 1024 * 1024, "导出包应超过 2 MiB");
    let form = MultipartForm::new().add_part("file", Part::bytes(bytes).file_name("bundle.zip"));
    let imported = server
        .post("/api/repositories/cargo/import?registryCode=largebackup")
        .multipart(form)
        .await;
    imported.assert_status_ok();
    let body: Value = imported.json();
    assert_eq!(
        body["data"]["imported"], 1,
        "大仓库包应能通过通用导入端点: {body}"
    );
}

#[tokio::test]
async fn unknown_repository_kind_is_rejected() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let exported = server.get("/api/repositories/unknown/export").await;
    exported.assert_status_bad_request();
    let body: Value = exported.json();
    assert_eq!(body["code"], "40008");
}
