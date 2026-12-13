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
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use axum_test::TestServer;
use rsp_api::AppState;
use rsp_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 同步任务集成测试", "rsp_rustup_sync_task_it"),
        |config| {
            config.deployment.mode = rsp_config::DeploymentMode::Mixed;
            config.rustup_sync.counter_refresh_delay_ms = 50;
        },
    )
    .await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let _refresh =
        rsp_api::spawn_rustup_sync_counter_refresh(Arc::clone(&env.state), cancel.clone());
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
    let now = chrono::Utc::now().fixed_offset();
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
    assert_eq!(body["code"].as_str(), Some("40002"));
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

/// 官网新增平台（白名单未收录）在 hostTriples 为空时也要被预缓存覆盖。
#[tokio::test]
async fn include_rustup_covers_platforms_discovered_from_manifest() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let new_triple = "x86_64-unknown-newlib";
    assert!(
        !rsp_rustup::platform::supports_rustup_init(new_triple),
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
        assert!(update_root.join(&relative).is_file(), "应预缓存 {relative}");
    }
}
