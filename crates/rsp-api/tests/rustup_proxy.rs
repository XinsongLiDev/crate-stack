//! rustup dist / update 代理集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://rust_rsp:rust_rsp@127.0.0.1:5432/postgres，
//! 可用 RSP_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::sync::Arc;

use axum::routing::get;
use axum::{Router, response::IntoResponse};
use axum_test::TestServer;
use rsp_api::AppState;
use rsp_infra::entity::{
    proxy_cache_entry, proxy_repository, repository, repository_proxy_binding,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use sha2::Digest;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 代理集成测试", "rsp_rustup_proxy_it"),
        |config| {
            config.deployment.mode = rsp_config::DeploymentMode::Mixed;
        },
    )
    .await?;
    Some((env.state, env.database))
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
        protocol_types: Set("2".to_owned()),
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
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let mut server = server(state);
    server.add_header(axum::http::header::HOST, "mirror.example.com");
    let response = server
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    response.assert_status_ok();
    let text = response.text();
    assert!(text.contains("http://mirror.example.com/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"));
    assert!(!text.contains("static.rust-lang.org"));
}

/// 显式配置 `proxy.rustup.client_dist_server` 时优先使用它重写客户端地址。
#[tokio::test]
async fn client_dist_server_overrides_inferred_address() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 代理集成测试", "rsp_rustup_proxy_it"),
        |config| {
            config.deployment.mode = rsp_config::DeploymentMode::Mixed;
            config.proxy.rustup.client_dist_server =
                Some("https://mirror.example.com/rustup".to_owned());
        },
    )
    .await
    else {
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
    seed_rustup_proxy(&env.database, "rustup-official", Some(&root), None).await;

    let response = server(env.state)
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    response.assert_status_ok();
    let text = response.text();
    assert!(text.contains(
        "https://mirror.example.com/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"
    ));
    assert!(!text.contains("static.rust-lang.org"));
}

/// 最小 channel manifest，缺省 `xz_size`（官方 manifest 的真实形态）。
fn manifest_text_without_size(hash: &str) -> String {
    let mut text = String::from("[pkg.rust]\nversion = \"1.79.0\"\ndate = \"2024-06-13\"\n");
    text.push_str("[pkg.rust.target.x86_64-unknown-linux-gnu]\navailable = true\n");
    text.push_str("xz_url = \"https://static.rust-lang.org/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\"\n");
    text.push_str(&format!("xz_hash = \"{hash}\"\n"));
    text
}

#[tokio::test]
async fn dist_file_without_manifest_size_is_downloaded() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let payload = b"rsp-rustup-dist-payload".to_vec();
    let expected_hash = hex::encode(sha2::Sha256::digest(&payload));
    let manifest = manifest_text_without_size(&expected_hash);
    let upstream_body = manifest.clone();
    let upstream_payload = payload.clone();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable.toml" {
            (200, upstream_body.clone().into_bytes())
        } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
            (200, upstream_payload.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let server = server(state);
    // 先回源并缓存 manifest，让完整性索引读到缺省 size 的期望值。
    server
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await
        .assert_status_ok();

    let response = server
        .get("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), payload.as_slice());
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
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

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
    seed_rustup_proxy(&database, "rustup-official", None, Some(&root)).await;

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
    // 端点未配置时返回 PROXY_UPSTREAM_MISSING（400），不是 404。
    response.assert_status_bad_request();
    assert_eq!(response.json::<serde_json::Value>()["code"], "40004");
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

/// 冷启动时本地没有任何 manifest，代理必须回源读官方 `.sha256` 侧车完成摘要校验。
#[tokio::test]
async fn cold_start_dist_file_uses_upstream_checksum_sidecar() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let payload = b"rsp-rustup-cold-start-payload".to_vec();
    let expected_hash = hex::encode(sha2::Sha256::digest(&payload));
    let sidecar = format!("{expected_hash}  rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\n");
    let upstream_payload = payload.clone();
    let root = upstream(move |path| {
        if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz.sha256" {
            (200, sidecar.clone().into_bytes())
        } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
            (200, upstream_payload.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    // 不先取 manifest：索引为空，只能靠侧车拿到期望摘要。
    let response = server(state)
        .get("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), payload.as_slice());
}

/// 上游侧车摘要与实际内容不符时必须拒绝落盘。
#[tokio::test]
async fn cold_start_dist_file_rejects_sidecar_mismatch() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let payload = b"rsp-rustup-cold-start-payload".to_vec();
    let sidecar = format!(
        "{}  rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz\n",
        "b".repeat(64)
    );
    let upstream_payload = payload.clone();
    let root = upstream(move |path| {
        if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz.sha256" {
            (200, sidecar.clone().into_bytes())
        } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
            (200, upstream_payload.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
        .await;
    response.assert_status(axum::http::StatusCode::BAD_GATEWAY);
    assert_eq!(response.json::<serde_json::Value>()["code"], "50201");
}

/// v1 清单（无 `.toml` 后缀）必须按 manifest 命名空间缓存，而不是不可变制品缓存。
#[tokio::test]
async fn v1_manifest_is_cached_as_manifest_namespace() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let body = b"rust-1.16.0-x86_64-unknown-linux-gnu.tar.gz\n".to_vec();
    let upstream_body = body.clone();
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable" {
            (200, upstream_body.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), body.as_slice());

    // namespace 6 是 RustupManifest（带 TTL），4 是 RustupDist（永久缓存）。
    let entry = proxy_cache_entry::Entity::find()
        .filter(proxy_cache_entry::Column::CacheKey.contains("channel-rust-stable"))
        .one(&database)
        .await
        .expect("查询缓存条目失败")
        .expect("v1 清单未写入代理缓存");
    assert_eq!(entry.namespace, 6);
}

/// v1 清单的 `.sha256` 侧车同样按 manifest 命名空间缓存并返回单行校验文本。
#[tokio::test]
async fn v1_manifest_checksum_is_materialized() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let body = b"rust-1.16.0-x86_64-unknown-linux-gnu.tar.gz\n".to_vec();
    let expected_hash = hex::encode(sha2::Sha256::digest(&body));
    let root = upstream(move |path| {
        if path == "dist/channel-rust-stable" {
            (200, body.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable.sha256")
        .await;
    response.assert_status_ok();
    assert_eq!(
        response.text(),
        format!("{expected_hash}  channel-rust-stable\n")
    );
}
