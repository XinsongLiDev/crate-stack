//! Cargo sparse index 重建集成测试。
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
use cratestack_infra::entity::crate_version;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::Value;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过 Cargo 重建集成测试",
        "cratestack_rebuild_it",
    ))
    .await?;
    Some((env.state, env.database, env.root))
}

/// 构造一个合法的 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"测试 crate\"\n\n[dependencies]\nserde = \"1.0\"\n"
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

/// 在存储根目录下写入一个 crate 文件，返回相对路径。
fn write_crate(root: &Path, relative_dir: &str, name: &str, version: &str) -> String {
    let dir = root.join(relative_dir);
    std::fs::create_dir_all(&dir).expect("创建目录失败");
    let file_name = format!("{name}-{version}.crate");
    std::fs::write(dir.join(&file_name), crate_archive(name, version)).expect("写入 crate 失败");
    format!("{relative_dir}/{file_name}")
}

async fn seed_version(
    database: &DatabaseConnection,
    crate_name: &str,
    version: &str,
    storage_path: &str,
) {
    seed_version_with_usage(database, crate_name, version, storage_path, None, 0).await;
}

/// 插入带下载统计与发布者的版本记录，用于验证重建不清零使用侧字段。
async fn seed_version_with_usage(
    database: &DatabaseConnection,
    crate_name: &str,
    version: &str,
    storage_path: &str,
    publisher: Option<&str>,
    downloads: i64,
) {
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::insert(crate_version::ActiveModel {
        publisher: sea_orm::Set(publisher.map(str::to_owned)),
        downloads: sea_orm::Set(downloads),
        last_downloaded_at: sea_orm::Set((downloads > 0).then_some(now)),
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
        size_bytes: sea_orm::Set(1024),
        sha256: sea_orm::Set("a".repeat(64)),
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

#[tokio::test]
async fn rebuild_registers_disk_crate_and_writes_index_file() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    write_crate(&root, "cargo/hosted/hosted/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["registryCode"], "hosted");
    assert_eq!(body["data"]["crateCount"], 1);
    assert_eq!(body["data"]["versionCount"], 1);
    assert_eq!(body["data"]["indexRoot"], "cargo/index/hosted");
    assert_eq!(body["data"]["scannedFileCount"], 1);
    assert_eq!(body["data"]["registeredVersionCount"], 1);
    assert_eq!(body["data"]["prunedVersionCount"], 0);

    let index_file = root.join("cargo/index/hosted/de/mo/demo");
    let content = std::fs::read_to_string(&index_file).expect("索引文件不存在");
    assert!(content.ends_with("\n"), "索引行必须以换行结尾");
    let line: Value = serde_json::from_str(content.trim()).expect("索引行不是合法 JSON");
    assert_eq!(line["name"], "demo");
    assert_eq!(line["vers"], "0.1.0");
    assert_eq!(line["deps"][0]["name"], "serde");

    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 1);

    let served = server.get("/api/cargo/hosted/de/mo/demo").await;
    served.assert_status_ok();
    assert!(served.text().contains("\"vers\":\"0.1.0\""));
}

#[tokio::test]
async fn rebuild_prunes_version_without_file() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    seed_version(
        &database,
        "ghost",
        "1.0.0",
        "cargo/hosted/hosted/ghost/1.0.0/ghost-1.0.0.crate",
    )
    .await;
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["validatedVersionCount"], 1);
    assert_eq!(body["data"]["invalidVersionCount"], 1);
    assert_eq!(body["data"]["prunedVersionCount"], 1);
    assert_eq!(body["data"]["versionCount"], 0);

    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn rebuild_ignores_files_outside_registry_scan_roots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    // 扫描根固定为 cargo/{registry}/uploads、cargo/hosted/{registry}、
    // cargo/mirror/{registry}、cargo/proxy-cache/{registry}/crates 与 imports，
    // CargoCrateDiskCatalogService.cargoCrateScanRoots 完全；
    // cargo/hosted/acme 不在 hosted 的扫描根内，因此既不计入 scanned 也不计入 skipped。
    write_crate(&root, "cargo/hosted/acme/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFileCount"], 0);
    assert_eq!(body["data"]["skippedFileCount"], 0);
    assert_eq!(body["data"]["registeredVersionCount"], 0);
    assert_eq!(body["data"]["crateCount"], 0);
}

#[tokio::test]
async fn rebuild_scans_files_under_registry_roots() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    write_crate(&root, "cargo/hosted/hosted/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["scannedFileCount"], 1);
    assert_eq!(body["data"]["skippedFileCount"], 0);
    assert_eq!(body["data"]["registeredVersionCount"], 1);
    assert_eq!(body["data"]["crateCount"], 1);
}

#[tokio::test]
async fn rebuild_rejects_invalid_registry_code() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(state);

    // axum-test 在构造请求时校验 URI，空格必须百分号编码才能到达 handler。
    let response = server
        .post("/api/cargo/Bad%20Registry/indexes/rebuild")
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}

#[tokio::test]
async fn rebuild_returns_empty_index_for_unknown_registry() {
    let Some((state, _database, root)) = prepare().await else {
        return;
    };
    let server = server(state);

    let response = server.post("/api/cargo/empty/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["crateCount"], 0);
    assert_eq!(body["data"]["versionCount"], 0);
    assert_eq!(body["data"]["indexRoot"], "cargo/index/empty");
    assert!(
        root.join("cargo/index/empty").is_dir(),
        "空 registry 也必须建目录"
    );
}

#[tokio::test]
async fn rebuild_preserves_publisher_and_download_counts() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    write_crate(&root, "cargo/hosted/hosted/demo/0.1.0", "demo", "0.1.0");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();

    // 模拟真实下载与发布产生的使用侧字段。
    let now = cratestack_common::time::now().fixed_offset();
    crate_version::Entity::update_many()
        .col_expr(
            crate_version::Column::Publisher,
            sea_orm::sea_query::Expr::value(Some("alice".to_owned())),
        )
        .col_expr(
            crate_version::Column::Downloads,
            sea_orm::sea_query::Expr::value(7_i64),
        )
        .col_expr(
            crate_version::Column::LastDownloadedAt,
            sea_orm::sea_query::Expr::value(Some(now)),
        )
        .col_expr(
            crate_version::Column::Yanked,
            sea_orm::sea_query::Expr::value(true),
        )
        .col_expr(
            crate_version::Column::PublishedAt,
            sea_orm::sea_query::Expr::value(Some(now)),
        )
        .filter(crate_version::Column::CrateName.eq("demo"))
        .exec(&database)
        .await
        .expect("更新使用侧字段失败");

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();

    let record = crate_version::Entity::find()
        .one(&database)
        .await
        .expect("查询版本失败")
        .expect("版本记录丢失");
    assert_eq!(
        record.publisher.as_deref(),
        Some("alice"),
        "重建不得清空发布者"
    );
    assert_eq!(record.downloads, 7, "重建不得清零下载计数");
    assert!(
        record.last_downloaded_at.is_some(),
        "重建不得清空最近下载时间"
    );
    assert!(record.yanked, "重建不得复活已撤回版本");
    assert!(record.published_at.is_some(), "重建不得清空上游发布时间");
}

#[tokio::test]
async fn rebuild_preserves_existing_version_source() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let storage_path = write_crate(&root, "cargo/hosted/imports", "demo", "0.1.0");
    seed_version(&database, "demo", "0.1.0", &storage_path).await;
    crate_version::Entity::update_many()
        .col_expr(
            crate_version::Column::Source,
            sea_orm::sea_query::Expr::value(3_i32),
        )
        .filter(crate_version::Column::CrateName.eq("demo"))
        .exec(&database)
        .await
        .expect("设置版本来源失败");
    let server = server(state);

    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["validatedVersionCount"], 1);
    assert_eq!(body["data"]["prunedVersionCount"], 0);

    let record = crate_version::Entity::find()
        .one(&database)
        .await
        .expect("查询版本失败")
        .expect("版本记录丢失");
    assert_eq!(record.source, 3, "重建不得改写既有版本来源");
    let served = server.get("/api/cargo/hosted/de/mo/demo").await;
    served.assert_status_ok();
    assert!(served.text().contains("\"vers\":\"0.1.0\""));

    // 第二次重建仍然保留版本，验证不会被按代理缓存修剪。
    let response = server.post("/api/cargo/hosted/indexes/rebuild").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["prunedVersionCount"], 0);
    let stored = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(stored, 1);
}
