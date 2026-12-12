//! Cargo registry 用户管理接口（管理端）。
//!
//! `CargoUserController`：`/api/admin/cargo-users` 下八个端点，
//! token 只在创建与重置时返回一次，其余响应一律省略。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use rsp_cargo::{
    CargoUserCreateRequest, CargoUserResponse, CargoUserService, CargoUserUpdateRequest,
};
use rsp_common::{ApiResult, PageResult};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    int64, json_body, obj, ok, ok_page_of, op, path_param, query_param, reference, string, with_ok,
};
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装 Cargo 用户管理路由。
pub fn routes() -> DocumentedRoutes {
    let create_body = obj(
        &[("username", string()), ("description", string())],
        &["username"],
    );
    let update_body = obj(&[("description", string())], &[]);

    DocumentedRoutes::new()
        .documented(
            "/api/admin/cargo-users",
            get(list).post(create),
            vec![
                op(
                    HttpMethod::Get,
                    "listCargoUsers",
                    "Cargo 用户",
                    "分页查询 Cargo 用户",
                    "按创建时间倒序返回用户；令牌明文仅在创建与重置时返回。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("CargoUserResponse"))),
            ),
            op(
                HttpMethod::Post,
                "createCargoUser",
                "Cargo 用户",
                "创建 Cargo 用户",
                "用户名 3–128 字符且仅含 `A-Za-z0-9_-`，描述不超过 512 字符；响应中的 `token` 为明文，仅本次返回。",
                vec![],
                Some(json_body(create_body, true)),
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
            ],
        )
        .documented(
            "/api/admin/cargo-users/{username}",
            get(detail).patch(update).delete(delete_user),
            vec![
                op(
                    HttpMethod::Get,
                    "getCargoUser",
                    "Cargo 用户",
                    "查询 Cargo 用户详情",
                    "返回用户状态、描述与最近一次令牌使用时间。",
                    vec![path_param("username", "用户名")],
                    None,
                    with_ok(ok(Some(reference("CargoUserResponse")))),
                ),
                op(
                    HttpMethod::Patch,
                    "updateCargoUser",
                    "Cargo 用户",
                    "更新 Cargo 用户描述",
                    "仅允许修改描述，用户名不可变更。",
                    vec![path_param("username", "用户名")],
                    Some(json_body(update_body, true)),
                    with_ok(ok(Some(reference("CargoUserResponse")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteCargoUser",
                    "Cargo 用户",
                    "删除 Cargo 用户",
                    "删除后该用户的发布令牌立即失效。",
                    vec![path_param("username", "用户名")],
                    None,
                    with_ok(ok(Some(string()))),
                ),
            ],
        )
        .documented(
            "/api/admin/cargo-users/{username}/regenerate-token",
            post(regenerate_token),
            vec![
                op(
                    HttpMethod::Post,
                    "regenerateCargoUserToken",
                    "Cargo 用户",
                    "重置发布令牌",
                    "生成新的 UUID v4 明文令牌并以 SHA-256 摘要入库，旧令牌立即失效。",
                    vec![path_param("username", "用户名")],
                    None,
                    with_ok(ok(Some(reference("CargoUserResponse")))),
                ),
            ],
        )
        .documented(
            "/api/admin/cargo-users/{username}/enable",
            put(enable),
            vec![
                op(
                    HttpMethod::Put,
                    "enableCargoUser",
                    "Cargo 用户",
                    "启用 Cargo 用户",
                    "启用后允许使用该账号发布 crate。",
                    vec![path_param("username", "用户名")],
                    None,
                    with_ok(ok(Some(reference("CargoUserResponse")))),
                ),
            ],
        )
        .documented(
            "/api/admin/cargo-users/{username}/disable",
            put(disable),
            vec![
                op(
                    HttpMethod::Put,
                    "disableCargoUser",
                    "Cargo 用户",
                    "禁用 Cargo 用户",
                    "禁用后该账号无法发布，但已发布版本保留。",
                    vec![path_param("username", "用户名")],
                    None,
                    with_ok(ok(Some(reference("CargoUserResponse")))),
                ),
            ],
        )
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
