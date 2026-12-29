//! Cargo 代理索引与代理 crate 下载集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::io::Write;
use std::sync::Arc;

use axum::routing::get;
use axum::{Router, response::IntoResponse};
use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use cratestack_infra::entity::{
    crate_version, proxy_repository, repository, repository_proxy_binding,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::Value;

/// 准备独立 schema 的数据库连接并执行迁移。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    prepare_with(|_| {}).await
}

/// 按需调整配置后准备集成测试环境。
async fn prepare_with<F>(adjust: F) -> Option<(Arc<AppState>, DatabaseConnection)>
where
    F: FnOnce(&mut Config),
{
    let env = common::prepare_with(
        common::EnvOptions::new("跳过 Cargo 代理集成测试", "cratestack_cargo_proxy_it"),
        adjust,
    )
    .await?;
    Some((env.state, env.database))
}

/// 等待后台代理登记任务写入 crate_version 行。
async fn wait_for_registered_version(
    database: &DatabaseConnection,
    registry: &str,
    crate_name: &str,
    crate_version_text: &str,
) {
    for _ in 0..200 {
        if crate_version::Entity::find()
            .filter(crate_version::Column::RegistryCode.eq(registry))
            .filter(crate_version::Column::CrateName.eq(crate_name))
            .filter(crate_version::Column::CrateVersion.eq(crate_version_text))
            .one(database)
            .await
            .expect("查询后台登记版本失败")
            .is_some()
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("后台代理登记超时: {registry}/{crate_name}@{crate_version_text}");
}

/// 等待检索接口观察到后台登记结果，验证后台缓存失效回调已生效。
async fn wait_for_search_total(server: &TestServer, path: &str) {
    for _ in 0..200 {
        let response = server.get(path).await;
        response.assert_status_ok();
        let body: Value = response.json();
        if body["meta"]["total"] == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("后台登记后检索缓存未失效: {path}");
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

/// 插入本地仓库并返回 ID。
async fn seed_repository(database: &DatabaseConnection, code: &str) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("仓库 {code}")),
        kind: Set(1),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(database)
    .await
    .expect("插入仓库失败")
    .id
}

/// 插入代理仓库与绑定并返回代理 ID。
async fn seed_proxy(
    database: &DatabaseConnection,
    repository_id: i64,
    code: &str,
    index_url: Option<&str>,
    crates_url: Option<&str>,
) -> i64 {
    seed_proxy_at(database, repository_id, code, index_url, crates_url, 10).await
}

/// 按指定绑定优先级插入代理仓库与绑定并返回代理 ID。
async fn seed_proxy_at(
    database: &DatabaseConnection,
    repository_id: i64,
    code: &str,
    index_url: Option<&str>,
    crates_url: Option<&str>,
    priority: i32,
) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let proxy_id = proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("代理 {code}")),
        protocol_types: Set("1".to_owned()),
        cargo_index_url: Set(index_url.map(str::to_owned)),
        cargo_crates_url: Set(crates_url.map(str::to_owned)),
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
        priority: Set(priority),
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

/// 构造最小可用 crate 包（tar.gz）。
fn crate_archive(name: &str, version: &str) -> Vec<u8> {
    let manifest = format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n");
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
            .expect("写入 tar 条目失败");
        builder.finish().expect("结束 tar 失败");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("压缩 crate 失败");
    encoder.finish().expect("结束压缩失败")
}

#[tokio::test]
async fn proxy_index_returns_upstream_lines() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let line = "{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{},\"yanked\":false}\n";
    let body = line.to_owned();
    let root = upstream(move |path| {
        if path == "de/mo/demo" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    seed_proxy(&database, repository_id, "mirror", Some(&root), None).await;

    let response = server(state.clone())
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    response.assert_status_ok();
    assert_eq!(response.text(), line);

    // 本地无版本时，sparse index 合并上游内容。
    let merged = server(state).get("/api/cargo/hosted/de/mo/demo").await;
    merged.assert_status_ok();
    assert!(merged.text().contains("\"vers\":\"1.0.0\""));
}

#[tokio::test]
async fn proxy_index_reports_upstream_missing() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let root = upstream(|_path| (404, Vec::new())).await;
    let repository_id = seed_repository(&database, "hosted").await;
    seed_proxy(&database, repository_id, "mirror", Some(&root), None).await;

    let response = server(state)
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["errors"][0]["detail"], "上游文件不存在");
}

#[tokio::test]
async fn proxy_download_caches_crate_and_registers_version() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let archive = crate_archive("demo", "1.0.0");
    let served = archive.clone();
    let root = upstream(move |path| {
        // crate 下载根是 API 形式（.../api/v1/crates），相对路径再追加 {crate}/{version}/download。
        if path == "api/v1/crates/demo/1.0.0/download" {
            (200, served.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    let crates_url = format!("{root}/api/v1/crates");
    seed_proxy(&database, repository_id, "mirror", None, Some(&crates_url)).await;

    // 先预热本地检索与代理检索缓存，确认后台登记成功后会主动失效。
    let warmed = server(state.clone())
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=demo")
        .await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["meta"]["total"], 0);
    let warmed = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates?q=demo")
        .await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["meta"]["total"], 0);

    let response = server(state.clone())
        .get("/api/cargo/hosted/proxy-api/v1/crates/demo/1.0.0/download")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().to_vec(), archive);
    assert_eq!(
        response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("public, max-age=31536000, immutable")
    );

    // 回源响应不等待登记；后台任务完成后普通下载路径与代理检索都能看到。
    wait_for_registered_version(&database, "hosted", "demo", "1.0.0").await;
    wait_for_search_total(
        &server(state.clone()),
        "/api/cargo/hosted/proxy-api/api/v1/crates?q=demo",
    )
    .await;
    let download = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates/demo/1.0.0/download")
        .await;
    download.assert_status_ok();
    assert_eq!(download.as_bytes().to_vec(), archive);

    let local_search = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates?q=demo")
        .await;
    local_search.assert_status_ok();
    let body: Value = local_search.json();
    assert_eq!(body["meta"]["total"], 1);

    let search = server(state)
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=demo")
        .await;
    search.assert_status_ok();
    let body: Value = search.json();
    assert_eq!(body["crates"][0]["name"], "demo");
    assert_eq!(body["meta"]["total"], 1);
}

#[tokio::test]
async fn merged_download_fallback_registers_and_invalidates_caches() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let archive = crate_archive("demo", "1.0.0");
    let served = archive.clone();
    let root = upstream(move |path| {
        if path == "api/v1/crates/demo/1.0.0/download" {
            (200, served.clone())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    let crates_url = format!("{root}/api/v1/crates");
    seed_proxy(&database, repository_id, "mirror", None, Some(&crates_url)).await;

    // 预热本地检索与代理检索缓存，确认走普通下载回源时也会在后台登记后失效。
    let warmed = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates?q=demo")
        .await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["meta"]["total"], 0);
    let warmed = server(state.clone())
        .get("/api/cargo/hosted/proxy-api/api/v1/crates?q=demo")
        .await;
    warmed.assert_status_ok();
    let body: Value = warmed.json();
    assert_eq!(body["meta"]["total"], 0);

    let response = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates/demo/1.0.0/download")
        .await;
    response.assert_status_ok();
    assert_eq!(response.as_bytes().to_vec(), archive);

    wait_for_registered_version(&database, "hosted", "demo", "1.0.0").await;
    wait_for_search_total(
        &server(state.clone()),
        "/api/cargo/hosted/proxy-api/api/v1/crates?q=demo",
    )
    .await;

    let local_search = server(state.clone())
        .get("/api/cargo/hosted/api/v1/crates?q=demo")
        .await;
    local_search.assert_status_ok();
    let body: Value = local_search.json();
    assert_eq!(body["meta"]["total"], 1);

    let download = server(state)
        .get("/api/cargo/hosted/api/v1/crates/demo/1.0.0/download")
        .await;
    download.assert_status_ok();
    assert_eq!(download.as_bytes().to_vec(), archive);
}

#[tokio::test]
async fn proxy_download_requires_upstream_endpoint() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .get("/api/cargo/hosted/proxy-api/v1/crates/demo/1.0.0/download")
        .await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["errors"][0]["detail"], "crate 版本不存在");
}

#[tokio::test]
async fn proxy_merge_can_be_disabled_by_config() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.merge.proxy_index_enabled = false;
    })
    .await
    else {
        return;
    };
    let line = "{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{},\"yanked\":false}\n";
    let body = line.to_owned();
    let root = upstream(move |path| {
        if path == "de/mo/demo" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    seed_proxy(&database, repository_id, "mirror", Some(&root), None).await;

    // 关闭 `cargo.merge.proxy-index-enabled` 后，sparse index 不再合并上游内容。
    let merged = server(state.clone())
        .get("/api/cargo/hosted/de/mo/demo")
        .await;
    merged.assert_status_not_found();

    // 代理通道本身仍然可用，只是宿主入口不再自动回源。
    let direct = server(state)
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    direct.assert_status_ok();
    assert_eq!(direct.text(), line);
}

#[tokio::test]
async fn release_age_filter_drops_too_new_upstream_versions() {
    let Some((state, database)) = prepare_with(|config| {
        config.cargo.governance.release_age_enabled = true;
        config.cargo.governance.release_age_min_minutes = 1440;
        config.cargo.governance.release_age_exempt_crates = vec!["pinned".to_owned()];
    })
    .await
    else {
        return;
    };
    let old_time = (cratestack_common::time::now()
        - chrono::TimeDelta::try_days(3).expect("构造三天"))
    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let fresh_time =
        cratestack_common::time::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let demo_body = [
        format!(
            "{{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{{}},\"yanked\":false,\"pubtime\":\"{old_time}\"}}"
        ),
        format!(
            "{{\"name\":\"demo\",\"vers\":\"2.0.0\",\"deps\":[],\"cksum\":\"bb\",\"features\":{{}},\"yanked\":false,\"pubtime\":\"{fresh_time}\"}}"
        ),
    ]
    .join("\n")
        + "\n";
    let pinned_body = format!(
        "{{\"name\":\"pinned\",\"vers\":\"3.0.0\",\"deps\":[],\"cksum\":\"cc\",\"features\":{{}},\"yanked\":false,\"pubtime\":\"{fresh_time}\"}}\n"
    );
    let root = upstream(move |path| match path.as_str() {
        "de/mo/demo" => (200, demo_body.clone().into_bytes()),
        "pi/nn/pinned" => (200, pinned_body.clone().into_bytes()),
        _ => (404, Vec::new()),
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    seed_proxy(&database, repository_id, "mirror", Some(&root), None).await;

    // 三天前的版本满足最小年龄，刚发布的 2.0.0 被过滤。
    let merged = server(state.clone())
        .get("/api/cargo/hosted/de/mo/demo")
        .await;
    merged.assert_status_ok();
    let text = merged.text();
    assert!(text.contains("\"vers\":\"1.0.0\""));
    assert!(!text.contains("\"vers\":\"2.0.0\""));

    // 豁免 crate 即使刚发布也放行。
    let exempt = server(state).get("/api/cargo/hosted/pi/nn/pinned").await;
    exempt.assert_status_ok();
    assert!(exempt.text().contains("\"vers\":\"3.0.0\""));
}

#[tokio::test]
async fn proxy_index_switches_endpoint_on_server_error_before_retrying() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let not_found_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&not_found_calls);
    let failing = upstream(move |path| {
        // 环境探测也会访问代理端点的 config.json（HEAD），这里只统计索引请求。
        if path.starts_with("de/mo/") {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        (500, Vec::new())
    })
    .await;
    let line = "{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{},\"yanked\":false}\n";
    let body = line.to_owned();
    let working = upstream(move |path| {
        if path == "de/mo/demo" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    // 第一个端点 retry_count = 1，即 2 次尝试；第二个端点优先级更低（数字更大）。
    let first_id = seed_proxy_at(&database, repository_id, "first", Some(&failing), None, 1).await;
    let _second_id =
        seed_proxy_at(&database, repository_id, "second", Some(&working), None, 2).await;
    // 第一个端点 retry_count = 1 且退避为 0，便于测试快速执行。
    proxy_repository::Entity::update_many()
        .col_expr(
            proxy_repository::Column::RetryCount,
            sea_orm::sea_query::Expr::value(1),
        )
        .col_expr(
            proxy_repository::Column::RetryBackoffMs,
            sea_orm::sea_query::Expr::value(0),
        )
        .filter(proxy_repository::Column::Id.eq(first_id))
        .exec(&database)
        .await
        .expect("更新首个端点重试配置失败");
    proxy_repository::Entity::update_many()
        .col_expr(
            proxy_repository::Column::RetryBackoffMs,
            sea_orm::sea_query::Expr::value(0),
        )
        .filter(proxy_repository::Column::Id.eq(_second_id))
        .exec(&database)
        .await
        .expect("更新第二个端点退避配置失败");

    let response = server(state)
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    response.assert_status_ok();
    assert_eq!(response.text(), line);
    assert_eq!(
        not_found_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "500 应立即切换到下一个端点，同一轮内不重复请求第一个端点"
    );
}

#[tokio::test]
async fn proxy_index_fails_over_immediately_on_not_found() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let not_found_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&not_found_calls);
    let missing = upstream(move |path| {
        // 环境探测也会访问代理端点的 config.json（HEAD），这里只统计索引请求。
        if path.starts_with("de/mo/") {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        (404, Vec::new())
    })
    .await;
    let line = "{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{},\"yanked\":false}\n";
    let body = line.to_owned();
    let working = upstream(move |path| {
        if path == "de/mo/demo" {
            (200, body.clone().into_bytes())
        } else {
            (404, Vec::new())
        }
    })
    .await;
    let repository_id = seed_repository(&database, "hosted").await;
    let first_id = seed_proxy_at(&database, repository_id, "first", Some(&missing), None, 1).await;
    let second_id =
        seed_proxy_at(&database, repository_id, "second", Some(&working), None, 2).await;
    for id in [first_id, second_id] {
        proxy_repository::Entity::update_many()
            .col_expr(
                proxy_repository::Column::RetryCount,
                sea_orm::sea_query::Expr::value(5),
            )
            .col_expr(
                proxy_repository::Column::RetryBackoffMs,
                sea_orm::sea_query::Expr::value(0),
            )
            .filter(proxy_repository::Column::Id.eq(id))
            .exec(&database)
            .await
            .expect("更新端点重试配置失败");
    }

    let response = server(state)
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    response.assert_status_ok();
    assert_eq!(response.text(), line);
    assert_eq!(
        not_found_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "404 不应在同一个端点内重复尝试"
    );
}

#[tokio::test]
async fn proxy_index_opens_circuit_and_skips_failed_endpoint() {
    let Some((state, database)) = prepare_with(|config| {
        config.proxy.health.enabled = true;
        config.proxy.health.failure_threshold = 1;
        config.proxy.health.cooldown_ms = 60_000;
    })
    .await
    else {
        return;
    };
    let failing_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = Arc::clone(&failing_calls);
    let failing = upstream(move |path| {
        // 环境探测也会访问代理端点的 config.json（HEAD），这里只统计索引请求。
        if path.starts_with("de/mo/") {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        (500, Vec::new())
    })
    .await;
    let line = "{\"name\":\"demo\",\"vers\":\"1.0.0\",\"deps\":[],\"cksum\":\"aa\",\"features\":{},\"yanked\":false}\n";
    let working = upstream(move |_path| (200, line.as_bytes().to_vec())).await;
    let repository_id = seed_repository(&database, "hosted").await;
    let first_id = seed_proxy_at(&database, repository_id, "first", Some(&failing), None, 1).await;
    let second_id =
        seed_proxy_at(&database, repository_id, "second", Some(&working), None, 2).await;
    for id in [first_id, second_id] {
        proxy_repository::Entity::update_many()
            .col_expr(
                proxy_repository::Column::RetryCount,
                sea_orm::sea_query::Expr::value(0),
            )
            .col_expr(
                proxy_repository::Column::RetryBackoffMs,
                sea_orm::sea_query::Expr::value(0),
            )
            .filter(proxy_repository::Column::Id.eq(id))
            .exec(&database)
            .await
            .expect("更新端点重试配置失败");
    }

    let first = server(Arc::clone(&state))
        .get("/api/cargo/hosted/proxy/de/mo/demo")
        .await;
    first.assert_status_ok();
    assert_eq!(first.text(), line);
    assert_eq!(
        failing_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "首个端点失败一次后触发熔断"
    );

    // 第二个索引路径：熔断中的首端点应被跳过，不再收到请求。
    let second = server(Arc::clone(&state))
        .get("/api/cargo/hosted/proxy/de/mo/demo2")
        .await;
    second.assert_status_ok();
    assert_eq!(second.text(), line);
    assert_eq!(
        failing_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "熔断期内首个端点不再被尝试"
    );
}
