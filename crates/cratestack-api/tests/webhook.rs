//! Webhook 订阅与投递集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖；CRATESTACK_TEST_REQUIRE_DB=1 时数据库不可用会直接失败。

mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use chrono::Utc;
use cratestack_common::time::Clock;
use serde_json::{Value, json};

/// 一次收到的投递请求。
#[derive(Debug, Clone)]
struct Captured {
    headers: HeaderMap,
    body: String,
}

/// 准备独立 schema 的测试环境。
async fn prepare() -> Option<common::TestEnv> {
    common::prepare_with(
        common::EnvOptions::new("跳过 Webhook 集成测试", "cratestack_webhook_it"),
        |config| {
            config.webhook.dispatch_delay_ms = 50;
            config.webhook.max_attempts = 2;
            config.webhook.retry_backoff_ms = 1;
        },
    )
    .await
}

/// 启动一个记录投递请求的桩服务器。
async fn sink(status: u16) -> (String, Arc<Mutex<Vec<Captured>>>) {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::clone(&captured);
    let router = Router::new()
        .route(
            "/hook",
            post(
                move |State(captured): State<Arc<Mutex<Vec<Captured>>>>,
                      headers: HeaderMap,
                      body: String| async move {
                    captured
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(Captured { headers, body });
                    (
                        axum::http::StatusCode::from_u16(status)
                            .unwrap_or(axum::http::StatusCode::OK),
                        "ok",
                    )
                },
            ),
        )
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("桩服务器必须可绑定");
    let address = listener.local_addr().expect("必须取得本地地址");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{address}/hook"), captured)
}

/// 构造一个订阅请求。
fn create_body(url: &str, secret: &str, events: Vec<i32>) -> Value {
    json!({
        "name": "测试订阅",
        "url": url,
        "secret": secret,
        "events": events,
        "description": "集成测试",
        "enabled": true
    })
}

/// 订阅 CRUD 成功路径。
#[tokio::test]
async fn webhook_crud_round_trip() {
    let Some(env) = prepare().await else {
        return;
    };
    let server = common::server(Arc::clone(&env.state));
    let body = create_body("https://example.com/hook", "0123456789abcdef", vec![1, 2]);

    let created: Value = server.post("/api/webhooks").json(&body).await.json();
    assert_eq!(created["code"], "OK");
    let id = created["data"]["id"].as_i64().expect("必须返回 ID");
    assert_eq!(created["data"]["events"], json!([1, 2]));
    assert_eq!(created["data"]["secret"], "********", "密钥必须掩码");

    let listed: Value = server.get("/api/webhooks").await.json();
    assert_eq!(listed["data"]["total"], 1);

    let detail: Value = server.get(&format!("/api/webhooks/{id}")).await.json();
    assert_eq!(detail["data"]["name"], "测试订阅");

    let update = json!({
        "name": "改名后",
        "url": "https://example.com/hook2",
        "events": [3],
        "enabled": false
    });
    let updated: Value = server
        .patch(&format!("/api/webhooks/{id}"))
        .json(&update)
        .await
        .json();
    assert_eq!(updated["data"]["name"], "改名后");
    assert_eq!(updated["data"]["events"], json!([3]));
    assert_eq!(updated["data"]["enabled"], false);

    let deleted: Value = server.delete(&format!("/api/webhooks/{id}")).await.json();
    assert_eq!(deleted["code"], "OK");

    let missing = server.get(&format!("/api/webhooks/{id}")).await;
    assert_eq!(missing.status_code(), 404);
}

/// 订阅校验失败路径。
#[tokio::test]
async fn webhook_rejects_invalid_input() {
    let Some(env) = prepare().await else {
        return;
    };
    let server = common::server(Arc::clone(&env.state));

    let bad_url = create_body("ftp://example.com/hook", "0123456789abcdef", vec![1]);
    let response = server.post("/api/webhooks").json(&bad_url).await;
    assert_eq!(response.status_code(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");

    let bad_secret = create_body("https://example.com/hook", "short", vec![1]);
    let response = server.post("/api/webhooks").json(&bad_secret).await;
    assert_eq!(response.status_code(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");

    let bad_event = create_body("https://example.com/hook", "0123456789abcdef", vec![99]);
    let response = server.post("/api/webhooks").json(&bad_event).await;
    assert_eq!(response.status_code(), 400);
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");

    let ok_body = create_body("https://example.com/hook", "0123456789abcdef", vec![1]);
    let created = server.post("/api/webhooks").json(&ok_body).await;
    assert_eq!(created.status_code(), 200);

    let duplicate = create_body("https://example.com/hook", "0123456789abcdef", vec![1]);
    let response = server.post("/api/webhooks").json(&duplicate).await;
    assert_eq!(response.status_code(), 409);
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
}

/// 投递成功：请求头与 HMAC 签名必须正确。
#[tokio::test]
async fn webhook_delivery_signs_payload() {
    let Some(env) = prepare().await else {
        return;
    };
    let (url, captured) = sink(200).await;
    let server = common::server(Arc::clone(&env.state));
    let secret = "0123456789abcdef";
    let body = create_body(&url, secret, vec![1]);
    let created: Value = server.post("/api/webhooks").json(&body).await.json();
    assert_eq!(created["code"], "OK");

    let service = cratestack_platform::WebhookService::new(env.database.clone());
    let event = cratestack_platform::WebhookEvent::new(
        cratestack_platform::WebhookEventType::CratePublished,
        "hosted:demo:1.0.0",
        json!({ "crate": "demo", "version": "1.0.0" }),
    )
    .expect("事件必须可构造");
    assert_eq!(service.enqueue(event).await, 1, "应入队一条投递记录");
    assert_eq!(service.dispatch_pending().await.expect("投递必须成功"), 1);

    let requests = captured
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(requests.len(), 1, "桩服务器应收到一次投递");
    let request = &requests[0];
    assert_eq!(
        request
            .headers
            .get("x-cratestack-event")
            .expect("缺少事件头"),
        "crate.published"
    );
    let timestamp = request
        .headers
        .get("x-cratestack-timestamp")
        .expect("缺少时间戳头")
        .to_str()
        .expect("时间戳必须是可见字符");
    let signature = request
        .headers
        .get("x-cratestack-signature")
        .expect("缺少签名头")
        .to_str()
        .expect("签名必须是可见字符");
    let expected =
        cratestack_platform::webhook::sign::signature_header(secret, timestamp, &request.body)
            .expect("签名应成功");
    assert_eq!(
        signature, expected,
        "签名必须是 HMAC-SHA256(timestamp.body)"
    );
    assert!(signature.starts_with("sha256="));

    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(deliveries["data"]["total"], 1);
    assert_eq!(
        deliveries["data"]["items"][0]["status"], 3,
        "状态应为投递成功"
    );
    assert_eq!(deliveries["data"]["items"][0]["attempts"], 1);
}

/// 投递失败：非 2xx 触发重试，超过上限后置失败。
#[tokio::test]
async fn webhook_delivery_retries_then_fails() {
    let Some(env) = prepare().await else {
        return;
    };
    let (url, captured) = sink(500).await;
    let server = common::server(Arc::clone(&env.state));
    let body = create_body(&url, "0123456789abcdef", vec![1, 2]);
    let created: Value = server.post("/api/webhooks").json(&body).await.json();
    assert_eq!(created["code"], "OK");

    let now = Arc::new(Mutex::new(Utc::now()));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || now.lock().expect("测试时钟锁不可用").to_owned()
    });
    let service = cratestack_platform::WebhookService::new(env.database.clone())
        .with_dispatch_policy(10_000, 2, 1)
        .with_clock(clock);
    let event = cratestack_platform::WebhookEvent::new(
        cratestack_platform::WebhookEventType::CrateYanked,
        "hosted:demo:1.0.0",
        json!({ "crate": "demo", "version": "1.0.0", "yanked": true }),
    )
    .expect("事件必须可构造");
    assert_eq!(service.enqueue(event).await, 1);

    // dispatch_pending 返回「成功条数」，上游 500 时本轮成功数为 0，状态由记录本身体现。
    assert_eq!(service.dispatch_pending().await.expect("首次投递应完成"), 0);
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(
        deliveries["data"]["items"][0]["status"], 1,
        "首次失败后应回到待投递"
    );
    assert_eq!(deliveries["data"]["items"][0]["attempts"], 1);

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::milliseconds(2);
    assert_eq!(service.dispatch_pending().await.expect("二次投递应完成"), 0);
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(
        deliveries["data"]["items"][0]["status"], 4,
        "超过上限应置失败"
    );
    assert_eq!(deliveries["data"]["items"][0]["attempts"], 2);
    assert_eq!(deliveries["data"]["items"][0]["responseStatus"], 500);

    let requests = captured
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len();
    assert_eq!(requests, 2, "应实际发起两次投递");
}

/// 订阅停用后失败的投递在重新启用时恢复为待投递。
#[tokio::test]
async fn webhook_reenable_requeues_disabled_deliveries() {
    let Some(env) = prepare().await else {
        return;
    };
    let (url, captured) = sink(200).await;
    let server = common::server(Arc::clone(&env.state));
    let body = create_body(&url, "0123456789abcdef", vec![1]);
    let created: Value = server.post("/api/webhooks").json(&body).await.json();
    assert_eq!(created["code"], "OK");

    let service = cratestack_platform::WebhookService::new(env.database.clone());
    let event = cratestack_platform::WebhookEvent::new(
        cratestack_platform::WebhookEventType::CratePublished,
        "hosted:demo:1.0.0",
        json!({ "crate": "demo", "version": "1.0.0" }),
    )
    .expect("事件必须可构造");
    assert_eq!(service.enqueue(event).await, 1);

    let disabled = json!({
        "name": "测试订阅",
        "url": url,
        "events": [1],
        "enabled": false
    });
    let updated: Value = server.patch("/api/webhooks/1").json(&disabled).await.json();
    assert_eq!(updated["code"], "OK");
    assert_eq!(service.dispatch_pending().await.expect("停用分支应完成"), 0);
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(deliveries["data"]["items"][0]["status"], 4);
    assert_eq!(deliveries["data"]["items"][0]["lastError"], "订阅已停用");

    let enabled = json!({
        "name": "测试订阅",
        "url": url,
        "events": [1],
        "enabled": true
    });
    let updated: Value = server.patch("/api/webhooks/1").json(&enabled).await.json();
    assert_eq!(updated["code"], "OK");
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(deliveries["data"]["items"][0]["status"], 1);
    assert_eq!(deliveries["data"]["items"][0]["attempts"], 0);
    assert!(deliveries["data"]["items"][0]["lastError"].is_null());

    assert_eq!(
        service.dispatch_pending().await.expect("重新启用后应投递"),
        1
    );
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(deliveries["data"]["items"][0]["status"], 3);
    assert_eq!(
        captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
}

/// 过期清理只删除终态记录，保留待投递记录。
#[tokio::test]
async fn webhook_cleanup_expired_deliveries_keeps_pending() {
    let Some(env) = prepare().await else {
        return;
    };
    let (url, _captured) = sink(200).await;
    let server = common::server(Arc::clone(&env.state));
    let body = create_body(&url, "0123456789abcdef", vec![1]);
    let created: Value = server.post("/api/webhooks").json(&body).await.json();
    assert_eq!(created["code"], "OK");

    let now = Arc::new(Mutex::new(Utc::now()));
    let clock = Clock::new({
        let now = Arc::clone(&now);
        move || now.lock().expect("测试时钟锁不可用").to_owned()
    });
    let service = cratestack_platform::WebhookService::new(env.database.clone()).with_clock(clock);
    let event = cratestack_platform::WebhookEvent::new(
        cratestack_platform::WebhookEventType::CratePublished,
        "hosted:demo:1.0.0",
        json!({ "crate": "demo", "version": "1.0.0" }),
    )
    .expect("事件必须可构造");
    assert_eq!(service.enqueue(event).await, 1);
    assert_eq!(service.dispatch_pending().await.expect("首次投递应成功"), 1);

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::milliseconds(1);
    let pending = cratestack_platform::WebhookEvent::new(
        cratestack_platform::WebhookEventType::CratePublished,
        "hosted:demo:2.0.0",
        json!({ "crate": "demo", "version": "2.0.0" }),
    )
    .expect("事件必须可构造");
    assert_eq!(service.enqueue(pending).await, 1);

    *now.lock().expect("测试时钟锁不可用") += chrono::Duration::milliseconds(1_000);
    assert_eq!(
        service
            .cleanup_expired_deliveries(500)
            .await
            .expect("清理应成功"),
        1
    );
    let deliveries: Value = server.get("/api/webhooks/1/deliveries").await.json();
    assert_eq!(deliveries["data"]["total"], 1);
    assert_eq!(deliveries["data"]["items"][0]["status"], 1);
    assert_eq!(
        service
            .cleanup_expired_deliveries(0)
            .await
            .expect("0 表示不清理"),
        0
    );
}
