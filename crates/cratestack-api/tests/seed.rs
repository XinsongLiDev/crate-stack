//! 启动期播种集成测试。
//!
//! 验证全新库首次启动即可得到「13 个内置代理 + 2 个默认本地仓库 + 按协议绑定的成员」，
//! 且重复执行保持幂等。需要本地 PostgreSQL，数据库不可用时跳过。

mod common;

use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_platform::proxy::ProxyPresetRegistry;
use sea_orm::DatabaseConnection;
use serde_json::Value;

/// 用完整路由构造测试服务器。
fn server(state: Arc<AppState>) -> TestServer {
    common::server(state)
}

/// 准备集成测试环境。
async fn prepare() -> Option<(Arc<AppState>, DatabaseConnection)> {
    let env = common::prepare(common::EnvOptions::new(
        "跳过播种集成测试",
        "cratestack_seed_it",
    ))
    .await?;
    Some((env.state, env.database))
}

#[tokio::test]
async fn seed_creates_builtin_proxies_and_default_repositories() {
    let Some((_state, database)) = prepare().await else {
        return;
    };
    let presets = ProxyPresetRegistry::builtin();
    let expected = presets.presets().len();
    let report = cratestack_platform::seed::ensure_builtin(&database, &presets)
        .await
        .expect("播种失败");
    assert_eq!(report.proxies_created, expected);
    assert_eq!(report.repositories_created, 2);
    // 两个默认仓库各绑定全部同协议代理，13 条预设同时支持 Cargo 与 rustup。
    assert_eq!(report.bindings_created, expected * 2);

    // 幂等：再跑一次不应新增任何记录。
    let again = cratestack_platform::seed::ensure_builtin(&database, &presets)
        .await
        .expect("二次播种失败");
    assert!(again.is_empty(), "二次播种不应写入: {again:?}");
}

#[tokio::test]
async fn seeded_repositories_bind_all_matching_proxies() {
    let Some((state, database)) = prepare().await else {
        return;
    };
    let presets = ProxyPresetRegistry::builtin();
    let expected = presets.presets().len();
    cratestack_platform::seed::ensure_builtin(&database, &presets)
        .await
        .expect("播种失败");

    let server = server(state);
    let response = server.get("/api/repositories?page=1&size=20").await;
    response.assert_status_ok();
    let body: Value = response.json();
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);

    for item in items {
        let id = item["id"].as_i64().expect("id 应为整数");
        let kind = item["kind"].as_i64().expect("kind 应为整数");
        let response = server.get(&format!("/api/repositories/{id}/config")).await;
        response.assert_status_ok();
        let config: Value = response.json();
        let members = config["data"]["proxyMembers"]
            .as_array()
            .expect("proxyMembers 应为数组");
        assert_eq!(members.len(), expected, "默认仓库应绑定全部代理");
        // 默认代理排在第一位（国内低延迟镜像优先），优先级从 0 递增。
        assert_eq!(members[0]["priority"], 0);
        assert_eq!(
            members[0]["proxyRepository"]["code"], "rsproxy",
            "默认代理应为首选国内镜像"
        );
        for (index, member) in members.iter().enumerate() {
            assert_eq!(member["priority"], index as i64);
            let protocols = member["proxyRepository"]["protocolTypes"]
                .as_array()
                .expect("protocolTypes 应为数组");
            assert!(
                protocols.iter().any(|code| code.as_i64() == Some(kind)),
                "代理协议与仓库类型不匹配: {member}"
            );
        }
        // 全部同协议代理都绑定后，没有剩余可选项。
        let available = config["data"]["availableProxyRepositories"]
            .as_array()
            .expect("availableProxyRepositories 应为数组");
        assert!(available.is_empty(), "默认仓库不应残留未绑定代理");
    }
}
