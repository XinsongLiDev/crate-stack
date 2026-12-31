//! 内嵌 Web 管理端静态资源与单页应用回退的集成测试。
//!
//! 前端产物 `web/dist` 不随仓库提交，未构建时资源表为空、路由不注册，本文件的
//! 用例会打印跳过说明；执行 `npm run build --prefix web` 后即真实覆盖。

use std::sync::Arc;

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;

fn server() -> TestServer {
    let state = AppState::new(Config::default());
    TestServer::new(cratestack_api::build_router(Arc::clone(&state))).expect("测试服务器应可创建")
}

/// 判断本次编译是否内嵌了前端产物；未内嵌时用例直接跳过。
fn embedded() -> bool {
    if cratestack_api::web_assets::embedded() {
        return true;
    }
    eprintln!("跳过：未构建 web/dist，执行 npm run build --prefix web 后重跑");
    false
}

fn header(response: &axum_test::TestResponse, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn root_serves_index_html() {
    if !embedded() {
        return;
    }
    let response = server().get("/").await;
    response.assert_status_ok();
    assert!(
        header(&response, "content-type").contains("text/html"),
        "content-type: {}",
        header(&response, "content-type")
    );
    assert!(response.text().contains("id=\"app\""));
    assert_eq!(header(&response, "cache-control"), "no-cache");
    assert!(!header(&response, "etag").is_empty());
}

#[tokio::test]
async fn hashed_assets_are_immutable_and_revalidate() {
    if !embedded() {
        return;
    }
    let server = server();
    // 构建产物文件名带内容哈希，这里不断言具体哈希，改用首页里声明的脚本路径。
    let index = server.get("/").await.text();
    let Some(script) = index.split("src=\"/").nth(1).and_then(|rest| {
        rest.split('"')
            .next()
            .filter(|path| path.starts_with("assets/"))
    }) else {
        panic!("index.html 未声明 assets/ 下的入口脚本");
    };
    let asset = server.get(&format!("/{script}")).await;
    asset.assert_status_ok();
    assert!(
        header(&asset, "content-type").contains("javascript"),
        "content-type: {}",
        header(&asset, "content-type")
    );
    assert_eq!(
        header(&asset, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    // 带上 ETag 再请求应命中 304，浏览器可复用缓存。
    let etag = header(&asset, "etag");
    assert!(!etag.is_empty());
    let revalidated = server
        .get(&format!("/{script}"))
        .add_header("if-none-match", &etag)
        .await;
    revalidated.assert_status(axum::http::StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn deep_link_falls_back_to_index() {
    if !embedded() {
        return;
    }
    let response = server().get("/system/api-docs").await;
    response.assert_status_ok();
    assert!(header(&response, "content-type").contains("text/html"));
    assert!(response.text().contains("id=\"app\""));
}

#[tokio::test]
async fn api_and_swagger_prefixes_do_not_fall_back() {
    if !embedded() {
        return;
    }
    let server = server();
    // 接口的 404 必须保持统一 JSON 错误体，不能被单页应用回退吃掉。
    let api = server.get("/api/unknown").await;
    api.assert_status_not_found();
    let body: serde_json::Value = api.json();
    assert_eq!(body["code"], "40403");

    let swagger = server.get("/swagger-ui/not-exists.js").await;
    swagger.assert_status_not_found();

    // 缺失的静态文件同样不回退成 HTML，避免浏览器拿到 HTML 当脚本解析。
    let asset = server.get("/assets/not-exists.js").await;
    asset.assert_status_not_found();
}
