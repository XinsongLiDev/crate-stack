//! Cargo registry 用户管理接口（管理端）。
//!
//! 对应 Java `CargoUserController`：`/api/admin/cargo-users` 下八个端点，
//! token 只在创建与重置时返回一次，其余响应一律省略。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rsp_cargo::{
    CargoUserCreateRequest, CargoUserResponse, CargoUserService, CargoUserUpdateRequest,
};
use rsp_common::{ApiResult, PageResult};

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装 Cargo 用户管理路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/admin/cargo-users", get(list).post(create))
        .route(
            "/api/admin/cargo-users/{username}",
            get(detail).patch(update).delete(delete_user),
        )
        .route(
            "/api/admin/cargo-users/{username}/regenerate-token",
            post(regenerate_token),
        )
        .route("/api/admin/cargo-users/{username}/enable", put(enable))
        .route("/api/admin/cargo-users/{username}/disable", put(disable))
}

/// `POST /api/admin/cargo-users`。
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
