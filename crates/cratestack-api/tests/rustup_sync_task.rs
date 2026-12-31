//! rustup 同步任务集成测试。
//!
//! 需要本地 PostgreSQL（同 rustup_channel.rs）。数据库不可用时跳过。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{
    proxy_repository, repository, repository_proxy_binding, rustup_package_file, rustup_snapshot,
    rustup_sync_task, rustup_sync_task_file,
};
use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 同步任务集成测试",
            "cratestack_rustup_sync_task_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.rustup_sync.counter_refresh_delay_ms = 50;
        },
    )
    .await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let _refresh =
        cratestack_api::spawn_rustup_sync_counter_refresh(Arc::clone(&env.state), cancel.clone());
    Some((env.state, env.database, env.root))
}

/// 准备仅允许一个文件并发下载的集成测试环境，用于验证调度顺序。
async fn prepare_with_download_concurrency(
    max_concurrent_downloads: i32,
) -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 同步任务集成测试",
            "cratestack_rustup_sync_task_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.rustup_sync.counter_refresh_delay_ms = 50;
            config.rustup_download.max_concurrent_downloads = max_concurrent_downloads;
        },
    )
    .await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let _refresh =
        cratestack_api::spawn_rustup_sync_counter_refresh(Arc::clone(&env.state), cancel.clone());
    Some((env.state, env.database, env.root))
}

/// 启动上游桩服务，返回根地址。
async fn upstream<F>(handler: F) -> String
where
    F: Fn(String) -> (u16, Vec<u8>) + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let app = Router::new().route(
        "/{*path}",
        get(
            move |axum::extract::Path(path): axum::extract::Path<String>| {
                let handler = Arc::clone(&handler);
                async move {
                    let (status, body) = handler(path);
                    let status = axum::http::StatusCode::from_u16(status)
                        .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
                    (status, body)
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定上游桩端口失败");
    let address = listener.local_addr().expect("读取桩地址失败");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

/// 启动上游桩服务，处理器可读取自身根地址。
async fn upstream_with<B, H>(build: B) -> String
where
    B: FnOnce(String) -> H,
    H: Fn(String) -> (u16, Vec<u8>) + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定上游桩端口失败");
    let address = listener.local_addr().expect("读取桩地址失败");
    let base = format!("http://{address}");
    let handler = Arc::new(build(base.clone()));
    let app = Router::new().route(
        "/{*path}",
        get(
            move |axum::extract::Path(path): axum::extract::Path<String>| {
                let handler = Arc::clone(&handler);
                async move {
                    let (status, body) = handler(path);
                    let status = axum::http::StatusCode::from_u16(status)
                        .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
                    (status, body)
                }
            },
        ),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

/// 带响应头的上游桩：处理器拿到请求头并返回完整响应，可模拟 206、断流与自定义头。
async fn upstream_raw<B, H>(build: B) -> String
where
    B: FnOnce(String) -> H,
    H: Fn(String, axum::http::HeaderMap) -> axum::response::Response + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定上游桩端口失败");
    let address = listener.local_addr().expect("读取桩地址失败");
    let base = format!("http://{address}");
    let handler = Arc::new(build(base.clone()));
    let app = Router::new().route(
        "/{*path}",
        get(
            move |axum::extract::Path(path): axum::extract::Path<String>,
                  headers: axum::http::HeaderMap| {
                let handler = Arc::clone(&handler);
                async move { handler(path, headers) }
            },
        ),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

/// 构造 206 响应，`Content-Range` 指向 `start..total`。
fn partial_response(
    payload: &[u8],
    start: u64,
    total: u64,
    etag: &str,
) -> axum::response::Response {
    let end = start + payload.len() as u64 - 1;
    axum::response::Response::builder()
        .status(axum::http::StatusCode::PARTIAL_CONTENT)
        .header(
            axum::http::header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        )
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::ETAG, etag)
        .body(axum::body::Body::from(payload.to_vec()))
        .expect("构造 206 响应失败")
}

/// 构造整份 200 响应。
fn full_response(payload: &[u8], etag: &str) -> axum::response::Response {
    axum::response::Response::builder()
        .status(axum::http::StatusCode::OK)
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::ETAG, etag)
        .body(axum::body::Body::from(payload.to_vec()))
        .expect("构造 200 响应失败")
}

/// 从 `Range: bytes=<start>-` 里取出起始偏移。
fn range_start(headers: &axum::http::HeaderMap) -> Option<u64> {
    let value = headers.get(axum::http::header::RANGE)?.to_str().ok()?;
    let rest = value.trim().strip_prefix("bytes=")?;
    let (start, _) = rest.split_once('-')?;
    start.trim().parse::<u64>().ok()
}

/// 半途中断的响应体：先发出 `prefix` 字节，随后以传输错误结束。
fn interrupted_response(payload: Vec<u8>, prefix: usize) -> axum::response::Response {
    let head = payload[..prefix].to_vec();
    let stream = futures_util::stream::unfold(0u8, move |step| {
        let head = head.clone();
        async move {
            match step {
                0 => Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(head)), 1)),
                _ => Some((Err(std::io::Error::other("上游连接被重置")), 2)),
            }
        }
    });
    axum::response::Response::builder()
        .status(axum::http::StatusCode::OK)
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::ETAG, "\"interrupted\"")
        .body(axum::body::Body::from_stream(stream))
        .expect("构造断流响应失败")
}

/// 延迟返回响应体的响应，用于让下载任务保持运行中状态。
fn delayed_response(payload: Vec<u8>, delay: Duration) -> axum::response::Response {
    let stream = futures_util::stream::once(async move {
        tokio::time::sleep(delay).await;
        Ok::<_, std::io::Error>(axum::body::Bytes::from(payload))
    });
    axum::response::Response::builder()
        .status(axum::http::StatusCode::OK)
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::ETAG, "\"delayed\"")
        .body(axum::body::Body::from_stream(stream))
        .expect("构造延迟响应失败")
}

/// 构造 404 响应。
fn not_found() -> axum::response::Response {
    axum::response::Response::builder()
        .status(axum::http::StatusCode::NOT_FOUND)
        .body(axum::body::Body::empty())
        .expect("构造 404 响应失败")
}

/// 以「指定代理 + 全量下载」创建任务并返回任务 ID。
async fn start_full_task(server: &TestServer, proxy_id: i64) -> i64 {
    let response = create_task(
        server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let body: Value = response.json();
    body["data"]["id"].as_i64().expect("任务 ID")
}

/// 读取已落盘的测试包。
async fn read_cached_package(root: &std::path::Path) -> Vec<u8> {
    tokio::fs::read(
        root.join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"),
    )
    .await
    .expect("读取缓存文件失败")
}

/// 插入 rustup 仓库与代理绑定，返回代理 ID。
async fn seed_rustup_proxy(database: &DatabaseConnection, dist_url: &str) -> i64 {
    seed_rustup_proxy_with_update(database, dist_url, None).await
}

/// 插入 rustup 仓库与代理绑定，可同时配置 update-root。
async fn seed_rustup_proxy_with_update(
    database: &DatabaseConnection,
    dist_url: &str,
    update_url: Option<&str>,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let repository_id = repository::ActiveModel {
        code: Set("rustup".to_owned()),
        name: Set("rustup 仓库".to_owned()),
        kind: Set(2),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入仓库失败")
    .id;
    let proxy_id = proxy_repository::ActiveModel {
        code: Set("rustup-official".to_owned()),
        name: Set("rustup 官方".to_owned()),
        protocol_types: Set("2".to_owned()),
        rustup_dist_url: Set(Some(dist_url.to_owned())),
        rustup_update_url: Set(update_url.map(str::to_owned)),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理仓库失败")
    .id;
    repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_id),
        proxy_repository_id: Set(proxy_id),
        priority: Set(10),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入代理绑定失败");
    proxy_id
}

/// 只插入一个 rustup 代理仓库（不新增仓库绑定），供指定模式多代理用例使用。
async fn seed_additional_rustup_proxy(
    database: &DatabaseConnection,
    code: &str,
    dist_url: &str,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("rustup 代理 {code}")),
        protocol_types: Set("2".to_owned()),
        rustup_dist_url: Set(Some(dist_url.to_owned())),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入附加代理仓库失败")
    .id
}

/// 调整代理的失败重试次数（默认 0 表示每个代理只尝试一次）。
async fn set_retry_count(database: &DatabaseConnection, proxy_id: i64, retry_count: i32) {
    proxy_repository::Entity::update_many()
        .col_expr(
            proxy_repository::Column::RetryCount,
            Expr::value(retry_count),
        )
        .filter(proxy_repository::Column::Id.eq(proxy_id))
        .exec(database)
        .await
        .expect("更新代理重试次数失败");
}

/// 最小 channel manifest（不含包下载地址）。
fn manifest_text() -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str("xz_hash = \"");
    text.push_str(&"a".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text
}

/// 在 manifest 里追加一个官网新增、白名单尚未收录的平台。
fn manifest_with_extra_target(triple: &str) -> String {
    let mut text = manifest_text();
    text.push_str(&format!("[pkg.rust.target.{triple}]\navailable = true\n"));
    text.push_str(&format!(
        "xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-{triple}.tar.xz\"\n"
    ));
    text.push_str(&format!("xz_hash = \"{}\"\n", "b".repeat(64)));
    text.push_str("xz_size = 4321\n");
    text
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 带可下载包的 manifest。
fn manifest_with_package(root: &str, payload: &[u8]) -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str(&format!(
        "xz_url = \"{root}/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n"
    ));
    text.push_str(&format!("xz_hash = \"{}\"\n", sha256_hex(payload)));
    text.push_str(&format!("xz_size = {}\n", payload.len()));
    text
}

/// 在基础 manifest 上追加同一 host 的额外组件包。
fn manifest_with_components(
    root: &str,
    rust_payload: &[u8],
    components: &[(&str, &[u8])],
) -> String {
    let mut text = manifest_with_package(root, rust_payload);
    for (name, payload) in components {
        text.push_str(&format!("[pkg.{name}]\nversion = \"1.79.0\"\n"));
        text.push_str(&format!(
            "[pkg.{name}.target.x86_64-unknown-linux-gnu]\navailable = true\n"
        ));
        text.push_str(&format!(
            "xz_url = \"{root}/dist/2024-06-13/{name}-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n"
        ));
        text.push_str(&format!("xz_hash = \"{}\"\n", sha256_hex(payload)));
        text.push_str(&format!("xz_size = {}\n", payload.len()));
    }
    text
}

async fn create_task(server: &TestServer, body: Value) -> axum_test::TestResponse {
    server.post("/api/rustup/sync-tasks").json(&body).await
}

/// 轮询任务直到进入给定状态。
async fn wait_for_status(server: &TestServer, task_id: i64, expected: &[i64]) -> Value {
    // 全量测试并行执行时下载链路与数据库连接都会被拖慢；用墙钟上限而不是固定次数，
    // 避免机器负载高时轮询次数先被耗尽。上限 120 秒，仍为有界轮询。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    let mut last: Option<Value> = None;
    while tokio::time::Instant::now() < deadline {
        let response = server
            .get(&format!("/api/rustup/sync-tasks/{task_id}"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        let status = body["data"]["status"].as_i64().unwrap_or(0);
        if expected.contains(&status) {
            return body;
        }
        last = Some(body);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("任务 {task_id} 未进入期望状态 {expected:?}，最后一次响应：{last:?}");
}

#[tokio::test]
async fn create_metadata_task_syncs_snapshot() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root).await;

    let response = create_task(
        &server(Arc::clone(&state)),
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let created: Value = response.json();
    let task_id = created["data"]["id"].as_i64().expect("任务 ID");
    assert_eq!(created["data"]["status"].as_i64(), Some(1));
    assert_eq!(created["data"]["phase"].as_i64(), Some(1));

    let task = wait_for_status(&server(Arc::clone(&state)), task_id, &[6]).await;
    assert_eq!(task["data"]["resolvedVersion"].as_str(), Some("1.79.0"));
    assert!(task["data"]["snapshotId"].as_i64().is_some());
    assert_eq!(task["data"]["phase"].as_i64(), Some(5));

    let snapshot_id = task["data"]["snapshotId"].as_i64().expect("快照 ID");
    let snapshot = server(Arc::clone(&state))
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    snapshot.assert_status_ok();
    let snapshot: Value = snapshot.json();
    assert_eq!(snapshot["data"]["version"].as_str(), Some("1.79.0"));
    assert_eq!(snapshot["data"]["totalFiles"].as_i64(), Some(1));
    assert_eq!(snapshot["data"]["syncMode"].as_i64(), Some(1));
}

#[tokio::test]
async fn create_task_rejects_empty_version() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = create_task(&server(state), json!({})).await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40003"));
}

#[tokio::test]
async fn create_task_requires_online_rustup() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let mut config = (*state.config()).clone();
    config.deployment.offline_lock = true;
    let locked = AppState::with_database(config, state.require_database().expect("数据库").clone());
    let response = create_task(&server(locked), json!({ "version": "stable" })).await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40009"));
}

#[tokio::test]
async fn create_task_requires_proxy_ids_for_include_mode() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = create_task(
        &server(state),
        json!({ "version": "stable", "proxySelectionMode": 2 }),
    )
    .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40006"));
}

#[tokio::test]
async fn create_task_requires_existing_proxy() {
    let Some((state, _database, _root)) = prepare().await else {
        return;
    };
    let response = create_task(
        &server(state),
        json!({ "version": "stable", "proxySelectionMode": 2, "proxyRepositoryIds": [987654] }),
    )
    .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"].as_str(), Some("40003"));
}

#[tokio::test]
async fn list_and_live_views_expose_task_state() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id],
            "hostTriples": ["x86_64-unknown-linux-gnu"]
        }),
    )
    .await;
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    wait_for_status(&server, task_id, &[6]).await;

    let list = server.get("/api/rustup/sync-tasks?page=1&size=10").await;
    list.assert_status_ok();
    let list: Value = list.json();
    assert_eq!(list["data"]["total"].as_i64(), Some(1));
    assert_eq!(list["data"]["items"][0]["id"].as_i64(), Some(task_id));
    assert_eq!(
        list["data"]["items"][0]["availableActions"][0].as_i64(),
        Some(6)
    );

    let files = server
        .get(&format!("/api/rustup/sync-tasks/{task_id}/files"))
        .await;
    files.assert_status_ok();
    let files: Value = files.json();
    assert_eq!(files["data"]["total"].as_i64(), Some(0));

    // fileStatus 必须是 camelCase 才能被解析；非法值应被后端拒绝而非静默忽略。
    let invalid = server
        .get(&format!(
            "/api/rustup/sync-tasks/{task_id}/live?filePage=1&fileSize=10&fileStatus=999"
        ))
        .await;
    invalid.assert_status_bad_request();
    let invalid_body: Value = invalid.json();
    assert_eq!(invalid_body["code"], "40003");

    // 合法 fileStatus 走通，且分页参数按 camelCase 生效。
    let live = server
        .get(&format!(
            "/api/rustup/sync-tasks/{task_id}/live?filePage=1&fileSize=10&fileStatus=1"
        ))
        .await;
    live.assert_status_ok();
    let live: Value = live.json();
    assert_eq!(live["data"]["task"]["status"].as_i64(), Some(6));
    assert_eq!(
        live["data"]["task"]["availableActions"][0].as_i64(),
        Some(6)
    );
    assert_eq!(live["data"]["progressPercent"].as_i64(), Some(100));
    assert_eq!(
        live["data"]["proxyRepositoryIds"][0].as_i64(),
        Some(proxy_id)
    );
    assert_eq!(
        live["data"]["hostTriples"][0].as_str(),
        Some("x86_64-unknown-linux-gnu")
    );
    assert_eq!(live["data"]["availableActions"][0].as_i64(), Some(6));
}

#[tokio::test]
async fn pause_and_resume_terminal_task_reports_errors() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    wait_for_status(&server, task_id, &[6]).await;

    let pause = server
        .post(&format!("/api/rustup/sync-tasks/{task_id}/pause"))
        .await;
    pause.assert_status_conflict();
    let pause: Value = pause.json();
    assert_eq!(pause["code"].as_str(), Some("40901"));

    let resume = server
        .post(&format!("/api/rustup/sync-tasks/{task_id}/resume"))
        .await;
    resume.assert_status_conflict();
    let resume: Value = resume.json();
    assert_eq!(resume["code"].as_str(), Some("40901"));
}

#[tokio::test]
async fn delete_terminal_task_removes_it() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let body = manifest_text();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    wait_for_status(&server, task_id, &[6]).await;

    let deleted = server
        .delete(&format!("/api/rustup/sync-tasks/{task_id}"))
        .await;
    deleted.assert_status_ok();

    let missing = server
        .get(&format!("/api/rustup/sync-tasks/{task_id}"))
        .await;
    missing.assert_status_not_found();
    let missing: Value = missing.json();
    assert_eq!(missing["code"].as_str(), Some("40402"));
}

#[tokio::test]
async fn full_mode_downloads_files_to_dist_cache() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload = b"fake-rust-package-bytes".to_vec();
    let stub_payload = payload.clone();
    let root_url = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &stub_payload);
        let package = stub_payload.clone();
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                (200, manifest.clone().into_bytes())
            } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                (200, package.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root_url).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );
    assert_eq!(task["data"]["totalFiles"].as_i64(), Some(1));
    assert_eq!(task["data"]["finishedFiles"].as_i64(), Some(1));

    let cached =
        root.join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    assert!(cached.is_file(), "缓存文件应存在：{}", cached.display());
    let bytes = std::fs::read(&cached).expect("读取缓存文件");
    assert_eq!(bytes, payload);

    // 同一版本后续的元数据同步任务不能把 FULL 快照降级，否则本地扫描会取消 selected
    // 并可能把缺少的包文件误判为已同步完成。
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let metadata_task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("元数据任务 ID");
    let metadata_task = wait_for_status(&server, metadata_task_id, &[6, 7, 8]).await;
    assert_eq!(
        metadata_task["data"]["status"].as_i64(),
        Some(6),
        "元数据任务应成功：{metadata_task}"
    );
    let snapshot_id = metadata_task["data"]["snapshotId"]
        .as_i64()
        .expect("快照 ID");
    let snapshot = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}"))
        .await;
    snapshot.assert_status_ok();
    let snapshot: Value = snapshot.json();
    assert_eq!(snapshot["data"]["syncMode"].as_i64(), Some(3));
}

/// 同一版本重新同步时，批量合并必须更新变更包的元数据并重置其下载状态，
/// 未变化包保持原样。
#[tokio::test]
async fn metadata_resync_updates_changed_package_files_in_batch() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let first_rust = b"resync-rust-v1".to_vec();
    let second_rust = b"resync-rust-v2-with-more-bytes".to_vec();
    let rustfmt_payload = b"resync-rustfmt-v1".to_vec();
    let first_rust_hash = sha256_hex(&first_rust);
    let second_rust_hash = sha256_hex(&second_rust);
    let second_rust_len = second_rust.len() as i64;
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_for_handler = Arc::clone(&calls);
    let root_url = upstream_with(move |base| {
        let first = manifest_with_components(
            &base,
            &first_rust,
            &[("rustfmt", rustfmt_payload.as_slice())],
        );
        let second = manifest_with_components(
            &base,
            &second_rust,
            &[("rustfmt", rustfmt_payload.as_slice())],
        );
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                let index = calls_for_handler.fetch_add(1, Ordering::SeqCst);
                let body = if index == 0 { &first } else { &second };
                (200, body.clone().into_bytes())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root_url).await;
    let server = server(Arc::clone(&state));

    let created = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    created.assert_status_ok();
    let first_task_id = created.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let first_task = wait_for_status(&server, first_task_id, &[6, 7, 8]).await;
    assert_eq!(first_task["data"]["status"].as_i64(), Some(6));
    let snapshot_id = first_task["data"]["snapshotId"].as_i64().expect("快照 ID");

    let rows = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .all(&database)
        .await
        .expect("查询包文件失败");
    let rust_row = rows
        .iter()
        .find(|row| row.package_name == "rust")
        .expect("rust 包");
    let rustfmt_row = rows
        .iter()
        .find(|row| row.package_name == "rustfmt")
        .expect("rustfmt 包");
    assert_eq!(rust_row.sha256.as_deref(), Some(first_rust_hash.as_str()));

    let stale = rustup_package_file::ActiveModel {
        id: Set(rust_row.id),
        storage_path: Set(Some("stale/path".to_owned())),
        status: Set(3),
        retry_count: Set(2),
        error_message: Set(Some("stale".to_owned())),
        ..Default::default()
    };
    stale.update(&database).await.expect("写入陈旧下载状态失败");

    let created = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    created.assert_status_ok();
    let second_task_id = created.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let second_task = wait_for_status(&server, second_task_id, &[6, 7, 8]).await;
    assert_eq!(
        second_task["data"]["status"].as_i64(),
        Some(6),
        "第二次元数据任务应成功：{second_task}"
    );

    let updated_rust = rustup_package_file::Entity::find_by_id(rust_row.id)
        .one(&database)
        .await
        .expect("查询 rust 包失败")
        .expect("rust 包应存在");
    assert_eq!(
        updated_rust.sha256.as_deref(),
        Some(second_rust_hash.as_str())
    );
    assert_eq!(updated_rust.size_bytes, second_rust_len);
    assert_eq!(updated_rust.status, 1);
    assert_eq!(updated_rust.storage_path, None);
    assert_eq!(updated_rust.retry_count, 0);
    assert_eq!(updated_rust.error_message, None);

    let untouched_rustfmt = rustup_package_file::Entity::find_by_id(rustfmt_row.id)
        .one(&database)
        .await
        .expect("查询 rustfmt 包失败")
        .expect("rustfmt 包应存在");
    assert_eq!(untouched_rustfmt.sha256, rustfmt_row.sha256);
    assert_eq!(untouched_rustfmt.size_bytes, rustfmt_row.size_bytes);
    assert_eq!(untouched_rustfmt.updated_at, rustfmt_row.updated_at);
}

/// 任务完成后补拉额外组件：沿用源解析版本与代理、合并既有范围并复用已缓存文件。
#[tokio::test]
async fn supplement_task_appends_components_and_reuses_cache() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let rust_payload = b"supplement-rust-package".to_vec();
    let rustfmt_payload = b"supplement-rustfmt-package".to_vec();
    let clippy_payload = b"supplement-clippy-package".to_vec();
    let rust_stub = rust_payload.clone();
    let rustfmt_stub = rustfmt_payload.clone();
    let clippy_stub = clippy_payload.clone();
    let root_url = upstream_with(move |base| {
        let manifest = manifest_with_components(
            &base,
            &rust_stub,
            &[
                ("rustfmt", rustfmt_stub.as_slice()),
                ("clippy", clippy_stub.as_slice()),
            ],
        );
        let rust = rust_stub.clone();
        let rustfmt = rustfmt_stub.clone();
        let clippy = clippy_stub.clone();
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" || path == "dist/channel-rust-1.79.0.toml" {
                (200, manifest.clone().into_bytes())
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, rust.clone())
            } else if path.ends_with("rustfmt-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, rustfmt.clone())
            } else if path.ends_with("clippy-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, clippy.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root_url).await;
    let server = server(Arc::clone(&state));
    let created = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 2,
            "hostTriples": ["x86_64-unknown-linux-gnu"],
            "components": ["rustfmt"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    created.assert_status_ok();
    let source_id = created.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let source = wait_for_status(&server, source_id, &[6, 7, 8]).await;
    assert_eq!(
        source["data"]["status"].as_i64(),
        Some(6),
        "源任务应成功：{source}"
    );
    assert_eq!(source["data"]["totalFiles"].as_i64(), Some(2));
    assert_eq!(source["data"]["finishedFiles"].as_i64(), Some(2));
    let snapshot_id = source["data"]["snapshotId"].as_i64().expect("快照 ID");

    let supplement = server
        .post(&format!("/api/rustup/sync-tasks/{source_id}/supplement"))
        .json(&json!({ "mode": 2, "components": ["clippy"] }))
        .await;
    supplement.assert_status_ok();
    let created_supplement: Value = supplement.json();
    let supplement_id = created_supplement["data"]["id"]
        .as_i64()
        .expect("补拉任务 ID");
    assert_ne!(supplement_id, source_id);
    assert_eq!(
        created_supplement["data"]["requestedVersion"].as_str(),
        Some("1.79.0")
    );
    assert_eq!(created_supplement["data"]["syncMode"].as_i64(), Some(2));
    let followed = wait_for_status(&server, supplement_id, &[6, 7, 8]).await;
    assert_eq!(
        followed["data"]["status"].as_i64(),
        Some(6),
        "补拉任务应成功：{followed}"
    );
    assert_eq!(followed["data"]["snapshotId"].as_i64(), Some(snapshot_id));
    assert_eq!(followed["data"]["resolvedVersion"].as_str(), Some("1.79.0"));
    assert_eq!(followed["data"]["totalFiles"].as_i64(), Some(3));
    assert_eq!(followed["data"]["finishedFiles"].as_i64(), Some(3));
    assert_eq!(followed["data"]["skippedFiles"].as_i64(), Some(2));

    let selected = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_package_file::Column::Selected.eq(true))
        .all(&database)
        .await
        .expect("查询选中包失败");
    let mut names = selected
        .iter()
        .map(|file| file.package_name.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, vec!["clippy", "rust", "rustfmt"]);
    let clippy_cached = root
        .join("rustup/dist-cache/dist/2024-06-13/clippy-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    assert_eq!(
        std::fs::read(&clippy_cached).expect("读取 clippy 缓存"),
        clippy_payload
    );

    let wrong_version = server
        .post(&format!("/api/rustup/sync-tasks/{source_id}/supplement"))
        .json(&json!({ "version": "1.80.0", "mode": 2 }))
        .await;
    wrong_version.assert_status_bad_request();
    let wrong_version: Value = wrong_version.json();
    assert_eq!(wrong_version["code"].as_str(), Some("40003"));

    rustup_sync_task::Entity::update_many()
        .col_expr(rustup_sync_task::Column::Status, Expr::value(2))
        .filter(rustup_sync_task::Column::Id.eq(source_id))
        .exec(&database)
        .await
        .expect("更新源任务状态失败");
    let active = server
        .post(&format!("/api/rustup/sync-tasks/{source_id}/supplement"))
        .json(&json!({ "mode": 2 }))
        .await;
    active.assert_status_conflict();
    let active: Value = active.json();
    assert_eq!(active["code"].as_str(), Some("40901"));
    rustup_sync_task::Entity::update_many()
        .col_expr(rustup_sync_task::Column::Status, Expr::value(6))
        .filter(rustup_sync_task::Column::Id.eq(source_id))
        .exec(&database)
        .await
        .expect("恢复源任务状态失败");
}
/// 一个代理失败后必须立即切换到下一个代理，不能先在坏源上把重试次数耗尽。
#[tokio::test]
async fn bad_proxy_is_tried_once_before_switching_to_next_proxy() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let payload = b"failover-package-bytes".to_vec();
    let first_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let second_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let first_payload = payload.clone();
    let first_count = Arc::clone(&first_calls);
    let first = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &first_payload);
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                (200, manifest.clone().into_bytes())
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                first_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (500, Vec::new())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let second_payload = payload.clone();
    let second_count = Arc::clone(&second_calls);
    let second = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &second_payload);
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                (200, manifest.clone().into_bytes())
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                second_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (200, second_payload.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let first_proxy_id = seed_rustup_proxy(&database, &first).await;
    let second_proxy_id = seed_additional_rustup_proxy(&database, "second-mirror", &second).await;
    set_retry_count(&database, first_proxy_id, 1).await;
    set_retry_count(&database, second_proxy_id, 1).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [first_proxy_id, second_proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "切换健康代理后任务应成功：{task}"
    );
    assert_eq!(
        first_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "第一个代理失败一次后应立即换源，不应同源先重试"
    );
    assert_eq!(
        second_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "第二个代理应一次下载成功"
    );
}

/// 运行中的任务存在失败文件时可立即重排失败文件，而不必等待其余文件结束。
#[tokio::test]
async fn running_task_can_retry_failed_files_immediately() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let hanging_payload = b"hanging-package-bytes".to_vec();
    let linux_payload = b"retryable-package-bytes".to_vec();
    let linux_attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hanging = upstream_raw(move |base| {
        let mut manifest = manifest_with_package(&base, &linux_payload);
        manifest.push_str("[pkg.rust.target.x86_64-pc-windows-gnu]\navailable = true\n");
        manifest.push_str(&format!(
            "xz_url = \"{base}/dist/2024-06-13/rustc-1.79.0-x86_64-pc-windows-gnu.tar.xz\"\n"
        ));
        manifest.push_str(&format!("xz_hash = \"{}\"\n", sha256_hex(&hanging_payload)));
        manifest.push_str(&format!("xz_size = {}\n", hanging_payload.len()));
        let package = hanging_payload.clone();
        let linux = linux_payload.clone();
        let attempts = Arc::clone(&linux_attempts);
        move |path: String, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                full_response(manifest.as_bytes(), "\"two-targets\"")
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                if attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    not_found()
                } else {
                    full_response(&linux, "\"linux-retry-ok\"")
                }
            } else if path.ends_with("rustc-1.79.0-x86_64-pc-windows-gnu.tar.xz") {
                delayed_response(package.clone(), Duration::from_secs(2))
            } else {
                not_found()
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &hanging).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");

    let mut running_window_seen = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut failed_file_id = 0;
    while tokio::time::Instant::now() < deadline {
        let live = server
            .get(&format!(
                "/api/rustup/sync-tasks/{task_id}/live?filePage=1&fileSize=20"
            ))
            .await;
        live.assert_status_ok();
        let live: Value = live.json();
        let failed = live["data"]["files"]["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|item| item["status"].as_i64() == Some(6))
                    .count()
            })
            .unwrap_or(0);
        let running = live["data"]["fileCounts"]["running"].as_i64().unwrap_or(0);
        let can_retry = live["data"]["availableActions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action.as_i64() == Some(5)));
        if failed > 0 && running > 0 && can_retry {
            running_window_seen = true;
            if let Some(items) = live["data"]["files"]["items"].as_array() {
                for item in items {
                    if item["status"].as_i64() == Some(6) {
                        failed_file_id = item["id"].as_i64().unwrap_or(0);
                    }
                }
            }
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        running_window_seen,
        "任务应同时存在失败文件与运行中文件，才能验证运行中重试"
    );
    assert!(failed_file_id > 0, "应能定位失败文件");
    let task_before = rustup_sync_task::Entity::find_by_id(task_id)
        .one(&database)
        .await
        .expect("查询任务")
        .expect("任务存在");
    let token_before = task_before
        .jobrunr_job_id
        .clone()
        .expect("任务应已有运行 token");

    let retry = server
        .post(&format!("/api/rustup/sync-tasks/{task_id}/retry-failed"))
        .await;
    retry.assert_status_ok();
    let retry_body: Value = retry.json();
    assert_eq!(retry_body["message"].as_str(), Some("操作成功"));
    assert_eq!(
        retry_body["data"]["message"].as_str(),
        Some("失败文件已重新排队")
    );

    let task_after = rustup_sync_task::Entity::find_by_id(task_id)
        .one(&database)
        .await
        .expect("查询任务")
        .expect("任务存在");
    assert_eq!(
        task_after.jobrunr_job_id.as_deref(),
        Some(token_before.as_str()),
        "运行中重试不应换发 runToken"
    );
    let file_after = rustup_sync_task_file::Entity::find_by_id(failed_file_id)
        .one(&database)
        .await
        .expect("查询失败文件")
        .expect("文件存在");
    assert!(
        file_after.status != cratestack_rustup::FILE_STATUS_FAILED || file_after.retry_count > 1,
        "失败文件应已重新排队并再次执行，而不是保持原失败状态"
    );

    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "失败文件重跑成功后任务应恢复成功：{task}"
    );
    let snapshot_id = task_after.snapshot_id.expect("任务应关联快照");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut snapshot = None;
    while tokio::time::Instant::now() < deadline {
        let current = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&database)
            .await
            .expect("查询快照")
            .expect("快照存在");
        if current.status == 3 && current.failed_files == 0 {
            snapshot = Some(current);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let snapshot = snapshot.expect("失败文件重跑后快照应恢复成功状态");
    assert_eq!(snapshot.failed_files, 0);
    assert_eq!(snapshot.downloaded_files, 2);
    assert_eq!(snapshot.release_status, Some(3));
}

/// 失败任务重试时应把旧 runToken 遗留的排队文件一并重置，避免任务永久卡在未完成。
#[tokio::test]
async fn retry_failed_resets_stale_queued_files() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let payload = b"retry-stale-queued-bytes";
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stub = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, payload);
        let attempts = Arc::clone(&attempts);
        move |path: String, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                full_response(manifest.as_bytes(), "\"stale-manifest\"")
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                if attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    not_found()
                } else {
                    full_response(payload, "\"stale-retry\"")
                }
            } else {
                not_found()
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let failed = wait_for_status(&server, task_id, &[7, 8]).await;
    assert!([7, 8].contains(&failed["data"]["status"].as_i64().unwrap_or(0)));

    let file = rustup_sync_task_file::Entity::find()
        .filter(rustup_sync_task_file::Column::TaskId.eq(task_id))
        .one(&database)
        .await
        .expect("查询文件任务")
        .expect("文件任务存在");
    rustup_sync_task_file::ActiveModel {
        id: Set(file.id),
        status: Set(cratestack_rustup::FILE_STATUS_QUEUED),
        run_token: Set(Some("stale-run-token".to_owned())),
        ..Default::default()
    }
    .update(&database)
    .await
    .expect("写入旧排队状态");

    let retry = server
        .post(&format!("/api/rustup/sync-tasks/{task_id}/retry-failed"))
        .await;
    retry.assert_status_ok();
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "重试应完成并下载旧排队文件：{task}"
    );
    let file = rustup_sync_task_file::Entity::find_by_id(file.id)
        .one(&database)
        .await
        .expect("查询文件任务")
        .expect("文件任务存在");
    assert_eq!(file.status, cratestack_rustup::FILE_STATUS_DOWNLOADED);
    assert_ne!(file.run_token.as_deref(), Some("stale-run-token"));
}

/// 运行中手动重试的失败文件应优先于尚未开始的普通队列文件，
/// 不能等全部原始文件下载完毕后才再次下载。
#[tokio::test]
async fn retried_failed_file_runs_before_remaining_queued_files() {
    let Some((state, database, _root)) = prepare_with_download_concurrency(1).await else {
        return;
    };
    let retry_payload = b"retry-priority-package".to_vec();
    let slow_payload = b"slow-middle-package".to_vec();
    let last_payload = b"last-queued-package".to_vec();
    let retry_attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let order = Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
    let stub = upstream_raw({
        let retry_payload = retry_payload.clone();
        let slow_payload = slow_payload.clone();
        let last_payload = last_payload.clone();
        let retry_attempts = Arc::clone(&retry_attempts);
        let order = Arc::clone(&order);
        move |base| {
            let mut manifest =
                String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
            for (triple, payload) in [
                ("aarch64-unknown-linux-gnu", &retry_payload),
                ("x86_64-pc-windows-gnu", &slow_payload),
                ("x86_64-unknown-linux-gnu", &last_payload),
            ] {
                manifest.push_str(&format!("[pkg.rust.target.{triple}]\navailable = true\n"));
                manifest.push_str(&format!(
                    "xz_url = \"{base}/dist/2024-06-13/rustc-1.79.0-{triple}.tar.xz\"\n"
                ));
                manifest.push_str(&format!("xz_hash = \"{}\"\n", sha256_hex(payload)));
                manifest.push_str(&format!("xz_size = {}\n", payload.len()));
            }
            let record = {
                let order = Arc::clone(&order);
                move |label: &'static str| {
                    if let Ok(mut entries) = order.lock() {
                        entries.push(label);
                    }
                }
            };
            move |path: String, _headers| {
                if path == "dist/channel-rust-stable.toml" {
                    full_response(manifest.as_bytes(), "\"priority-manifest\"")
                } else if path.ends_with("rustc-1.79.0-aarch64-unknown-linux-gnu.tar.xz") {
                    if retry_attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                        record("retry-fail");
                        not_found()
                    } else {
                        record("retry-success");
                        full_response(&retry_payload, "\"retry-priority\"")
                    }
                } else if path.ends_with("rustc-1.79.0-x86_64-pc-windows-gnu.tar.xz") {
                    record("slow-windows");
                    delayed_response(slow_payload.clone(), Duration::from_secs(3))
                } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                    record("last-linux");
                    full_response(&last_payload, "\"last-linux\"")
                } else {
                    not_found()
                }
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");

    // 等首个文件失败、慢文件正在下载时再触发重试，确保重试发生在原始队列完成之前。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut ready = false;
    while tokio::time::Instant::now() < deadline {
        let live = server
            .get(&format!(
                "/api/rustup/sync-tasks/{task_id}/live?filePage=1&fileSize=20"
            ))
            .await;
        live.assert_status_ok();
        let live: Value = live.json();
        let failed = live["data"]["fileCounts"]["failed"].as_i64().unwrap_or(0);
        let running = live["data"]["fileCounts"]["running"].as_i64().unwrap_or(0);
        let can_retry = live["data"]["availableActions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action.as_i64() == Some(5)));
        if failed > 0 && running > 0 && can_retry {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        ready,
        "任务应同时出现失败文件与运行中文件，才能触发运行中重试"
    );

    let retry = server
        .post(&format!("/api/rustup/sync-tasks/{task_id}/retry-failed"))
        .await;
    retry.assert_status_ok();
    let retry_body: Value = retry.json();
    assert_eq!(
        retry_body["data"]["message"].as_str(),
        Some("失败文件已重新排队")
    );

    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "重试文件与剩余文件完成后任务应成功：{task}"
    );
    let entries = order.lock().expect("读取请求顺序").clone();
    assert_eq!(
        entries,
        vec!["retry-fail", "slow-windows", "retry-success", "last-linux"],
        "手动重试的失败文件应在剩余排队文件之前执行"
    );
}

#[tokio::test]
async fn include_rustup_caches_update_root_files() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let manifest = manifest_text();
    let init_bytes = b"fake-rustup-init".to_vec();
    let init_sha = sha256_hex(&init_bytes);
    let release = "schema-version = \"1\"\nversion = \"1.28.1\"\n";
    let stub = upstream(move |path| {
        let body: Option<Vec<u8>> = match path.as_str() {
            "dist/channel-rust-stable.toml" => Some(manifest.clone().into_bytes()),
            "release-stable.toml" => Some(release.as_bytes().to_vec()),
            "archive/1.28.1/x86_64-unknown-linux-gnu/rustup-init"
            | "dist/x86_64-unknown-linux-gnu/rustup-init" => Some(init_bytes.clone()),
            "archive/1.28.1/x86_64-unknown-linux-gnu/rustup-init.sha256"
            | "dist/x86_64-unknown-linux-gnu/rustup-init.sha256" => {
                Some(init_sha.clone().into_bytes())
            }
            _ => None,
        };
        match body {
            Some(bytes) => (200, bytes),
            None => (404, Vec::new()),
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy_with_update(&database, &stub, Some(&stub)).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "includeRustup": true,
            "hostTriples": ["x86_64-unknown-linux-gnu"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );

    let update_root = root.join("rustup/update-cache");
    for relative in [
        "release-stable.toml",
        "archive/1.28.1/x86_64-unknown-linux-gnu/rustup-init",
        "archive/1.28.1/x86_64-unknown-linux-gnu/rustup-init.sha256",
        "dist/x86_64-unknown-linux-gnu/rustup-init",
        "dist/x86_64-unknown-linux-gnu/rustup-init.sha256",
    ] {
        let cached = update_root.join(relative);
        assert!(
            cached.is_file(),
            "update-root 缓存应存在：{}",
            cached.display()
        );
    }
    let cached_init = update_root.join("dist/x86_64-unknown-linux-gnu/rustup-init");
    let bytes = std::fs::read(&cached_init).expect("读取 update-root 缓存");
    assert_eq!(bytes, b"fake-rustup-init".to_vec());
}

#[tokio::test]
async fn include_rustup_without_host_triples_caches_all_platforms() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let manifest = manifest_text();
    let init_bytes = b"fake-rustup-init".to_vec();
    let init_sha = sha256_hex(&init_bytes);
    let release = "schema-version = \"1\"\nversion = \"1.28.1\"\n";
    // 未指定平台时预缓存全部 41 个平台；桩服务对任意 triple 都返回同一份
    // rustup-init，从而验证「空 hostTriples 不再空转」。
    let stub = upstream(move |path| {
        // 桩服务对任意 triple 都返回同一份 rustup-init，路径前缀只需区分
        // archive/dist 两种引导位置与本体/校验文件两类请求。
        let is_init = (path.starts_with("archive/1.28.1/") || path.starts_with("dist/"))
            && (path.ends_with("/rustup-init") || path.ends_with("/rustup-init.exe"));
        let is_init_sha = (path.starts_with("archive/1.28.1/") || path.starts_with("dist/"))
            && (path.ends_with("/rustup-init.sha256") || path.ends_with("/rustup-init.exe.sha256"));
        let body: Option<Vec<u8>> = if path == "dist/channel-rust-stable.toml" {
            Some(manifest.clone().into_bytes())
        } else if path == "release-stable.toml" {
            Some(release.as_bytes().to_vec())
        } else if is_init {
            Some(init_bytes.clone())
        } else if is_init_sha {
            Some(init_sha.clone().into_bytes())
        } else {
            None
        };
        match body {
            Some(bytes) => (200, bytes),
            None => (404, Vec::new()),
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy_with_update(&database, &stub, Some(&stub)).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "includeRustup": true,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );

    let update_root = root.join("rustup/update-cache");
    // Windows triple 的引导文件是 rustup-init.exe，其余平台是 rustup-init。
    for (triple, file_name) in [
        ("x86_64-unknown-linux-gnu", "rustup-init"),
        ("aarch64-apple-darwin", "rustup-init"),
        ("x86_64-pc-windows-msvc", "rustup-init.exe"),
    ] {
        for relative in [
            format!("archive/1.28.1/{triple}/{file_name}"),
            format!("dist/{triple}/{file_name}"),
        ] {
            let cached = update_root.join(&relative);
            assert!(
                cached.is_file(),
                "未指定平台时应预缓存全部平台，缺少：{}",
                cached.display()
            );
        }
    }
    assert!(update_root.join("release-stable.toml").is_file());
}

#[tokio::test]
async fn include_rustup_rejects_unsafe_host_triple() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let manifest = manifest_text();
    let release = "version = \"1.28.1\"\n";
    let stub = upstream(move |path| match path.as_str() {
        "dist/channel-rust-stable.toml" => (200, manifest.clone().into_bytes()),
        "release-stable.toml" => (200, release.as_bytes().to_vec()),
        _ => (404, Vec::new()),
    })
    .await;
    let proxy_id = seed_rustup_proxy_with_update(&database, &stub, Some(&stub)).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "includeRustup": true,
            "hostTriples": ["../etc/passwd"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(8),
        "非法 host triple 应让任务失败：{task}"
    );
}

/// dist 清单里的平台若没有官方 rustup-init，不应进入 update-root 预缓存。
#[tokio::test]
async fn include_rustup_ignores_platforms_without_rustup_init() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let new_triple = "x86_64-unknown-newlib";
    assert!(
        !cratestack_rustup::platform::supports_rustup_init(new_triple),
        "该平台不应出现在内置白名单里"
    );
    let manifest = manifest_with_extra_target(new_triple);
    let init_bytes = b"fake-rustup-init".to_vec();
    let init_sha = sha256_hex(&init_bytes);
    let release = "schema-version = \"1\"\nversion = \"1.28.1\"\n";
    let stub = upstream(move |path| {
        let is_init = (path.starts_with("archive/1.28.1/") || path.starts_with("dist/"))
            && (path.ends_with("/rustup-init") || path.ends_with("/rustup-init.exe"));
        let is_init_sha = (path.starts_with("archive/1.28.1/") || path.starts_with("dist/"))
            && (path.ends_with("/rustup-init.sha256") || path.ends_with("/rustup-init.exe.sha256"));
        let body: Option<Vec<u8>> = if path == "dist/channel-rust-stable.toml" {
            Some(manifest.clone().into_bytes())
        } else if path == "release-stable.toml" {
            Some(release.as_bytes().to_vec())
        } else if is_init {
            Some(init_bytes.clone())
        } else if is_init_sha {
            Some(init_sha.clone().into_bytes())
        } else {
            None
        };
        match body {
            Some(bytes) => (200, bytes),
            None => (404, Vec::new()),
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy_with_update(&database, &stub, Some(&stub)).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 1,
            "includeRustup": true,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );

    let update_root = root.join("rustup/update-cache");
    for relative in [
        format!("archive/1.28.1/{new_triple}/rustup-init"),
        format!("dist/{new_triple}/rustup-init"),
    ] {
        assert!(
            !update_root.join(&relative).exists(),
            "无 rustup-init 的平台不应被预缓存：{relative}"
        );
    }
}

/// 大文件下载不再被响应超时掐断，且能完整落盘。
#[tokio::test]
async fn large_download_is_not_cut_by_response_timeout() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload: Vec<u8> = (0..(3 * 1024 * 1024))
        .map(|index| (index % 251) as u8)
        .collect();
    let package = payload.clone();
    let stub = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, &package);
        let package = package.clone();
        move |path, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                full_response(manifest.as_bytes(), "\"manifest\"")
            } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                full_response(&package, "\"package\"")
            } else {
                not_found()
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    let server = server(Arc::clone(&state));
    let task_id = start_full_task(&server, proxy_id).await;
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );
    let cached = read_cached_package(&root).await;
    assert_eq!(cached, payload);
}

/// 中断后重试应基于已有临时文件续传，而不是整份重下。
#[tokio::test]
async fn interrupted_download_resumes_from_existing_bytes() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|index| (index % 251) as u8)
        .collect();
    let total = payload.len() as u64;
    let half = (payload.len() / 2) as u64;
    let package = payload.clone();
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&attempts);
    let stub = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, &package);
        let package = package.clone();
        let counter = Arc::clone(&counter);
        move |path, headers| {
            if path == "dist/channel-rust-stable.toml" {
                return full_response(manifest.as_bytes(), "\"manifest\"");
            }
            if path != "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                return not_found();
            }
            let round = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if round == 0 {
                return interrupted_response(package.clone(), half as usize);
            }
            match range_start(&headers) {
                Some(start) => {
                    partial_response(&package[start as usize..], start, total, "\"package\"")
                }
                None => full_response(&package, "\"package\""),
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    set_retry_count(&database, proxy_id, 1).await;
    let server = server(Arc::clone(&state));
    let task_id = start_full_task(&server, proxy_id).await;
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "续传后任务应成功：{task}"
    );
    assert_eq!(
        attempts.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "上游应被请求两次"
    );
    let cached = read_cached_package(&root).await;
    assert_eq!(cached, payload, "续传拼出的文件必须与上游一致");
}

/// 跨镜像续传不能沿用上一来源的 If-Range，否则 ETag 不一致会导致 200 截断已下载字节。
#[tokio::test]
async fn cross_proxy_resume_does_not_reuse_if_range_validator() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|index| (index % 251) as u8)
        .collect();
    let total = payload.len() as u64;
    let half = payload.len() / 2;
    let first_payload = payload.clone();
    let first = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, &first_payload);
        let package = first_payload.clone();
        move |path, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                return full_response(manifest.as_bytes(), "\"manifest\"");
            }
            if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                return interrupted_response(package.clone(), half);
            }
            not_found()
        }
    })
    .await;
    let second_payload = payload.clone();
    let saw_if_range = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&saw_if_range);
    let second = upstream_raw(move |_base| {
        let package = second_payload.clone();
        move |path, headers| {
            if path != "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                return not_found();
            }
            if headers.contains_key(axum::http::header::IF_RANGE) {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                return axum::response::Response::builder()
                    .status(axum::http::StatusCode::BAD_REQUEST)
                    .body(axum::body::Body::empty())
                    .expect("构造 400 响应失败");
            }
            match range_start(&headers) {
                Some(start) => partial_response(
                    &package[start as usize..],
                    start,
                    total,
                    "\"second-mirror\"",
                ),
                None => full_response(&package, "\"second-mirror\""),
            }
        }
    })
    .await;
    let first_proxy_id = seed_rustup_proxy(&database, &first).await;
    let second_proxy_id = seed_additional_rustup_proxy(&database, "second-mirror", &second).await;
    set_retry_count(&database, first_proxy_id, 0).await;
    set_retry_count(&database, second_proxy_id, 0).await;
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [first_proxy_id, second_proxy_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "切换到第二镜像后续传应成功：{task}"
    );
    assert!(
        !saw_if_range.load(std::sync::atomic::Ordering::SeqCst),
        "跨镜像请求不得携带上一镜像的 If-Range"
    );
    let cached = read_cached_package(&root).await;
    assert_eq!(cached, payload, "跨镜像续传必须保留已有前缀并拼出相同内容");
}

/// Content-Range 起点与本地长度不一致时必须拒绝追加写。
#[tokio::test]
async fn mismatched_content_range_is_rejected() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload: Vec<u8> = (0..(1024 * 1024))
        .map(|index| (index % 251) as u8)
        .collect();
    let total = payload.len() as u64;
    let half = (payload.len() / 2) as u64;
    let package = payload.clone();
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stub = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, &package);
        let package = package.clone();
        let attempts = Arc::clone(&attempts);
        move |path, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                return full_response(manifest.as_bytes(), "\"manifest\"");
            }
            if path != "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                return not_found();
            }
            let round = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if round == 0 {
                return interrupted_response(package.clone(), half as usize);
            }
            // 故意返回错误的起点：0 而不是本地已有长度。
            partial_response(&package[..half as usize], 0, total, "\"package\"")
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    set_retry_count(&database, proxy_id, 1).await;
    let server = server(Arc::clone(&state));
    let task_id = start_full_task(&server, proxy_id).await;
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(7),
        "任务应部分失败：{task}"
    );
    assert!(
        !root
            .join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
            .exists(),
        "错位拼接的响应不得落盘"
    );
    let files = server
        .get(&format!("/api/rustup/sync-tasks/{task_id}/files"))
        .await;
    files.assert_status_ok();
    let body: Value = files.json();
    let message = body["data"]["items"][0]["lastError"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains("50201") && message.contains("Content-Range"),
        "错误信息应带稳定错误码并指出 Content-Range 无效：{message}"
    );
}

/// 上游读取中途断开时错误信息应可读，并保留临时文件供下次续传。
#[tokio::test]
async fn interrupted_response_keeps_partial_file() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload: Vec<u8> = (0..(1024 * 1024))
        .map(|index| (index % 251) as u8)
        .collect();
    let half = payload.len() / 2;
    let package = payload.clone();
    let stub = upstream_raw(move |base| {
        let manifest = manifest_with_package(&base, &package);
        let package = package.clone();
        move |path, _headers| {
            if path == "dist/channel-rust-stable.toml" {
                return full_response(manifest.as_bytes(), "\"manifest\"");
            }
            if path != "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                return not_found();
            }
            interrupted_response(package.clone(), half)
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    let server = server(Arc::clone(&state));
    let task_id = start_full_task(&server, proxy_id).await;
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(7),
        "任务应部分失败：{task}"
    );
    let temp = root.join("tmp/rustup-download").join(task_id.to_string());
    let mut pending = vec![temp];
    let mut found = false;
    while let Some(directory) = pending.pop() {
        let mut entries = tokio::fs::read_dir(&directory)
            .await
            .expect("暂存目录应存在");
        while let Some(entry) = entries.next_entry().await.expect("读取暂存目录失败") {
            if entry
                .file_type()
                .await
                .expect("读取暂存项类型失败")
                .is_dir()
            {
                pending.push(entry.path());
            } else if entry.file_name().to_string_lossy().ends_with(".part") {
                found = true;
            }
        }
    }
    assert!(found, "校验失败时应保留临时文件以便续传");
}

#[tokio::test]
async fn sync_task_preserves_last_proxy_and_upstream_url_on_not_found() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let package = b"missing-package-bytes".to_vec();
    let stub_payload = package.clone();
    let stub = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &stub_payload);
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                (200, manifest.clone().into_bytes())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &stub).await;
    let server = server(Arc::clone(&state));
    let task_id = start_full_task(&server, proxy_id).await;
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(7),
        "任务应部分失败：{task}"
    );
    let files = server
        .get(&format!("/api/rustup/sync-tasks/{task_id}/files"))
        .await;
    files.assert_status_ok();
    let body: Value = files.json();
    let item = &body["data"]["items"][0];
    assert_eq!(
        item["lastProxyRepositoryId"].as_i64(),
        Some(proxy_id),
        "失败文件应保留最后尝试的代理：{item}"
    );
    let message = item["lastError"].as_str().unwrap_or_default();
    let expected = format!("{stub}/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    assert!(
        message.contains(&expected),
        "错误信息应带实际请求的上游 URL：{message}"
    );
}

#[tokio::test]
async fn sync_task_skips_open_endpoint_after_manifest_failure() {
    let env = common::prepare_with(
        common::EnvOptions::new(
            "跳过 rustup 同步任务集成测试",
            "cratestack_rustup_health_it",
        ),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
            config.rustup_sync.counter_refresh_delay_ms = 50;
            config.proxy.health.enabled = true;
            config.proxy.health.failure_threshold = 1;
            config.proxy.health.cooldown_ms = 60_000;
            config.deployment.network_probe_enabled = false;
        },
    )
    .await;
    let Some(env) = env else {
        return;
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    let _refresh =
        cratestack_api::spawn_rustup_sync_counter_refresh(Arc::clone(&env.state), cancel.clone());
    let (state, database, root) = (env.state, env.database, env.root);

    let payload = b"fake-rust-package-bytes".to_vec();
    let stub_payload = payload.clone();
    let working_url = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &stub_payload);
        let package = stub_payload.clone();
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                (200, manifest.clone().into_bytes())
            } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                (200, package.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let failing_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&failing_calls);
    let failing_url = upstream(move |_path| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (500, Vec::new())
    })
    .await;

    // 首个代理指向必失败的桩，第二个指向可用的桩。
    let working_id = seed_rustup_proxy(&database, &working_url).await;
    let failing_id = seed_additional_rustup_proxy(&database, "rustup-failing", &failing_url).await;
    // 指定模式下按 proxyRepositoryIds 的顺序分配优先级（首个优先）。
    let server = server(Arc::clone(&state));
    let response = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [failing_id, working_id]
        }),
    )
    .await;
    response.assert_status_ok();
    let task_id = response.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let task = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        task["data"]["status"].as_i64(),
        Some(6),
        "任务应成功：{task}"
    );
    let failing_count = failing_calls.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        failing_count >= 1,
        "首个端点应至少失败一次以触发熔断，实际 {failing_count}"
    );
    assert!(
        failing_count <= 2,
        "首个端点熔断后不应在后续请求中重复尝试，实际 {failing_count}"
    );
    let cached =
        root.join("rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    assert!(cached.is_file(), "缓存文件应存在：{}", cached.display());
    assert_eq!(std::fs::read(&cached).expect("读取缓存文件"), payload);
}

/// 长时间无进度更新的 RUNNING 文件任务应被回收重排，避免任务永久卡死。
#[tokio::test]
async fn stale_running_file_is_requeued_but_fresh_and_paused_are_kept() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let now = cratestack_common::time::now().fixed_offset();
    let old = now - chrono::TimeDelta::minutes(10);
    let make_task = |token: &str, pause_requested: bool| rustup_sync_task::ActiveModel {
        job_id: Set(None),
        jobrunr_job_id: Set(Some(token.to_owned())),
        snapshot_id: Set(None),
        requested_version: Set("stable".to_owned()),
        resolved_version: Set(None),
        sync_mode: Set(1),
        include_rustup: Set(false),
        status: Set(cratestack_rustup::TASK_STATUS_RUNNING),
        phase: Set(cratestack_rustup::TASK_PHASE_DOWNLOADING),
        proxy_selection_mode: Set(2),
        total_files: Set(0),
        finished_files: Set(0),
        failed_files: Set(0),
        skipped_files: Set(0),
        total_bytes: Set(0),
        downloaded_bytes: Set(0),
        pause_requested: Set(pause_requested),
        stop_requested: Set(false),
        error_message: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    let active = make_task("run-token-active", false)
        .insert(&database)
        .await
        .expect("插入运行中任务");
    let paused = make_task("run-token-paused", true)
        .insert(&database)
        .await
        .expect("插入暂停中任务");
    let make_file = |task_id: i64,
                     token: &str,
                     package_id: i64,
                     updated_at: chrono::DateTime<chrono::FixedOffset>| {
        rustup_sync_task_file::ActiveModel {
            task_id: Set(task_id),
            snapshot_id: Set(0),
            rustup_package_file_id: Set(package_id),
            run_token: Set(Some(token.to_owned())),
            status: Set(cratestack_rustup::FILE_STATUS_RUNNING),
            upstream_url: Set(
                "https://static.rust-lang.org/dist/2024-06-13/rustc.tar.xz".to_owned()
            ),
            cache_path: Set("rustup/dist-cache/dist/2024-06-13/rustc.tar.xz".to_owned()),
            temp_path: Set(None),
            expected_sha256: Set(None),
            expected_size_bytes: Set(0),
            downloaded_bytes: Set(0),
            accept_ranges: Set(Some(true)),
            retry_count: Set(0),
            last_proxy_repository_id: Set(None),
            last_error: Set(None),
            locked_by: Set(None),
            lock_until: Set(None),
            created_at: Set(old),
            updated_at: Set(updated_at),
            ..Default::default()
        }
    };
    let stale = make_file(active.id, "run-token-active", 1, old)
        .insert(&database)
        .await
        .expect("插入陈旧运行文件");
    let fresh = make_file(active.id, "run-token-active", 2, now)
        .insert(&database)
        .await
        .expect("插入新鲜运行文件");
    let paused_file = make_file(paused.id, "run-token-paused", 3, old)
        .insert(&database)
        .await
        .expect("插入暂停任务运行文件");
    let service = state.rustup_sync_task_service().expect("构建同步任务服务");
    let recovered = service
        .recover_stale_running_files(5 * 60 * 1000)
        .await
        .expect("回收陈旧运行文件");
    assert_eq!(recovered, 1, "只应回收时长超过阈值的运行文件");
    let stale_row = rustup_sync_task_file::Entity::find_by_id(stale.id)
        .one(&database)
        .await
        .expect("查询陈旧文件")
        .expect("陈旧文件存在");
    assert!(
        stale_row.updated_at > old,
        "陈旧运行文件应被回收重排并刷新更新时间"
    );
    let fresh_row = rustup_sync_task_file::Entity::find_by_id(fresh.id)
        .one(&database)
        .await
        .expect("查询新鲜文件")
        .expect("新鲜文件存在");
    assert_eq!(
        fresh_row.status,
        cratestack_rustup::FILE_STATUS_RUNNING,
        "仍有进度的文件不应被回收"
    );
    let paused_row = rustup_sync_task_file::Entity::find_by_id(paused_file.id)
        .one(&database)
        .await
        .expect("查询暂停文件")
        .expect("暂停文件存在");
    assert_eq!(
        paused_row.status,
        cratestack_rustup::FILE_STATUS_PAUSED,
        "暂停中的任务中陈旧文件应收敛为暂停态而不是重投"
    );
    assert!(
        paused_row.updated_at > old,
        "暂停任务中回收的陈旧文件应刷新更新时间"
    );
}

/// 运行中的 rustup 同步任务在启动恢复时退回 Pending 并返回重投所需的 run_token。
#[tokio::test]
async fn startup_recovery_requeues_running_sync_task() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let now = cratestack_common::time::now().fixed_offset();
    let insert = |run_token: &str, status: i32, pause_requested: bool| {
        let token = run_token.to_owned();
        rustup_sync_task::ActiveModel {
            job_id: Set(None),
            jobrunr_job_id: Set(Some(token)),
            snapshot_id: Set(None),
            requested_version: Set("stable".to_owned()),
            resolved_version: Set(None),
            sync_mode: Set(1),
            include_rustup: Set(false),
            status: Set(status),
            phase: Set(cratestack_rustup::TASK_PHASE_DOWNLOADING),
            proxy_selection_mode: Set(2),
            host_triples_json: Set(None),
            target_triples_json: Set(None),
            components_json: Set(None),
            total_files: Set(0),
            finished_files: Set(0),
            failed_files: Set(0),
            skipped_files: Set(0),
            total_bytes: Set(0),
            downloaded_bytes: Set(0),
            pause_requested: Set(pause_requested),
            stop_requested: Set(false),
            error_message: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
    };

    let running_token = "run-token-running";
    let running = insert(running_token, cratestack_rustup::TASK_STATUS_RUNNING, false);
    let task = running.insert(&database).await.expect("插入运行中任务");
    let paused = insert(
        "run-token-paused",
        cratestack_rustup::TASK_STATUS_RUNNING,
        true,
    );
    let paused_task = paused.insert(&database).await.expect("插入暂停请求任务");
    let canceling = insert(
        "run-token-canceling",
        cratestack_rustup::TASK_STATUS_CANCELING,
        false,
    );
    let mut canceling = canceling;
    canceling.stop_requested = Set(true);
    let canceling_task = canceling.insert(&database).await.expect("插入取消中任务");

    let service = cratestack_rustup::RustupSyncTaskService::new(
        database.clone(),
        (*state.config()).clone(),
        state.storage().clone(),
    );
    let recovered = service
        .recover_interrupted_tasks(60_000)
        .await
        .expect("恢复同步任务");
    assert!(recovered.contains(&(task.id, running_token.to_owned())));
    assert!(
        !recovered
            .iter()
            .any(|(task_id, _)| *task_id == paused_task.id),
        "pause_requested 的任务不应被恢复重投"
    );
    assert!(
        !recovered
            .iter()
            .any(|(task_id, _)| *task_id == canceling_task.id),
        "取消中的任务不应被恢复重投"
    );

    let row = rustup_sync_task::Entity::find_by_id(task.id)
        .one(&database)
        .await
        .expect("查询任务")
        .expect("任务存在");
    assert_eq!(row.status, cratestack_rustup::TASK_STATUS_PENDING);
    assert_eq!(row.phase, cratestack_rustup::TASK_PHASE_METADATA);
    let paused_row = rustup_sync_task::Entity::find_by_id(paused_task.id)
        .one(&database)
        .await
        .expect("查询任务")
        .expect("任务存在");
    assert_eq!(paused_row.status, cratestack_rustup::TASK_STATUS_RUNNING);
    let canceling_row = rustup_sync_task::Entity::find_by_id(canceling_task.id)
        .one(&database)
        .await
        .expect("查询取消中任务")
        .expect("取消中任务存在");
    assert_eq!(
        canceling_row.status,
        cratestack_rustup::TASK_STATUS_CANCELED
    );

    // 旧 run_token 的中断写回不得改动已经退回 Pending 的任务。
    let changed = service
        .requeue_interrupted(task.id, "stale-token", "服务关闭")
        .await
        .expect("中断写回");
    assert!(!changed);
}

#[tokio::test]
async fn not_found_manifest_is_negatively_cached_across_tasks() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let bad_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let bad_manifest_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let good_manifest_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let payload = b"cached-rust-package-bytes".to_vec();
    let stub_payload = payload.clone();
    let good_calls = Arc::clone(&good_manifest_calls);
    let good = upstream_with(move |base| {
        let manifest = manifest_with_package(&base, &stub_payload);
        let payload = stub_payload.clone();
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" {
                good_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (200, manifest.clone().into_bytes())
            } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
                (200, payload.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let bad_counter = Arc::clone(&bad_calls);
    let bad_manifest_counter = Arc::clone(&bad_manifest_calls);
    let bad = upstream(move |path| {
        bad_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if path == "dist/channel-rust-stable.toml" {
            bad_manifest_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        (404, Vec::new())
    })
    .await;
    let bad_proxy = seed_rustup_proxy(&database, &bad).await;
    let good_proxy = seed_additional_rustup_proxy(&database, "rustup-good", &good).await;
    let server = server(Arc::clone(&state));
    let body = json!({
        "version": "stable",
        "mode": 3,
        "proxySelectionMode": 2,
        "proxyRepositoryIds": [bad_proxy, good_proxy]
    });

    let first = create_task(&server, body.clone()).await;
    first.assert_status_ok();
    let first_id = first.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let first_task = wait_for_status(&server, first_id, &[6, 7, 8]).await;
    assert_eq!(
        first_task["data"]["status"].as_i64(),
        Some(6),
        "第一次任务应成功：{first_task}"
    );
    assert_eq!(
        bad_manifest_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "第一次任务对 404 端点只应请求一次 manifest"
    );
    let bad_calls_after_first = bad_calls.load(std::sync::atomic::Ordering::SeqCst);
    assert!(bad_calls_after_first > 0);

    let second = create_task(&server, body).await;
    second.assert_status_ok();
    let second_id = second.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let second_task = wait_for_status(&server, second_id, &[6, 7, 8]).await;
    assert_eq!(
        second_task["data"]["status"].as_i64(),
        Some(6),
        "第二次任务应成功：{second_task}"
    );
    assert!(
        good_manifest_calls.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "第二次任务应重新拉取 manifest 以验证负缓存生效"
    );
    assert_eq!(
        bad_manifest_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "负缓存有效期内第二次任务不应再次请求 404 manifest"
    );
    assert_eq!(
        bad_calls.load(std::sync::atomic::Ordering::SeqCst),
        bad_calls_after_first,
        "负缓存有效期内第二次任务不应新增对 404 端点的请求"
    );
}

/// 快照补拉预检、补拉任务与按缺失缓存补齐的完整链路。
#[tokio::test]
async fn snapshot_supplement_preview_and_pull_missing() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let rust_payload = b"snapshot-supplement-rust".to_vec();
    let rustfmt_payload = b"snapshot-supplement-rustfmt".to_vec();
    let clippy_payload = b"snapshot-supplement-clippy-package".to_vec();
    let rust_stub = rust_payload.clone();
    let rustfmt_stub = rustfmt_payload.clone();
    let clippy_stub = clippy_payload.clone();
    let root_url = upstream_with(move |base| {
        let manifest = manifest_with_components(
            &base,
            &rust_stub,
            &[
                ("rustfmt", rustfmt_stub.as_slice()),
                ("clippy", clippy_stub.as_slice()),
            ],
        );
        let rust = rust_stub.clone();
        let rustfmt = rustfmt_stub.clone();
        let clippy = clippy_stub.clone();
        move |path: String| {
            if path == "dist/channel-rust-stable.toml" || path == "dist/channel-rust-1.79.0.toml" {
                (200, manifest.clone().into_bytes())
            } else if path.ends_with("rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, rust.clone())
            } else if path.ends_with("rustfmt-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, rustfmt.clone())
            } else if path.ends_with("clippy-1.79.0-x86_64-unknown-linux-gnu.tar.xz") {
                (200, clippy.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root_url).await;
    let server = server(Arc::clone(&state));
    let created = create_task(
        &server,
        json!({
            "version": "stable",
            "mode": 2,
            "hostTriples": ["x86_64-unknown-linux-gnu"],
            "components": ["rustfmt"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    created.assert_status_ok();
    let source_id = created.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("任务 ID");
    let source = wait_for_status(&server, source_id, &[6, 7, 8]).await;
    assert_eq!(
        source["data"]["status"].as_i64(),
        Some(6),
        "源任务应成功：{source}"
    );
    let snapshot_id = source["data"]["snapshotId"].as_i64().expect("快照 ID");

    let preview = server
        .post(&format!(
            "/api/rustup/snapshots/{snapshot_id}/supplement/preview"
        ))
        .json(&json!({ "mode": 2, "components": ["clippy"] }))
        .await;
    preview.assert_status_ok();
    let preview: Value = preview.json();
    assert_eq!(preview["data"]["mergedMode"].as_i64(), Some(2));
    assert_eq!(preview["data"]["existingFileCount"].as_i64(), Some(2));
    assert_eq!(preview["data"]["newFileCount"].as_i64(), Some(1));
    assert_eq!(preview["data"]["alreadyCachedCount"].as_i64(), Some(2));
    assert_eq!(preview["data"]["skippedCount"].as_i64(), Some(2));
    assert_eq!(
        preview["data"]["estimatedDownloadBytes"].as_i64(),
        Some(clippy_payload.len() as i64)
    );
    assert_eq!(
        preview["data"]["newFiles"][0]["packageName"].as_str(),
        Some("clippy")
    );

    let supplement = server
        .post(&format!("/api/rustup/snapshots/{snapshot_id}/supplement"))
        .json(&json!({ "mode": 2, "components": ["clippy"] }))
        .await;
    supplement.assert_status_ok();
    let created_supplement: Value = supplement.json();
    let supplement_id = created_supplement["data"]["id"]
        .as_i64()
        .expect("补拉任务 ID");
    assert_eq!(
        created_supplement["data"]["snapshotId"].as_i64(),
        Some(snapshot_id)
    );
    let followed = wait_for_status(&server, supplement_id, &[6, 7, 8]).await;
    assert_eq!(
        followed["data"]["status"].as_i64(),
        Some(6),
        "快照补拉任务应成功：{followed}"
    );
    assert_eq!(followed["data"]["totalFiles"].as_i64(), Some(3));
    assert_eq!(followed["data"]["finishedFiles"].as_i64(), Some(3));
    assert_eq!(followed["data"]["skippedFiles"].as_i64(), Some(2));

    let clippy_path = root
        .join("rustup/dist-cache/dist/2024-06-13/clippy-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    assert_eq!(
        std::fs::read(&clippy_path).expect("读取 clippy 缓存"),
        clippy_payload
    );

    let no_missing = server
        .post(&format!("/api/rustup/snapshots/{snapshot_id}/pull-missing"))
        .json(&json!({}))
        .await;
    no_missing.assert_status(axum::http::StatusCode::CONFLICT);
    let no_missing_body: Value = no_missing.json();
    assert_eq!(no_missing_body["code"], "40901");

    let rustfmt_path = root
        .join("rustup/dist-cache/dist/2024-06-13/rustfmt-1.79.0-x86_64-unknown-linux-gnu.tar.xz");
    std::fs::remove_file(&rustfmt_path).expect("删除 rustfmt 缓存");
    let cache_pull = server
        .post("/api/rustup/cache/pull")
        .json(&json!({ "snapshotId": snapshot_id, "packageName": "rustfmt" }))
        .await;
    cache_pull.assert_status_ok();
    let created_cache_pull: Value = cache_pull.json();
    let cache_pull_id = created_cache_pull["data"]["id"]
        .as_i64()
        .expect("缓存补齐任务 ID");
    let cache_pulled = wait_for_status(&server, cache_pull_id, &[6, 7, 8]).await;
    assert_eq!(
        cache_pulled["data"]["status"].as_i64(),
        Some(6),
        "缓存页补齐任务应成功：{cache_pulled}"
    );
    assert_eq!(cache_pulled["data"]["totalFiles"].as_i64(), Some(1));
    assert_eq!(cache_pulled["data"]["finishedFiles"].as_i64(), Some(1));
    assert_eq!(
        std::fs::read(&rustfmt_path).expect("读取补齐后的 rustfmt 缓存"),
        rustfmt_payload
    );

    std::fs::remove_file(&clippy_path).expect("删除 clippy 缓存");
    let pull = server
        .post(&format!("/api/rustup/snapshots/{snapshot_id}/pull-missing"))
        .json(&json!({ "packageName": "clippy" }))
        .await;
    pull.assert_status_ok();
    let created_pull: Value = pull.json();
    let pull_id = created_pull["data"]["id"].as_i64().expect("补齐任务 ID");
    assert_eq!(
        created_pull["data"]["snapshotId"].as_i64(),
        Some(snapshot_id)
    );
    let pulled = wait_for_status(&server, pull_id, &[6, 7, 8]).await;
    assert_eq!(
        pulled["data"]["status"].as_i64(),
        Some(6),
        "补齐任务应成功：{pulled}"
    );
    assert_eq!(pulled["data"]["totalFiles"].as_i64(), Some(1));
    assert_eq!(pulled["data"]["finishedFiles"].as_i64(), Some(1));
    assert_eq!(
        std::fs::read(&clippy_path).expect("读取补齐后的 clippy 缓存"),
        clippy_payload
    );

    // 失败态快照仍应允许补拉预检与补齐，成功后可恢复为完成状态。
    std::fs::remove_file(&clippy_path).expect("删除 clippy 缓存");
    let failed = rustup_snapshot::ActiveModel {
        id: Set(snapshot_id),
        status: Set(4),
        ..Default::default()
    };
    failed.update(&database).await.expect("标记快照失败");
    let failed_preview = server
        .post(&format!(
            "/api/rustup/snapshots/{snapshot_id}/supplement/preview"
        ))
        .json(&json!({}))
        .await;
    failed_preview.assert_status_ok();
    let failed_pull = server
        .post(&format!("/api/rustup/snapshots/{snapshot_id}/pull-missing"))
        .json(&json!({ "packageName": "clippy" }))
        .await;
    failed_pull.assert_status_ok();
    let failed_pull_id = failed_pull.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("失败快照补齐任务 ID");
    let repaired = wait_for_status(&server, failed_pull_id, &[6, 7, 8]).await;
    assert_eq!(
        repaired["data"]["status"].as_i64(),
        Some(6),
        "失败快照补齐任务应成功：{repaired}"
    );
    assert!(clippy_path.is_file(), "失败快照补齐后应恢复缓存文件");
}

/// 真实代理拉取 manifest 与包文件后，快照页应立即可见并可继续补拉缺失文件。
#[tokio::test]
async fn proxy_manifest_and_cached_rust_src_appear_in_snapshots_and_pull_missing() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let version = "1.88.0";
    let rust_payload = b"proxy-snapshot-rust".to_vec();
    let rust_src_payload = b"proxy-snapshot-rust-src".to_vec();
    let rustfmt_payload = b"proxy-snapshot-rustfmt".to_vec();
    let rust_stub = rust_payload.clone();
    let rust_src_stub = rust_src_payload.clone();
    let rustfmt_stub = rustfmt_payload.clone();
    let root_url = upstream_with(move |base| {
        let manifest = format!(
            "date = \"2025-04-17\"\n\
[pkg.rust]\nversion = \"{version}\"\n\
[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n\
xz_url = \"{base}/dist/2025-04-17/rustc-{version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
xz_hash = \"{}\"\n\
xz_size = {}\n\
[pkg.rust-src]\nversion = \"{version}\"\n\
[pkg.rust-src.target.x86_64-unknown-linux-gnu]\navailable = true\n\
xz_url = \"{base}/dist/2025-04-17/rust-src-{version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
xz_hash = \"{}\"\n\
xz_size = {}\n\
[pkg.rustfmt]\nversion = \"{version}\"\n\
[pkg.rustfmt.target.x86_64-unknown-linux-gnu]\navailable = true\n\
xz_url = \"{base}/dist/2025-04-17/rustfmt-{version}-x86_64-unknown-linux-gnu.tar.xz\"\n\
xz_hash = \"{}\"\n\
xz_size = {}\n",
            sha256_hex(&rust_stub),
            rust_stub.len(),
            sha256_hex(&rust_src_stub),
            rust_src_stub.len(),
            sha256_hex(&rustfmt_stub),
            rustfmt_stub.len(),
        );
        let rust = rust_stub.clone();
        let rust_src = rust_src_stub.clone();
        let rustfmt = rustfmt_stub.clone();
        move |path: String| {
            if path == "dist/channel-rust-1.88.0.toml" {
                (200, manifest.clone().into_bytes())
            } else if path.ends_with(&format!("rustc-{version}-x86_64-unknown-linux-gnu.tar.xz")) {
                (200, rust.clone())
            } else if path.ends_with(&format!(
                "rust-src-{version}-x86_64-unknown-linux-gnu.tar.xz"
            )) {
                (200, rust_src.clone())
            } else if path.ends_with(&format!(
                "rustfmt-{version}-x86_64-unknown-linux-gnu.tar.xz"
            )) {
                (200, rustfmt.clone())
            } else {
                (404, Vec::new())
            }
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root_url).await;
    let server = server(Arc::clone(&state));

    // 先预热快照列表缓存为空，并模拟用户只通过代理缓存了 rust-src 的场景。
    let initial = server.get("/api/rustup/snapshots").await;
    initial.assert_status_ok();
    assert_eq!(initial.json::<Value>()["data"]["total"], json!(0));
    let rust_src_response = server
        .get(&format!(
            "/api/rustup/dist/2025-04-17/rust-src-{version}-x86_64-unknown-linux-gnu.tar.xz"
        ))
        .await;
    rust_src_response.assert_status_ok();

    let manifest_response = server
        .get("/api/rustup/dist/channel-rust-1.88.0.toml")
        .await;
    manifest_response.assert_status_ok();
    let manifest_text = manifest_response.text();
    assert!(
        manifest_text.contains("/api/rustup/dist/2025-04-17/"),
        "manifest 应重写为本地下载地址：{manifest_text}"
    );

    // 代理 manifest 拉取后无需等待检索缓存过期，立即能看到快照和已缓存文件。
    let listed = server.get("/api/rustup/snapshots").await;
    listed.assert_status_ok();
    let body: Value = listed.json();
    assert_eq!(body["data"]["total"], json!(1));
    let snapshot = body["data"]["items"]
        .as_array()
        .expect("快照列表")
        .iter()
        .find(|item| item["version"] == json!(version))
        .expect("代理 manifest 应自动生成快照");
    assert_eq!(snapshot["totalFiles"], json!(1));
    assert_eq!(snapshot["downloadedFiles"], json!(1));
    let snapshot_id = snapshot["id"].as_i64().expect("快照 ID");

    let discovery = server
        .get(&format!(
            "/api/rustup/cache/discovery?snapshotId={snapshot_id}&page=1&size=20"
        ))
        .await;
    discovery.assert_status_ok();
    let discovery: Value = discovery.json();
    assert_eq!(discovery["data"]["summary"]["totalEntries"], json!(3));
    assert_eq!(discovery["data"]["summary"]["cachedEntries"], json!(1));
    let discovery_items = discovery["data"]["page"]["items"]
        .as_array()
        .expect("发现条目");
    let rust_src_item = discovery_items
        .iter()
        .find(|item| item["packageName"] == json!("rust-src"))
        .expect("rust-src 发现条目");
    assert_eq!(rust_src_item["cached"], json!(true));

    // manifest 已存在时再通过代理下载 rust 包文件，应关联到同一快照并刷新计数。
    let rust_response = server
        .get(&format!(
            "/api/rustup/dist/2025-04-17/rustc-{version}-x86_64-unknown-linux-gnu.tar.xz"
        ))
        .await;
    rust_response.assert_status_ok();
    let after_file = server.get("/api/rustup/snapshots").await;
    after_file.assert_status_ok();
    let body: Value = after_file.json();
    let snapshot = body["data"]["items"]
        .as_array()
        .expect("快照列表")
        .iter()
        .find(|item| item["id"] == json!(snapshot_id))
        .expect("下载 rust 后快照仍存在");
    assert_eq!(snapshot["downloadedFiles"], json!(2));
    assert_eq!(snapshot["totalFiles"], json!(2));

    let discovery = server
        .get(&format!(
            "/api/rustup/cache/discovery?snapshotId={snapshot_id}&page=1&size=20"
        ))
        .await;
    discovery.assert_status_ok();
    assert_eq!(
        discovery.json::<Value>()["data"]["summary"]["cachedEntries"],
        json!(2)
    );

    let preview = server
        .post(&format!(
            "/api/rustup/snapshots/{snapshot_id}/supplement/preview"
        ))
        .json(&json!({ "mode": 3 }))
        .await;
    preview.assert_status_ok();
    let preview: Value = preview.json();
    assert_eq!(preview["data"]["existingFileCount"], json!(2));
    assert_eq!(preview["data"]["newFileCount"], json!(1));
    assert_eq!(preview["data"]["alreadyCachedCount"], json!(2));
    assert_eq!(
        preview["data"]["estimatedDownloadBytes"],
        json!(rustfmt_payload.len() as i64)
    );

    let supplement = server
        .post(&format!("/api/rustup/snapshots/{snapshot_id}/supplement"))
        .json(&json!({
            "mode": 3,
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }))
        .await;
    supplement.assert_status_ok();
    let task_id = supplement.json::<Value>()["data"]["id"]
        .as_i64()
        .expect("补拉任务 ID");
    let finished = wait_for_status(&server, task_id, &[6, 7, 8]).await;
    assert_eq!(
        finished["data"]["status"].as_i64(),
        Some(6),
        "代理导入快照应可继续补拉：{finished}"
    );
    let rustfmt_path = root.join(format!(
        "rustup/dist-cache/dist/2025-04-17/rustfmt-{version}-x86_64-unknown-linux-gnu.tar.xz"
    ));
    assert_eq!(
        std::fs::read(&rustfmt_path).expect("读取补拉后的 rustfmt 包"),
        rustfmt_payload
    );
    let files = server
        .get(&format!("/api/rustup/snapshots/{snapshot_id}/files"))
        .await;
    files.assert_status_ok();
    let files: Value = files.json();
    assert_eq!(files["data"]["summary"]["selectedFiles"], json!(3));
    assert_eq!(files["data"]["summary"]["cachedFiles"], json!(3));
}

/// 带主机闭包与交叉目标的完整平台 manifest。
fn manifest_with_platforms() -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    for package in ["rust", "rustc", "cargo", "rust-std"] {
        text.push_str(&format!(
            "[pkg.{package}.target.x86_64-unknown-linux-gnu]\navailable = true\n"
        ));
        text.push_str(&format!("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/{package}-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n"));
        text.push_str(&format!("xz_hash = \"{}\"\n", "c".repeat(64)));
        text.push_str("xz_size = 100\n");
    }
    text.push_str("[pkg.rust-std.target.wasm32-unknown-unknown]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rust-std-1.79.0-wasm32-unknown-unknown.tar.xz\"\n");
    text.push_str(&format!("xz_hash = \"{}\"\n", "d".repeat(64)));
    text.push_str("xz_size = 200\n");
    text
}

#[tokio::test]
async fn version_platforms_from_upstream_and_rejects_incompatible_scope() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let manifest = manifest_with_platforms();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-1.79.0.toml" {
            (200, manifest.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let proxy_id = seed_rustup_proxy(&database, &root).await;
    let server = server(Arc::clone(&state));

    let response = server.get("/api/rustup/versions/1.79.0/platforms").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["version"], json!("1.79.0"));
    assert_eq!(data["resolvedVersion"], json!("1.79.0"));
    assert_eq!(data["source"], json!("upstream"));
    let hosts = data["hostPlatforms"]
        .as_array()
        .expect("hostPlatforms 数组");
    assert!(
        hosts
            .iter()
            .any(|item| item["triple"] == "x86_64-unknown-linux-gnu")
    );
    let targets = data["targetPlatforms"]
        .as_array()
        .expect("targetPlatforms 数组");
    let wasm = targets
        .iter()
        .find(|item| item["triple"] == "wasm32-unknown-unknown")
        .expect("交叉目标 wasm32-unknown-unknown");
    assert_eq!(wasm["components"], json!(["rust-std"]));
    assert!(
        !hosts
            .iter()
            .any(|item| item["triple"] == "wasm32-unknown-unknown")
    );

    let invalid_host = create_task(
        &server,
        json!({
            "version": "1.79.0",
            "mode": 2,
            "hostTriples": ["riscv64gc-unknown-linux-gnu"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    assert_eq!(invalid_host.status_code().as_u16(), 400);
    let body: Value = invalid_host.json();
    assert_eq!(body["code"], "40003");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("不支持主机平台"), "{message}");

    let invalid_component = create_task(
        &server,
        json!({
            "version": "1.79.0",
            "mode": 2,
            "targetTriples": ["x86_64-unknown-linux-gnu"],
            "components": ["clippy"],
            "proxySelectionMode": 2,
            "proxyRepositoryIds": [proxy_id]
        }),
    )
    .await;
    assert_eq!(invalid_component.status_code().as_u16(), 400);
    let body: Value = invalid_component.json();
    assert_eq!(body["code"], "40003");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("不包含组件"), "{message}");
}

#[tokio::test]
async fn version_platforms_falls_back_when_primary_proxy_fails() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let manifest = manifest_with_platforms();
    let primary_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let primary_counter = Arc::clone(&primary_hits);
    let primary = upstream(move |path| {
        if path == "dist/channel-rust-1.79.0.toml" {
            primary_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (504, Vec::new())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let fallback_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let fallback_counter = Arc::clone(&fallback_hits);
    let fallback = upstream(move |path| {
        if path == "dist/channel-rust-1.79.0.toml" {
            fallback_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (200, manifest.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, &primary).await;
    let fallback_id = seed_additional_rustup_proxy(&database, "rustup-fallback", &fallback).await;
    let repository_model = repository::Entity::find()
        .filter(repository::Column::Code.eq("rustup"))
        .one(&database)
        .await
        .expect("查询 rustup 仓库失败")
        .expect("rustup 仓库存在");
    let now = cratestack_common::time::now().fixed_offset();
    repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_model.id),
        proxy_repository_id: Set(fallback_id),
        priority: Set(20),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&database)
    .await
    .expect("插入备用代理绑定失败");

    let server = server(Arc::clone(&state));
    let response = server.get("/api/rustup/versions/1.79.0/platforms").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let data = &body["data"];
    assert_eq!(data["source"], json!("upstream"));
    assert_eq!(data["warnings"], json!([]));
    assert!(
        data["hostPlatforms"]
            .as_array()
            .expect("hostPlatforms 数组")
            .iter()
            .any(|item| item["triple"] == "x86_64-unknown-linux-gnu")
    );
    assert_eq!(
        primary_hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "主代理失败一次后应切换到备用代理"
    );
    assert_eq!(
        fallback_hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "备用代理应返回一次 manifest"
    );
}
