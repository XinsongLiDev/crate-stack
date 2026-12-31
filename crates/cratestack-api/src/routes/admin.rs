//! 管理端会话路由：状态查询、登录与登出。
//!
//! 认证关闭时登录不写 Cookie，登出总是清空 Cookie。启用后登录只接受
//! `{username,password}`（账号口令），成功后把签发的无状态会话令牌写入 HttpOnly Cookie。

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::header::{COOKIE, RETRY_AFTER, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use cratestack_common::{ApiResult, AppError, ErrorCode};
use cratestack_platform::{
    AdminAuth, AdminRoleService, AdminSessionRequest, AdminSessionService, AdminSessionView,
    AdminUserService, LoginAttemptStart, validate_login_fields,
};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::http_util::header_str;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiNoData, ApiOk};
use crate::state::AppState;

/// 组装管理端会话路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new().utoipa(routes!(status, login, logout))
}

/// 构造会话服务；数据库可用时接入库内用户与角色，否则只认配置文件账号。
fn service(state: &AppState) -> AdminSessionService {
    AdminSessionService::new(admin_auth(state))
}

/// 启动时把内置角色同步进数据库，保证角色下拉与权限基线可用。
pub async fn ensure_builtin_roles(
    state: &AppState,
) -> Result<Vec<String>, cratestack_common::AppError> {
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

/// 查询当前会话状态。
#[utoipa::path(
    get,
    path = "/api/admin/session",
    operation_id = "adminSessionStatus",
    tag = "管理端",
    summary = "查询会话状态",
    description = "返回管理端鉴权是否启用、当前请求是否已通过校验，以及登录用户名与访问级别。",
    responses(ApiOk<AdminSessionView>)
)]
async fn status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<ApiResult<AdminSessionView>>, ApiError> {
    let service = service(&state);
    let cookie = header_str(&headers, COOKIE.as_str()).map(str::to_owned);
    let view = service
        .status(cookie.as_deref())
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 登录：按 IP + 用户名限流并记录结构化审计日志，校验凭据后写入会话 Cookie。
#[utoipa::path(
    post,
    path = "/api/admin/session",
    operation_id = "adminSessionLogin",
    tag = "管理端",
    summary = "登录管理端",
    description = "使用配置或数据库中的账号口令（username + password）换取会话；成功后响应携带 `Set-Cookie`；同一 IP 与用户名连续失败 5 次、或同一 IP 跨用户名累计失败 20 次后锁定并返回 429/42902。",
    request_body = AdminSessionRequest,
    responses(ApiOk<AdminSessionView>)
)]
async fn login(
    State(state): State<Arc<AppState>>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Json(request): Json<AdminSessionRequest>,
) -> Result<Response, ApiError> {
    let request_id = current_request_id();
    let client_ip = client_ip(connect_info);
    let audit_username = request
        .username
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    let auth_enabled = state.config().admin.auth.enabled;
    let limiter = Arc::clone(state.admin_login_limiter());
    if let Err(error) = validate_login_fields(&request) {
        tracing::warn!(
            target: "cratestack::admin::audit",
            event = "admin_login",
            outcome = "failure",
            username = %audit_username,
            client_ip = %client_ip,
            reason = login_failure_reason(error.code()),
            request_id = %request_id,
            "管理端登录失败"
        );
        return Err(ApiError::from(error));
    }
    let mut attempt = None;
    let mut delay = std::time::Duration::ZERO;
    if auth_enabled {
        match limiter.begin(&client_ip, &audit_username, std::time::Instant::now()) {
            LoginAttemptStart::Locked { retry_after } => {
                let seconds = retry_after.as_secs().max(1);
                tracing::warn!(
                    target: "cratestack::admin::audit",
                    event = "admin_login",
                    outcome = "locked",
                    username = %audit_username,
                    client_ip = %client_ip,
                    retry_after_secs = seconds,
                    request_id = %request_id,
                    "管理端登录被限流"
                );
                let error = AppError::with_message(
                    ErrorCode::AdminLoginRateLimited,
                    format!("登录失败次数过多，请 {seconds} 秒后重试"),
                );
                let mut response = ApiError::from(error).into_response();
                if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                    response.headers_mut().insert(RETRY_AFTER, value);
                }
                return Ok(response);
            }
            LoginAttemptStart::Allowed {
                attempt: reserved,
                delay: wait,
            } => {
                attempt = Some(reserved);
                delay = wait;
            }
        }
    }
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let service = service(&state);
    let login = match service.login(&request).await {
        Ok(login) => {
            if let Some(attempt) = attempt.take() {
                attempt.record_success();
            }
            login
        }
        Err(error) => {
            if let Some(attempt) = attempt.take() {
                if error.code() == ErrorCode::AdminUnauthorized {
                    attempt.record_failure(std::time::Instant::now());
                } else {
                    drop(attempt);
                }
            }
            tracing::warn!(
                target: "cratestack::admin::audit",
                event = "admin_login",
                outcome = "failure",
                username = %audit_username,
                client_ip = %client_ip,
                reason = login_failure_reason(error.code()),
                request_id = %request_id,
                "管理端登录失败"
            );
            return Err(ApiError::from(error));
        }
    };
    tracing::info!(
        target: "cratestack::admin::audit",
        event = "admin_login",
        outcome = "success",
        username = %audit_username,
        client_ip = %client_ip,
        subject = session_subject(login.session.as_deref()),
        request_id = %request_id,
        "管理端登录成功"
    );
    let body = ApiResult::ok(login.view.clone(), request_id.into_string());

    let Some(session) = login.session else {
        return Ok((StatusCode::OK, Json(body)).into_response());
    };
    let auth = service.auth();
    let cookie = cookie::Cookie::build((auth.cookie_name().to_owned(), session))
        .http_only(true)
        .same_site(cookie::SameSite::Strict)
        .path("/")
        .max_age(cookie::time::Duration::seconds(
            i64::try_from(auth.session_ttl_seconds()).unwrap_or(i64::MAX),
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

/// 取 TCP 连接来源 IP；反向代理转发头不被信任，缺失时记为 unknown。
fn client_ip(connect_info: Option<Extension<ConnectInfo<SocketAddr>>>) -> String {
    connect_info
        .map(|Extension(ConnectInfo(address))| address.ip().to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// 把登录失败映射为稳定的审计原因。
fn login_failure_reason(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::ValidationFailed => "validation_failed",
        ErrorCode::AdminUnauthorized => "invalid_credentials",
        _ => "internal_error",
    }
}

/// 从会话令牌中取主体类型；认证关闭导致的无令牌记为 disabled。
fn session_subject(session: Option<&str>) -> &'static str {
    match session {
        None => "disabled",
        Some(token) => match token.split('.').nth(2) {
            Some("db") => "database",
            Some("config") => "config",
            _ => "unknown",
        },
    }
}

/// 登出：清空会话 Cookie。
#[utoipa::path(
    delete,
    path = "/api/admin/session",
    operation_id = "adminSessionLogout",
    tag = "管理端",
    summary = "退出管理端",
    description = "清除会话 Cookie；未登录时同样返回成功。",
    responses(ApiNoData)
)]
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
