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
use rsp_platform::{
    AdminAuth, AdminRoleService, AdminSessionRequest, AdminSessionService, AdminSessionView,
    AdminUserService,
};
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

/// 构造会话服务；数据库可用时接入库内用户与角色，否则只认配置文件账号。
fn service(state: &AppState) -> AdminSessionService {
    AdminSessionService::new(admin_auth(state))
}

/// 启动时把内置角色同步进数据库，保证角色下拉与权限基线可用。
pub async fn ensure_builtin_roles(state: &AppState) -> Result<Vec<String>, rsp_common::AppError> {
    let Some(database) = state.database() else {
        return Ok(Vec::new());
    };
    AdminRoleService::new(database.clone())
        .ensure_builtin_roles()
        .await
}

/// 构造管理端认证器，与路由中间件共用同一套用户/角色数据源。
pub fn admin_auth(state: &AppState) -> AdminAuth {
    let config = state.config().admin.auth.clone();
    match state.database() {
        Some(database) => {
            let roles = Arc::new(AdminRoleService::new(database.clone()));
            let users = Arc::new(AdminUserService::new(database.clone()));
            AdminAuth::with_services(config, roles, users)
        }
        None => AdminAuth::new(config),
    }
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
    let view = service
        .status(authorization.as_deref(), cookie.as_deref())
        .await;
    Json(ApiResult::ok(view, current_request_id().into_string()))
}

/// 登录：校验凭据并在需要时写入会话 Cookie。
async fn login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AdminSessionRequest>,
) -> Result<Response, ApiError> {
    let service = service(&state);
    let login = service.login(&request).await.map_err(ApiError::from)?;
    let request_id = current_request_id().into_string();
    let body = ApiResult::ok(login.view.clone(), request_id);

    let Some(session) = login.session else {
        return Ok((StatusCode::OK, Json(body)).into_response());
    };
    let auth = service.auth();
    let cookie = cookie::Cookie::build((auth.cookie_name().to_owned(), session))
        .http_only(true)
        .same_site(cookie::SameSite::Strict)
        .path("/")
        .max_age(cookie::time::Duration::seconds(
            auth.session_ttl_seconds() as i64
        ))
        .secure(auth.cookie_secure())
        .build()
        .to_string();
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
    let cookie = cookie::Cookie::build((service.auth().cookie_name().to_owned(), ""))
        .http_only(true)
        .same_site(cookie::SameSite::Strict)
        .path("/")
        .max_age(cookie::time::Duration::seconds(0))
        .build()
        .to_string();
    let mut response = (StatusCode::OK, Json(body)).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, value);
    }
    response
}
