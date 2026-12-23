//! 内嵌 Web 管理端静态资源。
//!
//! 前端产物在编译期由 build.rs 打包进二进制，cratestack-server 单进程即可同时提供管理界面与
//! 接口，无需额外的静态服务器。未命中静态资源时按 SPA 规则回退到 index.html，但 /api
//! 与 /swagger-ui 前缀不回退，避免把接口的 404 变成 HTML。

use std::sync::Arc;

use axum::Router;
use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use headers::{ETag, HeaderMapExt, IfNoneMatch};

use crate::state::AppState;

/// 编译期写入的内嵌资源条目。
pub struct EmbeddedAsset {
    /// 相对 web/dist 的路径，使用 / 分隔。
    pub path: &'static str,
    /// 文件内容。
    pub bytes: &'static [u8],
    /// 内容 SHA-256，作为强 ETag。
    pub etag: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

/// 单页应用入口文件。
const INDEX_HTML: &str = "index.html";
/// 不回退到 index.html 的路径首段：接口与 Swagger UI 的 404 必须保持 JSON 语义。
const NON_FALLBACK_PREFIXES: &[&str] = &["api", "swagger-ui"];
/// 带内容哈希的静态资源目录，文件名变化即内容变化，可长期缓存。
const HASHED_PREFIX: &str = "assets/";
/// 带哈希资源的缓存策略：一年 + immutable。
const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
/// 入口文件与无哈希资源的缓存策略：每次回源校验。
const REVALIDATE_CACHE: &str = "no-cache";

/// 本次编译是否内嵌了前端产物。
pub fn embedded() -> bool {
    !FILES.is_empty()
}

/// 注册管理界面路由。
///
/// 只在确实内嵌了资源时调用：没有前端产物时保持接口原有的 404 语义，
/// 便于纯 API 部署与未构建前端的本地调试。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/", get(index))
        .route("/{*path}", get(asset))
}

/// 请求单页应用入口。
async fn index(headers: HeaderMap) -> Response {
    match find(INDEX_HTML) {
        Some(asset) => respond(asset, &headers),
        None => crate::error::not_found().await,
    }
}

/// 请求静态资源；未命中时按单页应用规则回退到入口文件。
async fn asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    if let Some(asset) = find(&path) {
        return respond(asset, &headers);
    }
    if !fallback_allowed(&path) {
        return crate::error::not_found().await;
    }
    match find(INDEX_HTML) {
        Some(asset) => respond(asset, &headers),
        None => crate::error::not_found().await,
    }
}

/// 判断未命中的路径是否应回退到前端路由。
///
/// 接口前缀必须保持 JSON 404；最后一段带扩展名说明客户端要的是文件（例如失效的
/// /assets/x.js），回退成 HTML 只会让浏览器报解析错误。
fn fallback_allowed(path: &str) -> bool {
    let first = path.split('/').next().unwrap_or_default();
    if NON_FALLBACK_PREFIXES.contains(&first) {
        return false;
    }
    let last = path.rsplit('/').next().unwrap_or_default();
    !last.contains('.')
}

/// 按路径查找内嵌资源；忽略前导斜杠。
fn find(path: &str) -> Option<&'static EmbeddedAsset> {
    let path = path.trim_start_matches('/');
    FILES.iter().find(|asset| asset.path == path)
}

/// 生成资源响应，处理 ETag 协商缓存。
fn respond(asset: &'static EmbeddedAsset, headers: &HeaderMap) -> Response {
    let etag = format!("\"{}\"", asset.etag).parse::<ETag>().ok();
    let cache = cache_control(asset.path);
    if not_modified(headers, etag.as_ref()) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        if let Some(etag) = etag {
            response.headers_mut().typed_insert(etag);
        }
        insert_header(response.headers_mut(), CACHE_CONTROL, cache);
        return response;
    }
    let mut response = (StatusCode::OK, asset.bytes).into_response();
    insert_header(
        response.headers_mut(),
        CONTENT_TYPE,
        content_type(asset.path),
    );
    if let Some(etag) = etag {
        response.headers_mut().typed_insert(etag);
    }
    insert_header(response.headers_mut(), CACHE_CONTROL, cache);
    response
}

/// 判断 If-None-Match 是否命中当前资源。
fn not_modified(headers: &HeaderMap, etag: Option<&ETag>) -> bool {
    let Some(condition) = headers.typed_get::<IfNoneMatch>() else {
        return false;
    };
    let Some(etag) = etag else {
        return false;
    };
    !condition.precondition_passes(etag)
}

/// 缓存策略：带哈希的资源长期缓存，其余每次回源校验。
fn cache_control(path: &str) -> &'static str {
    if path.starts_with(HASHED_PREFIX) {
        IMMUTABLE_CACHE
    } else {
        REVALIDATE_CACHE
    }
}

/// 按扩展名推断 Content-Type，文本类补 charset。
fn content_type(path: &str) -> &'static str {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    if is_textual(&mime) {
        match mime.essence_str() {
            "text/html" => "text/html; charset=utf-8",
            "text/css" => "text/css; charset=utf-8",
            "text/javascript" => "text/javascript; charset=utf-8",
            "application/json" => "application/json; charset=utf-8",
            "image/svg+xml" => "image/svg+xml; charset=utf-8",
            _ => "application/octet-stream",
        }
    } else {
        match mime.essence_str() {
            "image/png" => "image/png",
            "image/x-icon" => "image/x-icon",
            "image/vnd.microsoft.icon" => "image/vnd.microsoft.icon",
            "application/pdf" => "application/pdf",
            _ => "application/octet-stream",
        }
    }
}

/// 判断是否为需要补 charset 的文本类型。
fn is_textual(mime: &mime_guess::Mime) -> bool {
    let mime = mime.essence_str();
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/json" | "application/javascript" | "image/svg+xml"
        )
}

/// 写入响应头；非法头值直接跳过，不让展示层错误升级成 500。
fn insert_header(headers: &mut HeaderMap, name: axum::http::header::HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        headers.insert(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::{ETag, HeaderMap, HeaderMapExt, HeaderValue, IfNoneMatch, not_modified};

    #[test]
    fn conditional_request_uses_typed_etag_semantics() {
        let current: ETag = "\"abc\"".parse().expect("合法强 ETag");
        let mut headers = HeaderMap::new();
        assert!(!not_modified(&headers, Some(&current)));
        headers.insert(
            axum::http::header::IF_NONE_MATCH,
            HeaderValue::from_static("W/\"abc\", \"other\""),
        );
        assert!(not_modified(&headers, Some(&current)));
        headers.typed_insert(IfNoneMatch::any());
        assert!(not_modified(&headers, Some(&current)));
        headers.insert(
            axum::http::header::IF_NONE_MATCH,
            HeaderValue::from_static("\"other\""),
        );
        assert!(!not_modified(&headers, Some(&current)));
        headers.insert(
            axum::http::header::IF_NONE_MATCH,
            HeaderValue::from_static("not-an-etag"),
        );
        assert!(!not_modified(&headers, Some(&current)));
    }
}
