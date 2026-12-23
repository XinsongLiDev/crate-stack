//! 仓库域集成测试。
//!
//! 需要本地 PostgreSQL：默认 postgres://cratestack:cratestack@127.0.0.1:5432/postgres，
//! 可用 CRATESTACK_TEST_DATABASE_URL 覆盖。每个测试在独立 schema 中执行全部迁移，
//! 数据库不可用时测试直接跳过并打印提示。

mod common;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_infra::entity::proxy_repository;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde_json::{Value, json};

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过仓库域集成测试",
        "cratestack_it",
    ))
    .await?;
    Some((env.state, env.database))
}

/// 插入一个代理仓库并返回 ID。
async fn seed_proxy(database: &DatabaseConnection, code: &str, protocol_type: i32) -> i64 {
    let now = cratestack_common::time::now().fixed_offset();
    let active = proxy_repository::ActiveModel {
        code: Set(code.to_owned()),
        name: Set(format!("代理 {code}")),
        protocol_types: Set(protocol_type.to_string()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(database).await.expect("插入代理仓库失败").id
}

#[tokio::test]
async fn list_returns_empty_page() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/repositories?page=1&size=20").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["code"], "OK");
    assert_eq!(body["data"]["page"], 1);
    assert_eq!(body["data"]["size"], 20);
    assert_eq!(body["data"]["total"], 0);
    assert_eq!(body["data"]["hasNext"], false);
}

#[tokio::test]
async fn create_repository_returns_view() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories")
        .json(&json!({
            "code": "  Hosted ",
            "name": " 本地仓库 ",
            "kind": 1,
            "description": "  说明  ",
            "enabled": true
        }))
        .await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["data"]["code"], "hosted");
    assert_eq!(body["data"]["name"], "本地仓库");
    assert_eq!(body["data"]["description"], "说明");
    assert_eq!(body["data"]["kind"], 1);
}

#[tokio::test]
async fn create_duplicate_code_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let payload = json!({
        "code": "hosted",
        "name": "本地仓库",
        "kind": 1,
        "enabled": true
    });
    server
        .post("/api/repositories")
        .json(&payload)
        .await
        .assert_status_ok();
    let response = server.post("/api/repositories").json(&payload).await;
    // REPOSITORY_CODE_EXISTS 为 409。
    response.assert_status_conflict();
    let body: Value = response.json();
    assert_eq!(body["code"], "40901");
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn create_with_invalid_code_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories")
        .json(&json!({
            "code": "bad code",
            "name": "非法编码",
            "kind": 1,
            "enabled": true
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}

#[tokio::test]
async fn update_kind_is_immutable() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let created: Value = server
        .post("/api/repositories")
        .json(&json!({
            "code": "custom",
            "name": "自定义仓库",
            "kind": 1,
            "enabled": true
        }))
        .await
        .json();
    let id = created["data"]["id"].as_i64().expect("缺少 id");

    let response = server
        .put(&format!("/api/repositories/{id}/config"))
        .json(&json!({
            "code": "custom",
            "name": "自定义仓库",
            "kind": 2,
            "enabled": true
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40002");
}

#[tokio::test]
async fn delete_default_repository_is_denied() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let server = server(state);
    let created: Value = server
        .post("/api/repositories")
        .json(&json!({
            "code": "rustup",
            "name": "rustup 仓库",
            "kind": 2,
            "enabled": true
        }))
        .await
        .json();
    let id = created["data"]["id"].as_i64().expect("缺少 id");

    let response = server
        .delete(&format!("/api/repositories/{id}/config"))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40002");
}

#[tokio::test]
async fn unknown_repository_returns_not_found() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state).get("/api/repositories/999999/config").await;
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
    assert_eq!(body["message"], "本地仓库不存在");
}

#[tokio::test]
async fn config_lists_members_and_available_proxies() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let proxy_id = seed_proxy(&database, "crates-io", 1).await;
    let other_id = seed_proxy(&database, "rustup-cn", 2).await;
    let server = server(state);

    let created: Value = server
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": proxy_id, "enabled": true }
            ]
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK");
    let members = created["data"]["proxyMembers"]
        .as_array()
        .expect("缺少 proxyMembers");
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["failoverPolicy"], "FIRST_SUCCESS");
    assert_eq!(members[0]["proxyRepository"]["code"], "crates-io");
    // 优先级由数组顺序决定，请求体不接受 priority。
    assert_eq!(members[0]["priority"], 0);

    let available = created["data"]["availableProxyRepositories"]
        .as_array()
        .expect("缺少 availableProxyRepositories");
    assert!(available.is_empty(), "同协议代理已被绑定");

    let id = created["data"]["repository"]["id"]
        .as_i64()
        .expect("缺少 id");
    let updated: Value = server
        .put(&format!("/api/repositories/{id}/config"))
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": []
        }))
        .await
        .json();
    let available = updated["data"]["availableProxyRepositories"]
        .as_array()
        .expect("缺少 availableProxyRepositories");
    assert_eq!(available.len(), 1);
    assert_eq!(available[0]["id"], proxy_id);
    assert_ne!(available[0]["id"], other_id);
}

#[tokio::test]
async fn proxy_member_protocol_mismatch_is_rejected() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let rustup_proxy = seed_proxy(&database, "rustup-cn", 2).await;
    let response = server(state)
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": rustup_proxy, "enabled": true }
            ]
        }))
        .await;
    response.assert_status_bad_request();
    let body: Value = response.json();
    assert_eq!(body["code"], "40003");
}

#[tokio::test]
async fn missing_proxy_member_is_rejected() {
    let Some((state, _database)) = prepare().await else {
        return;
    };
    let response = server(state)
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "mirror",
            "name": "镜像仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": 424242, "enabled": true }
            ]
        }))
        .await;
    // PROXY_REPOSITORY_NOT_FOUND 为 404。
    response.assert_status_not_found();
    let body: Value = response.json();
    assert_eq!(body["code"], "40402");
}

#[tokio::test]
async fn member_priority_field_is_rejected() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let proxy_id = seed_proxy(&database, "crates-io", 1).await;
    let response = server(state)
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "with-priority",
            "name": "带 priority 的仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": proxy_id, "priority": 3, "enabled": true }
            ]
        }))
        .await;
    // 优先级只由数组顺序决定，请求体携带 priority 会被当作未知字段拒绝。
    response.assert_status_unprocessable_entity();
}

#[tokio::test]
async fn member_priority_follows_submitted_order() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let first = seed_proxy(&database, "crates-io", 1).await;
    let second = seed_proxy(&database, "rsproxy", 1).await;
    let third = seed_proxy(&database, "tuna", 1).await;
    let server = server(state);

    // 优先级只由数组顺序决定，并显式验证顺序就是拖动后的顺序。
    let created: Value = server
        .post("/api/repositories/configs")
        .json(&json!({
            "code": "ordered",
            "name": "顺序仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": third, "enabled": true },
                { "proxyRepositoryId": first, "enabled": true },
                { "proxyRepositoryId": second, "enabled": true }
            ]
        }))
        .await
        .json();
    assert_eq!(created["code"], "OK");
    let members = created["data"]["proxyMembers"]
        .as_array()
        .expect("缺少 proxyMembers");
    let order: Vec<i64> = members
        .iter()
        .map(|member| member["proxyRepositoryId"].as_i64().expect("缺少代理 ID"))
        .collect();
    assert_eq!(order, vec![third, first, second]);
    let priorities: Vec<i64> = members
        .iter()
        .map(|member| member["priority"].as_i64().expect("缺少优先级"))
        .collect();
    assert_eq!(priorities, vec![0, 1, 2]);

    // 更新时重新提交顺序，优先级随之重排。
    let id = created["data"]["repository"]["id"]
        .as_i64()
        .expect("缺少 id");
    let updated: Value = server
        .put(&format!("/api/repositories/{id}/config"))
        .json(&json!({
            "code": "ordered",
            "name": "顺序仓库",
            "kind": 1,
            "enabled": true,
            "proxyMembers": [
                { "proxyRepositoryId": second, "enabled": true },
                { "proxyRepositoryId": third, "enabled": true }
            ]
        }))
        .await
        .json();
    assert_eq!(updated["code"], "OK");
    let members = updated["data"]["proxyMembers"]
        .as_array()
        .expect("缺少 proxyMembers");
    let order: Vec<i64> = members
        .iter()
        .map(|member| member["proxyRepositoryId"].as_i64().expect("缺少代理 ID"))
        .collect();
    assert_eq!(order, vec![second, third]);
    let priorities: Vec<i64> = members
        .iter()
        .map(|member| member["priority"].as_i64().expect("缺少优先级"))
        .collect();
    assert_eq!(priorities, vec![0, 1]);
}
