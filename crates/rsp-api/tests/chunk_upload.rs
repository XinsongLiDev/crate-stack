//! 分片上传集成测试。
//!
//! 需要本地 PostgreSQL（同 cargo.rs）。数据库不可用时跳过。

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use axum_test::TestServer;
use axum_test::multipart::{MultipartForm, Part};
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::crate_version;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, EntityTrait, PaginatorTrait,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 分片大小取最小值 1 MiB，便于构造多分片场景。
const CHUNK_SIZE: u64 = 1024 * 1024;

fn database_url() -> String {
    std::env::var("RSP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres".to_owned())
}

async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过分片上传集成测试：无法连接数据库（{error}）");
            return None;
        }
    };
    let seq = SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let schema = format!("rsp_chunk_it_{}_{}", std::process::id(), seq);
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if admin.execute_unprepared(&drop_sql).await.is_err()
        || admin.execute_unprepared(&create_sql).await.is_err()
    {
        eprintln!("跳过分片上传集成测试：准备 schema 失败");
        return None;
    }
    let mut options = ConnectOptions::new(url.clone());
    options
        .max_connections(5)
        .min_connections(1)
        .sqlx_logging(false)
        .set_schema_search_path(schema);
    let database = match Database::connect(options).await {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("跳过分片上传集成测试：连接 schema 失败（{error}）");
            return None;
        }
    };
    if rsp_infra::run_migrations(&database).await.is_err() {
        eprintln!("跳过分片上传集成测试：迁移失败");
        return None;
    }
    let storage_root =
        std::env::temp_dir().join(format!("rsp-chunk-it-{}-{}", std::process::id(), seq));
    if std::fs::create_dir_all(&storage_root).is_err() {
        eprintln!("跳过分片上传集成测试：创建存储目录失败");
        return None;
    }
    let mut config = Config::default();
    config.database.url = url;
    config.storage.root = storage_root.clone();
    let state = AppState::with_database(config, database.clone());
    Some((state, database, storage_root))
}

fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 构造合法 `.crate` 包（gzip + tar，内含 `{name}-{version}/Cargo.toml`）。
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

/// 用 rsp-cargo 的打包能力构造一个合法的 v2 离线包。
async fn build_bundle(state: &AppState) -> Vec<u8> {
    let service = rsp_cargo::CargoRepositoryExportService::new(
        state.require_database().expect("数据库未初始化").clone(),
        state.storage().clone(),
        state.export_capacity().clone(),
    );
    let files = vec![(
        "alpha-0.1.0.crate".to_owned(),
        crate_archive("alpha", "0.1.0"),
    )];
    let packed = service
        .pack(Some("hosted"), files)
        .await
        .expect("打包离线包失败");
    let path = state
        .storage()
        .resolve(std::path::Path::new(&packed.relative_path))
        .expect("解析离线包路径失败");
    std::fs::read(path).expect("读取离线包失败")
}

fn split_chunks(bytes: &[u8], chunk_size: usize) -> Vec<Vec<u8>> {
    bytes
        .chunks(chunk_size)
        .map(|chunk| chunk.to_vec())
        .collect()
}

async fn create_session(server: &TestServer, bytes: &[u8], digest: Option<&str>) -> Value {
    let body = json!({
        "uploadType": 5,
        "fileName": "bundle.zip",
        "totalSize": bytes.len(),
        "sha256": digest,
        "chunkSize": CHUNK_SIZE,
        "repositoryKind": 1,
        "registryCode": "hosted",
    });
    let created = server.post("/api/chunk-uploads").json(&body).await;
    created.assert_status_ok();
    let body: Value = created.json();
    assert_eq!(body["code"], "OK");
    body["data"].clone()
}

#[tokio::test]
async fn chunk_upload_creates_session_and_reports_progress() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let bundle = build_bundle(&state).await;
    let digest = hex::encode(Sha256::digest(&bundle));
    let session = create_session(&server, &bundle, Some(&digest)).await;
    let upload_id = session["uploadId"].as_str().expect("缺少会话 ID");
    assert_eq!(session["totalChunks"], 1);
    assert_eq!(
        session["uploadedChunks"]
            .as_array()
            .expect("缺少分片列表")
            .len(),
        0
    );
    assert_eq!(session["completed"], false);

    let chunks = split_chunks(&bundle, CHUNK_SIZE as usize);
    let form =
        MultipartForm::new().add_part("file", Part::bytes(chunks[0].clone()).file_name("0.part"));
    let uploaded = server
        .post(&format!("/api/chunk-uploads/{upload_id}/chunks/0"))
        .multipart(form)
        .await;
    uploaded.assert_status_ok();
    let body: Value = uploaded.json();
    assert_eq!(body["data"]["uploadedChunks"], 1);
    assert_eq!(body["data"]["chunkIndex"], 0);

    let fetched = server.get(&format!("/api/chunk-uploads/{upload_id}")).await;
    fetched.assert_status_ok();
    let body: Value = fetched.json();
    assert_eq!(body["data"]["uploadedChunks"][0], 0);
    assert_eq!(body["data"]["uploadedBytes"], bundle.len());
}

#[tokio::test]
async fn chunk_upload_completes_and_imports_bundle() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let bundle = build_bundle(&state).await;
    let digest = hex::encode(Sha256::digest(&bundle));
    let session = create_session(&server, &bundle, Some(&digest)).await;
    let upload_id = session["uploadId"]
        .as_str()
        .expect("缺少会话 ID")
        .to_owned();

    for (index, chunk) in split_chunks(&bundle, CHUNK_SIZE as usize)
        .into_iter()
        .enumerate()
    {
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes(chunk).file_name(format!("{index}.part")),
        );
        server
            .post(&format!("/api/chunk-uploads/{upload_id}/chunks/{index}"))
            .multipart(form)
            .await
            .assert_status_ok();
    }

    let completed = server
        .post(&format!("/api/chunk-uploads/{upload_id}/complete"))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    assert_eq!(body["data"]["type"], 3);
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let mut status = 0;
    let mut result: Value = Value::Null;
    for _ in 0..200 {
        let fetched = server.get(&format!("/api/jobs/{job_id}")).await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            result = body["data"].clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 3, "导入任务未成功: {result}");

    let count = crate_version::Entity::find()
        .count(&database)
        .await
        .expect("统计版本失败");
    assert_eq!(count, 1);

    let fetched = server.get(&format!("/api/chunk-uploads/{upload_id}")).await;
    fetched.assert_status_ok();
    let body: Value = fetched.json();
    assert_eq!(body["data"]["completed"], true);
}

#[tokio::test]
async fn chunk_upload_rejects_digest_mismatch() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let bundle = build_bundle(&state).await;
    let wrong = "0".repeat(64);
    let session = create_session(&server, &bundle, Some(&wrong)).await;
    let upload_id = session["uploadId"]
        .as_str()
        .expect("缺少会话 ID")
        .to_owned();

    let form =
        MultipartForm::new().add_part("file", Part::bytes(bundle.clone()).file_name("0.part"));
    server
        .post(&format!("/api/chunk-uploads/{upload_id}/chunks/0"))
        .multipart(form)
        .await
        .assert_status_ok();

    let completed = server
        .post(&format!("/api/chunk-uploads/{upload_id}/complete"))
        .await;
    completed.assert_status_ok();
    let body: Value = completed.json();
    let job_id = body["data"]["id"].as_i64().expect("缺少任务 ID");

    let mut status = 0;
    let mut error = String::new();
    for _ in 0..200 {
        let fetched = server.get(&format!("/api/jobs/{job_id}")).await;
        fetched.assert_status_ok();
        let body: Value = fetched.json();
        status = body["data"]["status"].as_i64().unwrap_or_default();
        if status == 3 || status == 4 {
            error = body["data"]["errorMessage"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(status, 4, "摘要不一致应导致任务失败");
    assert!(
        error.contains("SHA-256"),
        "错误信息应说明摘要不一致: {error}"
    );
}

#[tokio::test]
async fn chunk_upload_rejects_incomplete_chunks() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let bundle = build_bundle(&state).await;
    let session = create_session(&server, &bundle, None).await;
    let upload_id = session["uploadId"]
        .as_str()
        .expect("缺少会话 ID")
        .to_owned();

    let completed = server
        .post(&format!("/api/chunk-uploads/{upload_id}/complete"))
        .await;
    completed.assert_status_conflict();
    let body: Value = completed.json();
    assert_eq!(body["code"], "CHUNK_UPLOAD_INCOMPLETE");
}

#[tokio::test]
async fn chunk_upload_rejects_unknown_session() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let server = server(Arc::clone(&state));
    let fetched = server.get("/api/chunk-uploads/not-exists").await;
    fetched.assert_status_not_found();
    let body: Value = fetched.json();
    assert_eq!(body["code"], "CHUNK_UPLOAD_NOT_FOUND");
}
