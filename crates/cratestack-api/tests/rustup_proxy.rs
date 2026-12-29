//! rustup dist / update 代理集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::routing::get;
use axum::{Router, response::IntoResponse};
use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::{
    artifact, proxy_cache_entry, proxy_repository, repository, repository_proxy_binding,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use sha2::Digest;

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection, PathBuf)> {
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 代理集成测试", "cratestack_rustup_proxy_it"),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
        },
    )
    .await?;
    Some((env.state, env.database, env.root))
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

/// 回源缓存并重写的 manifest 必须像 dist/update 普通文件一样登记为代理缓存制品。
#[tokio::test]
async fn dist_manifest_is_cached_and_registered_as_artifact() {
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
    seed_rustup_proxy(&database, "rustup-official", Some(&root), None).await;

    let response = server(state)
        .get("/api/rustup/dist/channel-rust-stable.toml")
        .await;
    response.assert_status_ok();

    let storage_path = "rustup/dist-cache/dist/channel-rust-stable.toml";
    let entry = proxy_cache_entry::Entity::find()
        .filter(proxy_cache_entry::Column::StoragePath.eq(storage_path))
        .one(&database)
        .await
        .expect("查询代理缓存失败");
    assert!(entry.is_some(), "manifest 应写入代理缓存元数据");
    let artifact_row = artifact::Entity::find()
        .filter(artifact::Column::StoragePath.eq(storage_path))
        .one(&database)
        .await
        .expect("查询制品失败");
    let artifact_row = artifact_row.expect("manifest 应登记为代理缓存制品");
    assert_eq!(artifact_row.kind, 2);
    assert_eq!(artifact_row.source, 3);
    assert_eq!(artifact_row.file_name, "channel-rust-stable.toml");
}

/// 显式配置 `proxy.rustup.client_dist_server` 时优先使用它重写客户端地址。
#[tokio::test]
async fn client_dist_server_overrides_inferred_address() {
    let Some(env) = common::prepare_with(
        common::EnvOptions::new("跳过 rustup 代理集成测试", "cratestack_rustup_proxy_it"),
        |config| {
            config.deployment.mode = cratestack_config::DeploymentMode::Mixed;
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
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let payload = b"cratestack-rustup-dist-payload".to_vec();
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
    let Some((state, database, _root)) = prepare().await else {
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
    let Some((state, _database, _root)) = prepare().await else {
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
    let Some((state, _database, _root)) = prepare().await else {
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
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let payload = b"cratestack-rustup-cold-start-payload".to_vec();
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

    // 完全冷启动（没有 manifest / 快照行）也应把文件落到规范缓存路径，并登记到代理缓存与制品表，保证本地可见。
    let storage_path =
        "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";
    let cache_entry = proxy_cache_entry::Entity::find()
        .filter(proxy_cache_entry::Column::StoragePath.eq(storage_path))
        .one(&database)
        .await
        .expect("查询代理缓存失败");
    assert!(cache_entry.is_some(), "冷启动下载后应有代理缓存条目");
    let artifact_row = artifact::Entity::find()
        .filter(artifact::Column::StoragePath.eq(storage_path))
        .one(&database)
        .await
        .expect("查询制品失败");
    assert!(artifact_row.is_some(), "冷启动下载后应有可检索的制品记录");
}

/// 上游侧车摘要与实际内容不符时必须拒绝落盘。
#[tokio::test]
async fn cold_start_dist_file_rejects_sidecar_mismatch() {
    let Some((state, database, _root)) = prepare().await else {
        return;
    };
    let payload = b"cratestack-rustup-cold-start-payload".to_vec();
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

/// 本地已有目标文件且没有任何 manifest 时，不得再为空索引回源 .sha256 侧车。
///
/// 修复前 dist() 在查本地缓存前总会先探测侧车；冷启动或离线时这次探测要等满
/// connectTimeout，还会被上游 5xx 拖慢纯本地命中。
#[tokio::test]
async fn cached_dist_file_without_manifest_skips_checksum_sidecar() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload = b"cratestack-rustup-cached-cold-start-payload".to_vec();
    let sidecar_requests = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&sidecar_requests);
    let root_url = upstream(move |path| {
        if path.ends_with(".sha256") {
            counter.fetch_add(1, Ordering::SeqCst);
            (500, Vec::new())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root_url), None).await;

    let relative = "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz";
    let absolute = root.join(relative);
    std::fs::create_dir_all(absolute.parent().expect("缓存文件缺少父目录"))
        .expect("创建缓存目录失败");
    std::fs::write(&absolute, &payload).expect("写入本地缓存失败");

    let response = server(state)
        .get("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), payload.as_slice());
    assert_eq!(sidecar_requests.load(Ordering::SeqCst), 0);
}

/// 目标文件未缓存但本地已有 .sha256 侧车时，优先使用本地侧车而不是回源。
#[tokio::test]
async fn cold_start_dist_file_prefers_local_checksum_sidecar() {
    let Some((state, database, root)) = prepare().await else {
        return;
    };
    let payload = b"cratestack-rustup-local-sidecar-payload".to_vec();
    let expected_hash = hex::encode(sha2::Sha256::digest(&payload));
    let sidecar_requests = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&sidecar_requests);
    let upstream_payload = payload.clone();
    let root_url = upstream(move |path| {
        if path.ends_with(".sha256") {
            counter.fetch_add(1, Ordering::SeqCst);
            (500, Vec::new())
        } else if path == "dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz" {
            (200, upstream_payload.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    seed_rustup_proxy(&database, "rustup-official", Some(&root_url), None).await;

    let sidecar_relative =
        "rustup/dist-cache/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz.sha256";
    let sidecar_absolute = root.join(sidecar_relative);
    std::fs::create_dir_all(sidecar_absolute.parent().expect("侧车缺少父目录"))
        .expect("创建侧车目录失败");
    std::fs::write(
        &sidecar_absolute,
        format!("{expected_hash}  rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz"),
    )
    .expect("写入本地侧车失败");

    let response = server(state)
        .get("/api/rustup/dist/2024-06-13/rustc-1.79.0-x86_64-unknown-linux-gnu.tar.xz")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().as_ref(), payload.as_slice());
    assert_eq!(sidecar_requests.load(Ordering::SeqCst), 0);
}
