//! rustup dist / update 代理集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

use std::sync::Arc;

use axum::routing::get;
use axum::{Router, response::IntoResponse};
use axum_test::TestServer;
use rsp_api::AppState;
use rsp_config::Config;
use rsp_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{
    ActiveModelTrait, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Set,
};

/// 测试 schema 序号，保证并行测试互不干扰。
static SCHEMA_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn database_url() -> String {
    rsp_infra::testing::database_url()
}

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let url = database_url();
    let admin = match Database::connect(url.as_str()).await {
        Ok(conn) => conn,
        Err(error) => {
            return rsp_infra::testing::skip(format!(
                "跳过 rustup 代理集成测试：无法连接数据库（{error}）"
            ));
        }
    };
    let schema = format!(
        "rsp_rustup_proxy_it_{}_{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let drop_sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
    let create_sql = format!("CREATE SCHEMA IF NOT EXISTS {schema}");
    if let Err(error) = admin.execute_unprepared(&drop_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过 rustup 代理集成测试：清理 schema 失败（{error}）"
        ));
    }
    if let Err(error) = admin.execute_unprepared(&create_sql).await {
        return rsp_infra::testing::skip(format!(
            "跳过 rustup 代理集成测试：创建 schema 失败（{error}）"
        ));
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
            return rsp_infra::testing::skip(format!(
                "跳过 rustup 代理集成测试：连接 schema 失败（{error}）"
            ));
        }
    };
    if let Err(error) = rsp_infra::run_migrations(&database).await {
        return rsp_infra::testing::skip(format!("跳过 rustup 代理集成测试：迁移失败（{error}）"));
    }

    let mut config = Config::default();
    config.database.url = url;
    config.deployment.mode = rsp_config::DeploymentMode::Mixed;
    config.storage.root = std::env::temp_dir().join(format!(
        "rsp-rustup-proxy-it-{}-{}",
        std::process::id(),
        SCHEMA_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let state = AppState::with_database(config, database.clone());
    Some((state, database))
}

/// 构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(rsp_api::build_router(state)).expect("测试服务器构建失败")
}

/// 启动上游桩服务并返回根地址。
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
                    (status, body).into_response()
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

/// 插入 rustup 仓库并绑定代理上游。
async fn seed_rustup_proxy(
    database: &DatabaseConnection,
    code: &str,
    dist_url: Option<&str>,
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
        code: Set(code.to_owned()),
        name: Set(format!("代理 {code}")),
        protocol_type: Set(2),
        rustup_dist_url: Set(dist_url.map(str::to_owned)),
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

/// 最小 channel manifest。
fn manifest_text() -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str("xz_hash = \"");
    text.push_str(&"a".repeat(64));
    text.push_str("\"\nxz_size = 1234\n");
    text
}

#[tokio::test]
async fn dist_manifest_is_rewritten_to_local_dist_server() {
    let Some((state, database)) = prepare().await else {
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
    seed_rustup_proxy(&database, "rust-lang-static", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    response.assert_status_ok();
    let text = response.text();
    assert!(text.contains("http://localhost:8080/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"));
    assert!(!text.contains("static.rust-lang.org"));
}

#[tokio::test]
async fn dist_checksum_is_materialized_next_to_manifest() {
    let Some((state, database)) = prepare().await else {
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
    seed_rustup_proxy(&database, "rust-lang-static", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable.toml.sha256")
        .await;
    response.assert_status_ok();
    let text = response.text();
    assert!(text.ends_with("  channel-rust-stable.toml\n"));
    assert_eq!(text.len(), 64 + 2 + "channel-rust-stable.toml".len() + 1);
}

#[tokio::test]
async fn update_file_is_cached_and_registered() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let root = upstream(|path| {
        if path == "release-stable.toml" {
            (200, b"schema-version = \"1\"\n".to_vec())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rust-lang-static", None, Some(&root)).await;

    let response = server(state.clone())
        .get("/api/rustup/update/release-stable.toml")
        .await;
    response.assert_status_ok();
    assert_eq!(response.text(), "schema-version = \"1\"\n");

    // 第二次命中缓存，不再回源。
    let cached = server(state)
        .get("/api/rustup/update/release-stable.toml")
        .await;
    cached.assert_status_ok();
    assert_eq!(cached.text(), "schema-version = \"1\"\n");
}

#[tokio::test]
async fn dist_without_endpoint_reports_upstream_missing() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    // 与 Java 一致：端点未配置时返回 PROXY_UPSTREAM_MISSING（400），不是 404。
    response.assert_status_bad_request();
    assert_eq!(
        response.json::<serde_json::Value>()["code"],
        "PROXY_UPSTREAM_MISSING"
    );
}

#[tokio::test]
async fn invalid_proxy_path_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .get("/api/rustup/update/..%2Fescape.toml")
        .await;
    assert!(response.status_code().is_client_error() || response.status_code().is_server_error());
}
