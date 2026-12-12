//! rustup 代理端点。
//!
//! /api/rustup/dist/{*path} 与
//! /api/rustup/update/{*path} 两条公开下载通道，直接返回二进制流。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use axum::routing::get;
use rsp_rustup::{RUSTUP_MEDIA_TYPE, RustupProxyService};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::file_response::{FileResponse, build_file_response};
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{file, only, op, path_param};
use crate::state::AppState;

/// 构建 rustup 代理路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .documented(
            "/api/rustup/dist/{*path}",
            get(dist),
            vec![op(
                HttpMethod::Get,
                "rustupDistProxy",
                "rustup 代理",
                "rustup dist 通道",
                "公开端点，无需鉴权；本地缓存未命中时按仓库绑定的代理顺序回源拉取并落缓存。",
                vec![path_param("path", "dist 通道相对路径")],
                None,
                only(file("dist 通道文件二进制流")),
            )],
        )
        .documented(
            "/api/rustup/update/{*path}",
            get(update),
            vec![op(
                HttpMethod::Get,
                "rustupUpdateProxy",
                "rustup 代理",
                "rustup update 通道",
                "公开端点，无需鉴权；用于 `rustup self update` 的发布清单与安装包。",
                vec![path_param("path", "update 通道相对路径")],
                None,
                only(file("update 通道文件二进制流")),
            )],
        )
}

/// GET /api/rustup/dist/{*path}：dist 通道。
async fn dist(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let service = service(&state, &headers)?;
    let response = service.dist(&path).await.map_err(ApiError::from)?;
    if response.registered {
        crate::search_cache::invalidate_rustup(&state);
    }
    file_response(response, &headers).await
}

/// GET /api/rustup/update/{*path}：update 通道。
async fn update(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let service = service(&state, &headers)?;
    let response = service.update(&path).await.map_err(ApiError::from)?;
    if response.registered {
        crate::search_cache::invalidate_rustup(&state);
    }
    file_response(response, &headers).await
}

fn service(state: &AppState, headers: &HeaderMap) -> Result<RustupProxyService, ApiError> {
    let db = state.require_database().map_err(ApiError::from)?;
    Ok(
        RustupProxyService::new(db.clone(), state.config().clone(), state.storage().clone())
            .with_client_base_url(inferred_base_url(state, headers))
            .with_integrity_resolver(Arc::clone(state.rustup_integrity_resolver())),
    )
}

/// 由请求头推断对外基地址，供客户端 manifest 重写使用。
///
/// 仅在既未配置 `server.public_base_url` 也未配置
/// `proxy.rustup.client_dist_server` 时才会被采用；推断失败时返回 `None`，
/// 由 `resolve_dist_server` 回落到本机地址。
fn inferred_base_url(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let config = state.config();
    rsp_cargo::resolve_public_base_url(
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        config.server.forward_headers,
        header_str(headers, header::HOST),
        header_str(
            headers,
            header::HeaderName::from_static("x-forwarded-proto"),
        ),
        header_str(headers, header::HeaderName::from_static("x-forwarded-host")),
    )
    .ok()
}

/// 读取请求头字符串。
fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

async fn file_response(
    response: rsp_rustup::RustupProxyResponse,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let media_type = if response.content_type.is_empty() {
        RUSTUP_MEDIA_TYPE
    } else {
        response.content_type.as_str()
    };
    let file = FileResponse::from_path(
        response.path,
        response.file_name,
        media_type,
        false,
        response.etag,
    )
    .await
    .map_err(ApiError::from)?;
    build_file_response(file, headers)
        .await
        .map_err(ApiError::from)
}
