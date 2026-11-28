//! 代理仓库域路由：代理仓库 CRUD、上游发现、预设、绑定与连通性测试。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::proxy::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyBindingView, ProxyRepositoryView, ProxyService, ProxyTestView, ProxyUpstreamDiscoveryView,
    ProxyUpstreamPresetView, UpdateBindingRequest, UpdateProxyRepositoryRequest,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 绑定列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingQuery {
    /// 本地仓库 ID，必填。
    pub repository_id: i64,
    /// 页码；与 size 同时存在时返回分页结果。
    pub page: Option<u64>,
    /// 每页数量；与 page 同时存在时返回分页结果。
    pub size: Option<u64>,
}

impl BindingQuery {
    /// 是否请求分页结果。
    pub fn paged(&self) -> bool {
        self.page.is_some() && self.size.is_some()
    }
}

/// 组装代理仓库域路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/proxy-repositories", get(list).post(create))
        .route(
            "/api/proxy-repositories/test",
            get(test_effective_endpoints),
        )
        .route("/api/proxy-repositories/presets", get(list_presets))
        .route("/api/proxy-repositories/discover", post(discover))
        .route(
            "/api/proxy-repositories/bindings",
            get(list_bindings).post(create_binding),
        )
        .route(
            "/api/proxy-repositories/bindings/{binding_id}",
            axum::routing::put(update_binding).delete(delete_binding),
        )
        .route(
            "/api/proxy-repositories/{proxy_repository_id}",
            axum::routing::put(update).delete(delete_proxy),
        )
        .route(
            "/api/proxy-repositories/{proxy_repository_id}/test",
            get(test_proxy),
        )
}

/// 取代理仓库域服务。
fn service(state: &AppState) -> Result<ProxyService, ApiError> {
    ProxyService::with_presets(
        state.require_database()?.clone(),
        state.config().clone(),
        Arc::clone(state.proxy_presets()),
    )
    .map_err(ApiError::from)
}

async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<ProxyRepositoryView>>>, ApiError> {
    let (page, size) = query.normalized();
    let data = service(&state)?.list(page, size).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateProxyRepositoryRequest>,
) -> Result<Json<ApiResult<ProxyRepositoryView>>, ApiError> {
    let data = service(&state)?.create(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn update(
    State(state): State<Arc<AppState>>,
    Path(proxy_repository_id): Path<i64>,
    Json(request): Json<UpdateProxyRepositoryRequest>,
) -> Result<Json<ApiResult<ProxyRepositoryView>>, ApiError> {
    let data = service(&state)?
        .update(proxy_repository_id, request)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn delete_proxy(
    State(state): State<Arc<AppState>>,
    Path(proxy_repository_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete(proxy_repository_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}

async fn discover(
    State(state): State<Arc<AppState>>,
    Json(request): Json<DiscoverProxyUpstreamRequest>,
) -> Result<Json<ApiResult<ProxyUpstreamDiscoveryView>>, ApiError> {
    // 上游发现只依赖预设注册表与 HTTP 客户端，不需要数据库连接。
    let discovery =
        rsp_platform::proxy::UpstreamDiscovery::with_presets(Arc::clone(state.proxy_presets()))
            .map_err(ApiError::from)?;
    let data = discovery.discover(&request.url).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 列出上游预设。预设来自启动期加载的注册表，不依赖数据库。
async fn list_presets(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<Vec<ProxyUpstreamPresetView>>>, ApiError> {
    let data = state.proxy_presets().list_views();
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn test_effective_endpoints(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<ProxyTestView>>, ApiError> {
    let data = service(&state)?.test_effective_endpoints().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn test_proxy(
    State(state): State<Arc<AppState>>,
    Path(proxy_repository_id): Path<i64>,
) -> Result<Json<ApiResult<ProxyTestView>>, ApiError> {
    let data = service(&state)?
        .test_proxy_repository(proxy_repository_id)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 绑定列表：未带 page/size 时返回数组，带齐时返回分页对象。
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum BindingListBody {
    /// 全量列表。
    All(Vec<ProxyBindingView>),
    /// 分页列表。
    Paged(PageResult<ProxyBindingView>),
}

async fn list_bindings(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BindingQuery>,
) -> Result<Json<ApiResult<BindingListBody>>, ApiError> {
    let service = service(&state)?;
    let request_id = current_request_id().into_string();
    let body = if query.paged() {
        let page = rsp_common::normalize_page(query.page.unwrap_or(1));
        let size = rsp_common::normalize_size(query.size.unwrap_or(20));
        BindingListBody::Paged(
            service
                .list_bindings_page(query.repository_id, page, size)
                .await?,
        )
    } else {
        BindingListBody::All(service.list_bindings(query.repository_id).await?)
    };
    Ok(Json(ApiResult::ok(body, request_id)))
}

async fn create_binding(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateBindingRequest>,
) -> Result<Json<ApiResult<ProxyBindingView>>, ApiError> {
    let data = service(&state)?.create_binding(request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn update_binding(
    State(state): State<Arc<AppState>>,
    Path(binding_id): Path<i64>,
    Json(request): Json<UpdateBindingRequest>,
) -> Result<Json<ApiResult<ProxyBindingView>>, ApiError> {
    let data = service(&state)?.update_binding(binding_id, request).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

async fn delete_binding(
    State(state): State<Arc<AppState>>,
    Path(binding_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete_binding(binding_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}
