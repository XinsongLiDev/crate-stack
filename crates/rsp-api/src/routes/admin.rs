//! 管理端会话路由：状态查询、登录与登出。
//!
//! 认证关闭时登录不写 Cookie，登出总是清空 Cookie。启用后登录接受
//! `{username,password}`（账号口令）或 `{token}`（兼容共享 token），成功后把签发的
//! 无状态会话令牌写入 HttpOnly Cookie。

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rsp_common::ApiResult;
use rsp_platform::{AdminAuth, AdminSessionRequest, AdminSessionService, AdminSessionView};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{json_body, obj, ok, op, reference, string, with_ok};
use crate::state::AppState;

/// 组装管理端会话路由。
pub fn routes() -> DocumentedRoutes {
    let request = obj(
        &[
            ("username", string()),
            ("password", string()),
            ("token", string()),
        ],
        &[],
    );

    DocumentedRoutes::new().documented(
        "/api/admin/session",
        get(status).post(login).delete(logout),
        vec![
            op(
                HttpMethod::Get,
                "adminSessionStatus",
                "管理端",
                "查询会话状态",
                "返回管理端鉴权是否启用、当前请求是否已通过校验，以及登录用户名与访问级别。",
                vec![],
                None,
                with_ok(ok(Some(reference("AdminSessionView")))),
            ),
            op(
                HttpMethod::Post,
                "adminSessionLogin",
                "管理端",
                "登录管理端",
                "使用配置文件中的超级用户口令（username + password）或兼容共享 token 换取会话；成功后响应携带 `Set-Cookie`。",
                vec![],
                Some(json_body(request, true)),
                with_ok(ok(Some(reference("AdminSessionView")))),
            ),
            op(
                HttpMethod::Delete,
                "adminSessionLogout",
                "管理端",
                "退出管理端",
                "清除会话 Cookie；未登录时同样返回成功。",
                vec![],
                None,
                with_ok(ok(None)),
            ),
        ],
    )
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

/// 登录：校验凭据并在需要时写入会话 Cookie。
async fn login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AdminSessionRequest>,
) -> Result<Response, ApiError> {
    let service = service(&state);
    let login = service.login(&request).map_err(ApiError::from)?;
    let request_id = current_request_id().into_string();
    let body = ApiResult::ok(login.view.clone(), request_id);

    let Some(session) = login.session else {
        return Ok((StatusCode::OK, Json(body)).into_response());
    };
    let auth = service.auth();
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{}",
        auth.cookie_name(),
        session,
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
