//! 管理端用户接口。
//!
//! 用户绑定一个角色编码，登录成功后按角色的级别与权限集合作授权；
//! 口令以 Argon2id PHC 串存储，重置口令会让旧会话立即失效。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::{
    AdminUserCreateRequest, AdminUserService, AdminUserUpdateRequest, AdminUserView,
};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage, ApiString};
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装管理端用户路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list, create))
        .utoipa(routes!(detail, update, delete_user))
}

/// GET /api/admin/users?page&size。
#[utoipa::path(
    get,
    path = "/api/admin/users",
    operation_id = "listAdminUsers",
    tag = "管理端用户",
    summary = "分页查询管理端用户",
    description = "按创建时间倒序返回；口令哈希永不出现在响应中。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 200"),
    ),
    responses(ApiPage<AdminUserView>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<AdminUserView>>>, ApiError> {
    let (page, size) = query.normalized();
    let service = service(&state)?;
    let page = service
        .list(Some(page), Some(size))
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        page,
        current_request_id().into_string(),
    )))
}

/// POST /api/admin/users。
#[utoipa::path(
    post,
    path = "/api/admin/users",
    operation_id = "createAdminUser",
    tag = "管理端用户",
    summary = "创建管理端用户",
    description = "登录名 3–64 字符且仅含字母、数字、下划线和中划线；口令 8–128 字符；roleCode 必须是已存在的角色。",
    request_body = AdminUserCreateRequest,
    responses(ApiOk<AdminUserView>)
)]
async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AdminUserCreateRequest>,
) -> Result<Json<ApiResult<AdminUserView>>, ApiError> {
    let service = service(&state)?;
    let view = service.create(&request).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// GET /api/admin/users/{username}。
#[utoipa::path(
    get,
    path = "/api/admin/users/{username}",
    operation_id = "getAdminUser",
    tag = "管理端用户",
    summary = "查询管理端用户详情",
    description = "返回角色编码、角色名称、启用状态与最近登录时间。",
    params(
        ("username" = String, Path, description = "登录名"),
    ),
    responses(ApiOk<AdminUserView>)
)]
async fn detail(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<AdminUserView>>, ApiError> {
    let service = service(&state)?;
    let view = service.get(&username).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// PATCH /api/admin/users/{username}。
#[utoipa::path(
    patch,
    path = "/api/admin/users/{username}",
    operation_id = "updateAdminUser",
    tag = "管理端用户",
    summary = "更新管理端用户",
    description = "password 非空时重置口令（旧会话立即失效）；系统必须保留至少一个启用的超级用户。",
    params(
        ("username" = String, Path, description = "登录名"),
    ),
    request_body = AdminUserUpdateRequest,
    responses(ApiOk<AdminUserView>)
)]
async fn update(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
    Json(request): Json<AdminUserUpdateRequest>,
) -> Result<Json<ApiResult<AdminUserView>>, ApiError> {
    let service = service(&state)?;
    let view = service
        .update(&username, &request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// DELETE /api/admin/users/{username}。
#[utoipa::path(
    delete,
    path = "/api/admin/users/{username}",
    operation_id = "deleteAdminUser",
    tag = "管理端用户",
    summary = "删除管理端用户",
    description = "删除后该账号立即无法登录，旧会话在下一次请求时失效。",
    params(
        ("username" = String, Path, description = "登录名"),
    ),
    responses(ApiString)
)]
async fn delete_user(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    let service = service(&state)?;
    service.delete(&username).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "用户已删除".to_owned(),
        current_request_id().into_string(),
    )))
}

/// 构造管理端用户业务服务。
fn service(state: &AppState) -> Result<AdminUserService, ApiError> {
    let database = state.require_database().map_err(ApiError::from)?;
    Ok(AdminUserService::new(database.clone()))
}
