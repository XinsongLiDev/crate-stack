//! OpenAPI 文档与 Swagger UI 集成测试。
//!
//! 不依赖数据库：两个端点都是纯静态资源，直接用无库 AppState 构建路由。

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use serde_json::Value;

/// 构造无数据库的测试服务器。
fn server() -> TestServer {
    let state = AppState::new(Config::default());
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败")
}

#[tokio::test]
async fn openapi_document_exposes_all_paths() {
    let server = server();
    let response = server.get("/api/openapi.json").await;
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["openapi"], "3.1.0");
    assert_eq!(body["info"]["title"], "CrateStack API");
    let paths = body["paths"].as_object().expect("paths 必须是对象");
    // 数量与 docs/protocols/api.md「OpenAPI 文档与 Swagger UI」节的声明一致；
    // 新增或删除端点时必须同步该文档与本断言。
    assert_eq!(paths.len(), 133, "路径数量与文档不一致：{}", paths.len());
    let operations: usize = paths
        .values()
        .map(|item| {
            item.as_object()
                .map(|map| {
                    map.keys()
                        .filter(|key| key.as_str() != "parameters")
                        .count()
                })
                .unwrap_or(0)
        })
        .sum();
    assert_eq!(operations, 163, "操作数量与文档不一致：{operations}");
    for expected in [
        "/api/health",
        "/api/health/ready",
        "/api/admin/session",
        "/api/admin/roles",
        "/api/admin/roles/{code}",
        "/api/admin/permissions",
        "/api/admin/users",
        "/api/admin/users/{username}",
        "/api/repositories",
        "/api/proxy-repositories",
        "/api/cargo/{registry_code}/config.json",
        "/api/cargo/{registry_code}/api/v1/crates/new",
        "/api/cargo/{registry_code}/proxy/{*index_path}",
        "/api/cargo-repositories/{registry_code}/export",
        "/api/cargo-repositories/{registry_code}/import-crates",
        "/api/cargo-repositories/{registry_code}/bundles/pack-tasks",
        "/api/cargo-repositories/bundles/pack-tasks/{job_id}",
        "/api/cargo-repositories/bundles/pack-tasks/{job_id}/download",
        "/api/rustup/sync-tasks/{task_id}/live",
        "/api/rustup/sync-tasks/{task_id}/supplement",
        "/api/rustup/snapshots/{snapshot_id}/supplement/preview",
        "/api/rustup/snapshots/{snapshot_id}/supplement",
        "/api/rustup/snapshots/{snapshot_id}/pull-missing",
        "/api/rustup/cache/pull",
        "/api/rustup-repositories/{repository_code}/export-multivolume",
        "/api/rustup-repositories/{repository_code}/export-precheck",
        "/api/dashboard",
        "/api/system/memory",
        "/api/system/metrics",
        "/api/system/storage",
        "/api/rustup/catalog",
        "/api/rustup/versions/{version}/platforms",
        "/api/rustup/catalog/client-config",
        "/api/rustup/metadata-check",
        "/api/rustup/cache",
        "/api/rustup/cache/discovery",
        "/api/rustup/cache/entries/{source}/{id}/download",
        "/api/rustup/cache/manifests/download",
        "/api/rustup/cache/trim",
        "/api/system/logs",
        "/api/system/logs/{file_name}",
    ] {
        assert!(paths.contains_key(expected), "缺少路径 {expected}");
    }
    let schemas = body["components"]["schemas"]
        .as_object()
        .expect("components.schemas 必须是对象");
    // 与 docs/protocols/api.md 声明的 130 个组件 schema 一致。
    assert_eq!(
        schemas.len(),
        130,
        "schema 数量与文档不一致：{}",
        schemas.len()
    );
    assert!(schemas.contains_key("CargoErrorResponse"));
    assert!(schemas.contains_key("CargoBundlePackTaskResult"));
    assert!(schemas.contains_key("RustupSyncTaskView"));
    assert!(schemas.contains_key("RustupExportPrecheck"));
    assert!(schemas.contains_key("RustupCatalogView"));
    assert!(schemas.contains_key("RustupMetadataCheckView"));
    assert!(schemas.contains_key("RustupCachePageView"));
    assert!(schemas.contains_key("RustupCacheDiscoveryPageView"));
    assert!(schemas.contains_key("RustupCacheDiscoverySummaryView"));
    assert!(schemas.contains_key("RustupSnapshotFilesPageView"));
    assert!(schemas.contains_key("RustupSnapshotSupplementPreviewView"));
    assert!(schemas.contains_key("PullRustupCacheRequest"));
    assert!(schemas.contains_key("TrimRustupCacheView"));
    assert!(schemas.contains_key("RustupPlatformView"));
    assert!(schemas.contains_key("RustupVersionPlatformsView"));
    assert!(schemas.contains_key("RustupVersionPlatformView"));
    assert!(schemas.contains_key("RustupSyncTaskFileCountsView"));
    assert!(schemas.contains_key("WebhookEndpointView"));
    assert!(schemas.contains_key("SystemMetricsView"));
    assert!(schemas.contains_key("StorageUsageView"));
    assert!(schemas.contains_key("SystemLogFilesView"));
    assert!(schemas.contains_key("SystemLogTailView"));
    assert!(body["components"]["securitySchemes"]["adminCookie"].is_object());
    assert!(body["components"]["securitySchemes"]["cargoToken"].is_object());
}

#[tokio::test]
async fn openapi_references_are_resolvable() {
    let server = server();
    let body: Value = server.get("/api/openapi.json").await.json();
    let schemas = body["components"]["schemas"]
        .as_object()
        .expect("components.schemas 必须是对象");
    let mut missing: Vec<String> = Vec::new();
    collect_schema_refs(&body, &mut |name| {
        if !schemas.contains_key(name) {
            missing.push(name.to_owned());
        }
    });
    assert!(missing.is_empty(), "存在未定义的 schema 引用：{missing:?}");
}

/// 递归收集文档中全部 `#/components/schemas/{name}` 引用。
fn collect_schema_refs(value: &Value, visit: &mut impl FnMut(&str)) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if key == "$ref"
                    && let Some(name) = child
                        .as_str()
                        .and_then(|r| r.strip_prefix("#/components/schemas/"))
                {
                    visit(name);
                    continue;
                }
                collect_schema_refs(child, visit);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_schema_refs(item, visit);
            }
        }
        _ => {}
    }
}

/// 断言每个组件 schema 都能从 paths 出发沿 `$ref` 到达。
///
/// 手写 schema 容易出现「定义在 components 里但没有任何操作引用」的孤儿条目，
/// 这类条目会出现在 Swagger UI 的 Schemas 分组中却无人使用，属于文档噪声。
#[tokio::test]
async fn openapi_schemas_are_reachable_from_paths() {
    let server = server();
    let body: Value = server.get("/api/openapi.json").await.json();
    let schemas = body["components"]["schemas"]
        .as_object()
        .expect("components.schemas 必须是对象");
    let mut reachable: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    collect_schema_refs(&body["paths"], &mut |name| {
        reachable.insert(name.to_owned());
    });
    let mut pending: Vec<String> = reachable.iter().cloned().collect();
    while let Some(name) = pending.pop() {
        let Some(schema) = schemas.get(&name) else {
            continue;
        };
        collect_schema_refs(schema, &mut |child| {
            if reachable.insert(child.to_owned()) {
                pending.push(child.to_owned());
            }
        });
    }
    let orphans: Vec<&str> = schemas
        .keys()
        .map(String::as_str)
        .filter(|name| !reachable.contains(*name))
        .collect();
    assert!(
        orphans.is_empty(),
        "存在没有被任何操作引用的 schema：{orphans:?}"
    );
}

#[tokio::test]
async fn openapi_document_has_tags_and_servers() {
    let server = server();
    let body: Value = server.get("/api/openapi.json").await.json();
    let tags = body["tags"].as_array().expect("tags 必须是数组");
    // 与 docs/protocols/api.md 声明的 22 个分组标签一致。
    assert_eq!(tags.len(), 22, "标签数量与文档不一致：{}", tags.len());
    assert_eq!(body["servers"][0]["url"], "/");
}

#[tokio::test]
async fn swagger_ui_index_is_served() {
    let server = server();
    let response = server.get("/swagger-ui").await;
    response.assert_status_ok();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(
        content_type.contains("text/html"),
        "content-type: {content_type}"
    );
    let body = response.text();
    assert!(body.contains("swagger-ui"));
}

#[tokio::test]
async fn swagger_ui_asset_is_served() {
    let server = server();
    let response = server.get("/swagger-ui/swagger-initializer.js").await;
    response.assert_status_ok();
    let body = response.text();
    assert!(body.contains("/api/openapi.json"));
}

#[tokio::test]
async fn swagger_ui_unknown_asset_returns_404() {
    let server = server();
    let response = server.get("/swagger-ui/not-exists.js").await;
    response.assert_status_not_found();
}
