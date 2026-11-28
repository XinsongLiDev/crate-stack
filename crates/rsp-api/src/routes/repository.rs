//! 仓库域路由：本地仓库 CRUD 与代理聚合配置。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::repository::{
    CreateRepositoryRequest, RepositoryConfigRequest, RepositoryConfigView, RepositoryService,
    RepositoryView,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::state::AppState;

/// 分页查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageQuery {
    /// 页码，从 1 开始。
    pub page: Option<u64>,
    /// 每页数量。
    pub size: Option<u64>,
}

impl PageQuery {
    /// 规整后的页码与每页数量。
    pub fn normalized(&self) -> (u64, u64) {
        (
            rsp_common::normalize_page(self.page.unwrap_or(1)),
            rsp_common::normalize_size(self.size.unwrap_or(20)),
        )
    }
}

/// 组装仓库域路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/repositories", get(list).post(create))
        .route(
            "/api/repositories/configs",
            get(list_configs).post(create_config),
        )
        .route(
            "/api/repositories/{repository_id}/config",
            get(get_config).put(update_config).delete(delete_config),
        )
}

/// 取仓库域服务。
fn service(state: &AppState) -> Result<RepositoryService, ApiError> {
    Ok(RepositoryService::new(state.require_database()?.clone()))
}

async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<RepositoryView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?.list(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn list_configs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<RepositoryConfigView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?.list_configs(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn get_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?.get_config(repository_id).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateRepositoryRequest>,
) -> Result<Json<ApiResult<RepositoryView>>, ApiError> {
    let data = service(&state)?.create(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn create_config(
    State(state): State<Arc<AppState>>,
    Json(request): Json<RepositoryConfigRequest>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?.create_config(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn update_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
    Json(request): Json<RepositoryConfigRequest>,
) -> Result<Json<ApiResult<RepositoryConfigView>>, ApiError> {
    let data = service(&state)?
        .update_config(repository_id, request)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn delete_config(
    State(state): State<Arc<AppState>>,
    Path(repository_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete_config(repository_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}
