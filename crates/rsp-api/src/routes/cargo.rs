//! Cargo registry 原生协议路由：`config.json` 与 sparse index。
//!
//! 协议约束见 `docs/protocols/http.md`：`/api/cargo/{registry}/...` 成功返回 Cargo 原生内容，
//! 不套统一响应包装；失败返回 `{"errors":[{"detail":"..."}]}`。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rsp_cargo::{
    CARGO_INDEX_MEDIA_TYPE, CargoErrorResponse, CargoRegistryConfigView, format_http_date,
    is_not_modified, normalize_registry_code, resolve_public_base_url,
};
use rsp_common::AppError;

use crate::state::AppState;

/// Cargo registry 协议响应媒体类型。
pub const CARGO_REGISTRY_MEDIA_TYPE: &str = "application/vnd.rust.package-registry.v1+json";

/// 组装 Cargo registry 路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/cargo/{registry_code}/config.json", get(config))
        .route("/api/cargo/{registry_code}/{*index_path}", get(index))
}

/// `GET /api/cargo/{registry}/config.json`。
async fn config(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    match config_view(&state, &registry_code, &headers) {
        Ok(view) => {
            let body = serde_json::to_string(&view).unwrap_or_else(|_| "{}".to_string());
            let mut response = Response::new(Body::from(body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(CARGO_REGISTRY_MEDIA_TYPE),
            );
            response
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/{*index_path}`。
async fn index(
    State(state): State<Arc<AppState>>,
    Path((registry_code, index_path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let registry = match normalize_registry_code(&registry_code) {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let service = match state.cargo_index() {
        Some(service) => service.clone(),
        None => {
            return cargo_error(AppError::with_message(
                rsp_common::ErrorCode::InternalError,
                "Cargo 索引服务未初始化",
            ));
        }
    };
    let snapshot = match service.index(&registry, &index_path).await {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let if_none_match = header_str(&headers, header::IF_NONE_MATCH);
    let if_modified_since = header_str(&headers, header::IF_MODIFIED_SINCE);
    let mut response = if is_not_modified(
        if_none_match,
        if_modified_since,
        &snapshot.etag,
        snapshot.last_modified,
    ) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response
    } else {
        let mut response = Response::new(Body::from(snapshot.body));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(CARGO_INDEX_MEDIA_TYPE),
        );
        response
    };
    if let Ok(value) = HeaderValue::from_str(&snapshot.etag) {
        response.headers_mut().insert(header::ETAG, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format_http_date(snapshot.last_modified)) {
        response.headers_mut().insert(header::LAST_MODIFIED, value);
    }
    response
}

/// 构造 `config.json` 视图。
fn config_view(
    state: &AppState,
    registry_code: &str,
    headers: &HeaderMap,
) -> Result<CargoRegistryConfigView, AppError> {
    let registry = normalize_registry_code(registry_code)?;
    let config = state.config();
    let base_url = resolve_public_base_url(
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
    )?;
    let api = format!("{base_url}/api/cargo/{registry}");
    let dl = format!("{api}/api/v1/crates/{{crate}}/{{version}}/download");
    Ok(CargoRegistryConfigView {
        dl,
        api,
        auth_required: config.cargo.auth.enabled,
    })
}

/// 渲染 Cargo 原生错误响应。
pub fn cargo_error(error: AppError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = CargoErrorResponse::new(error.message());
    (status, Json(body)).into_response()
}

/// 读取请求头字符串。
fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}
