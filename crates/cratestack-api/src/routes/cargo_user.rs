//! Cargo registry 用户管理接口（管理端）。
//!
//! `CargoUserController`：`/api/admin/cargo-users` 下八个端点，
//! token 只在创建与重置时返回一次，其余响应一律省略。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_cargo::{
    CargoUserCreateRequest, CargoUserResponse, CargoUserService, CargoUserUpdateRequest,
};
use cratestack_common::{ApiResult, PageResult};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage, ApiString};
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装 Cargo 用户管理路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list, create))
        .utoipa(routes!(detail, update, delete_user))
        .utoipa(routes!(regenerate_token))
        .utoipa(routes!(enable))
        .utoipa(routes!(disable))
}

/// `POST /api/admin/cargo-users`。
#[utoipa::path(
    post,
    path = "/api/admin/cargo-users",
    operation_id = "createCargoUser",
    tag = "Cargo 用户",
    summary = "创建 Cargo 用户",
    description = "用户名 3–128 字符且仅含 `A-Za-z0-9_-`，描述不超过 512 字符；响应中的 `token` 为明文，仅本次返回。",
    request_body = CargoUserCreateRequest,
    responses(ApiOk<CargoUserResponse>)
)]
async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CargoUserCreateRequest>,
) -> Result<Json<ApiResult<CargoUserResponse>>, ApiError> {
    let service = service(&state)?;
    let view = service.create(request).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `GET /api/admin/cargo-users?page&size`。
#[utoipa::path(
    get,
    path = "/api/admin/cargo-users",
    operation_id = "listCargoUsers",
    tag = "Cargo 用户",
    summary = "分页查询 Cargo 用户",
    description = "按创建时间倒序返回用户；令牌明文仅在创建与重置时返回。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<CargoUserResponse>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<CargoUserResponse>>>, ApiError> {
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

/// `GET /api/admin/cargo-users/{username}`。
#[utoipa::path(
    get,
    path = "/api/admin/cargo-users/{username}",
    operation_id = "getCargoUser",
    tag = "Cargo 用户",
    summary = "查询 Cargo 用户详情",
    description = "返回用户状态、描述与最近一次令牌使用时间。",
    params(
        ("username" = String, Path, description = "用户名"),
    ),
    responses(ApiOk<CargoUserResponse>)
)]
async fn detail(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<CargoUserResponse>>, ApiError> {
    let service = service(&state)?;
    let view = service.get(&username).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `POST /api/admin/cargo-users/{username}/regenerate-token`。
#[utoipa::path(
    post,
    path = "/api/admin/cargo-users/{username}/regenerate-token",
    operation_id = "regenerateCargoUserToken",
    tag = "Cargo 用户",
    summary = "重置发布令牌",
    description = "生成新的 UUID v4 明文令牌并以 SHA-256 摘要入库，旧令牌立即失效。",
    params(
        ("username" = String, Path, description = "用户名"),
    ),
    responses(ApiOk<CargoUserResponse>)
)]
async fn regenerate_token(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<CargoUserResponse>>, ApiError> {
    let service = service(&state)?;
    let view = service
        .regenerate_token(&username)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `PUT /api/admin/cargo-users/{username}/enable`。
#[utoipa::path(
    put,
    path = "/api/admin/cargo-users/{username}/enable",
    operation_id = "enableCargoUser",
    tag = "Cargo 用户",
    summary = "启用 Cargo 用户",
    description = "启用后允许使用该账号发布 crate。",
    params(
        ("username" = String, Path, description = "用户名"),
    ),
    responses(ApiOk<CargoUserResponse>)
)]
async fn enable(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    let service = service(&state)?;
    service
        .set_enabled(&username, true)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "用户已启用".to_owned(),
        current_request_id().into_string(),
    )))
}

/// `PUT /api/admin/cargo-users/{username}/disable`。
#[utoipa::path(
    put,
    path = "/api/admin/cargo-users/{username}/disable",
    operation_id = "disableCargoUser",
    tag = "Cargo 用户",
    summary = "禁用 Cargo 用户",
    description = "禁用后该账号无法发布，但已发布版本保留。",
    params(
        ("username" = String, Path, description = "用户名"),
    ),
    responses(ApiOk<CargoUserResponse>)
)]
async fn disable(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    let service = service(&state)?;
    service
        .set_enabled(&username, false)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "用户已禁用".to_owned(),
        current_request_id().into_string(),
    )))
}

/// `PATCH /api/admin/cargo-users/{username}`。
#[utoipa::path(
    patch,
    path = "/api/admin/cargo-users/{username}",
    operation_id = "updateCargoUser",
    tag = "Cargo 用户",
    summary = "更新 Cargo 用户描述",
    description = "仅允许修改描述，用户名不可变更。",
    params(
        ("username" = String, Path, description = "用户名"),
    ),
    request_body = CargoUserUpdateRequest,
    responses(ApiOk<CargoUserResponse>)
)]
async fn update(
    State(state): State<Arc<AppState>>,
    Path(username): Path<String>,
    Json(request): Json<CargoUserUpdateRequest>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    let service = service(&state)?;
    service
        .update_description(&username, request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "用户信息已更新".to_owned(),
        current_request_id().into_string(),
    )))
}

/// `DELETE /api/admin/cargo-users/{username}`。
#[utoipa::path(
    delete,
    path = "/api/admin/cargo-users/{username}",
    operation_id = "deleteCargoUser",
    tag = "Cargo 用户",
    summary = "删除 Cargo 用户",
    description = "删除后该用户的发布令牌立即失效。",
    params(
        ("username" = String, Path, description = "用户名"),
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

/// 构造 Cargo 用户业务服务。
fn service(state: &AppState) -> Result<CargoUserService, ApiError> {
    let database = state.require_database().map_err(ApiError::from)?;
    Ok(CargoUserService::new(database.clone()))
}
