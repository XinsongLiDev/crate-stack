//! 管理端会话路由：状态查询、登录与登出。
//!
//! 对齐 Java 版 `AdminSessionController`：认证关闭时登录不写 Cookie，
//! 登出总是清空 Cookie。

use std::sync::Arc;

use axum::extract::State;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rsp_common::ApiResult;
use rsp_platform::{AdminAuth, AdminSessionRequest, AdminSessionService, AdminSessionView};

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 组装管理端会话路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/api/admin/session", get(status).post(login).delete(logout))
}

/// 构造会话服务。
fn service(state: &AppState) -> AdminSessionService {
    AdminSessionService::new(AdminAuth::new(state.config().admin.auth.clone()))
}

/// 读取请求头中的字符串值。
fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// 查询当前会话状态。
async fn status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Json<ApiResult<AdminSessionView>> {
    let service = service(&state);
    let authorization = header_str(&headers, "authorization");
    let cookie = header_str(&headers, COOKIE.as_str());
    let view = service.status(authorization.as_deref(), cookie.as_deref());
    Json(ApiResult::ok(view, current_request_id().into_string()))
}

/// 登录：校验 token 并在需要时写入会话 Cookie。
async fn login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AdminSessionRequest>,
) -> Result<Response, ApiError> {
    let service = service(&state);
    let view = service.login(&request).map_err(ApiError::from)?;
    let request_id = current_request_id().into_string();
    let body = ApiResult::ok(view, request_id);

    if !view.enabled {
        return Ok((StatusCode::OK, Json(body)).into_response());
    }
    let auth = service.auth();
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{}",
        auth.cookie_name(),
        request.token.trim(),
        auth.session_ttl_seconds(),
        if auth.cookie_secure() { "; Secure" } else { "" }
    );
    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, value);
    }
    Ok(response)
}

/// 登出：清空会话 Cookie。
async fn logout(State(state): State<Arc<AppState>>) -> Response {
    let service = service(&state);
    let view = service.logout();
    let body = ApiResult::ok(view, current_request_id().into_string());
    let cookie = format!(
        "{}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        service.auth().cookie_name()
    );
    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, value);
    }
    response
}
