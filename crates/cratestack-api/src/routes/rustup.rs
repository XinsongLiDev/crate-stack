//! rustup 代理端点。
//!
//! /api/rustup/dist/{*path} 与
//! /api/rustup/update/{*path} 两条公开下载通道，直接返回二进制流。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use cratestack_rustup::{RUSTUP_MEDIA_TYPE, RustupProxyService};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::file_response::file_response_with_cache;
use crate::http_util::inferred_base_url;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiDistFileBinary, ApiUpdateFileBinary};
use crate::state::AppState;

/// 构建 rustup 代理路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(dist))
        .utoipa(routes!(update))
}

/// GET /api/rustup/dist/{*path}：dist 通道。
#[utoipa::path(
    get,
    path = "/api/rustup/dist/{*path}",
    operation_id = "rustupDistProxy",
    tag = "rustup 代理",
    summary = "rustup dist 通道",
    description = "公开端点，无需鉴权；本地缓存未命中时按仓库绑定的代理顺序回源拉取并落缓存。",
    params(
        ("path" = String, Path, description = "dist 通道相对路径"),
    ),
    responses(ApiDistFileBinary)
)]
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
#[utoipa::path(
    get,
    path = "/api/rustup/update/{*path}",
    operation_id = "rustupUpdateProxy",
    tag = "rustup 代理",
    summary = "rustup update 通道",
    description = "公开端点，无需鉴权；用于 `rustup self update` 的发布清单与安装包。",
    params(
        ("path" = String, Path, description = "update 通道相对路径"),
    ),
    responses(ApiUpdateFileBinary)
)]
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
            .with_integrity_resolver(Arc::clone(state.rustup_integrity_resolver()))
            .with_health(Arc::clone(state.proxy_health()))
            .with_runtime(Arc::clone(state.proxy_runtime())),
    )
}

async fn file_response(
    response: cratestack_rustup::RustupProxyResponse,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let media_type = if response.content_type.is_empty() {
        RUSTUP_MEDIA_TYPE
    } else {
        response.content_type.as_str()
    };
    file_response_with_cache(
        response.path,
        response.file_name,
        media_type,
        response.etag,
        None,
        headers,
    )
    .await
    .map_err(ApiError::from)
}
