//! 代理仓库域路由：代理仓库 CRUD、上游发现、预设、绑定与连通性测试。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::proxy::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyBindingView, ProxyRepositoryView, ProxyService, ProxyTestView, ProxyUpstreamDiscoveryView,
    ProxyUpstreamPresetView, UpdateBindingRequest, UpdateProxyRepositoryRequest,
};
use serde::Deserialize;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiArray, ApiListOrPage, ApiNoData, ApiOk, ApiPage};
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
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list, create))
        .utoipa(routes!(test_effective_endpoints))
        .utoipa(routes!(list_presets))
        .utoipa(routes!(discover))
        .utoipa(routes!(list_bindings, create_binding))
        .utoipa(routes!(update_binding, delete_binding))
        .utoipa(routes!(update, delete_proxy))
        .utoipa(routes!(test_proxy))
}

/// 取代理仓库域服务。
fn service(state: &AppState) -> Result<ProxyService, ApiError> {
    ProxyService::with_presets(
        state.require_database()?.clone(),
        state.config().clone(),
        Arc::clone(state.proxy_presets()),
    )
    .map(|service| service.with_health(Arc::clone(state.proxy_health())))
    .map_err(ApiError::from)
}

#[utoipa::path(
    get,
    path = "/api/proxy-repositories",
    operation_id = "listProxyRepositories",
    tag = "代理仓库",
    summary = "分页查询代理仓库",
    description = "按 ID 升序返回；`protocolTypes` 为代理支持的协议 code 列表，取 1 Cargo、2 rustup，非空且不允许重复。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<ProxyRepositoryView>)
)]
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

#[utoipa::path(
    post,
    path = "/api/proxy-repositories",
    operation_id = "createProxyRepository",
    tag = "代理仓库",
    summary = "创建代理仓库",
    description = "`code` 归一化为小写且仅含 `[a-z0-9_-]`；超时单位为毫秒，`retryCount` 默认 1、`maxRedirects` 默认 10。",
    request_body = CreateProxyRepositoryRequest,
    responses(ApiOk<ProxyRepositoryView>)
)]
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

#[utoipa::path(
    put,
    path = "/api/proxy-repositories/{proxy_repository_id}",
    operation_id = "updateProxyRepository",
    tag = "代理仓库",
    summary = "更新代理仓库",
    description = "`code` 不可变更；未提供的字段保留原值。",
    params(
        ("proxy_repository_id" = i64, Path, description = "代理仓库 ID"),
    ),
    request_body = UpdateProxyRepositoryRequest,
    responses(ApiOk<ProxyRepositoryView>)
)]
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

#[utoipa::path(
    delete,
    path = "/api/proxy-repositories/{proxy_repository_id}",
    operation_id = "deleteProxyRepository",
    tag = "代理仓库",
    summary = "删除代理仓库",
    description = "默认代理仓库或仍被绑定时不允许删除。",
    params(
        ("proxy_repository_id" = i64, Path, description = "代理仓库 ID"),
    ),
    responses(ApiNoData)
)]
async fn delete_proxy(
    State(state): State<Arc<AppState>>,
    Path(proxy_repository_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete(proxy_repository_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}

#[utoipa::path(
    post,
    path = "/api/proxy-repositories/discover",
    operation_id = "discoverProxyUpstream",
    tag = "代理仓库",
    summary = "探测上游端点",
    description = "归一化 URL 后按预设或通用约定推断四类端点，返回来源、置信度与告警。命中预设时 source = 1、confidence = 1。",
    request_body = DiscoverProxyUpstreamRequest,
    responses(ApiOk<ProxyUpstreamDiscoveryView>)
)]
async fn discover(
    State(state): State<Arc<AppState>>,
    Json(request): Json<DiscoverProxyUpstreamRequest>,
) -> Result<Json<ApiResult<ProxyUpstreamDiscoveryView>>, ApiError> {
    // 上游发现只依赖预设注册表与 HTTP 客户端，不需要数据库连接。
    let discovery = cratestack_platform::proxy::UpstreamDiscovery::with_presets(Arc::clone(
        state.proxy_presets(),
    ))
    .map_err(ApiError::from)?;
    let data = discovery.discover(&request.url).await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 列出上游预设。预设来自启动期加载的注册表，不依赖数据库。
#[utoipa::path(
    get,
    path = "/api/proxy-repositories/presets",
    operation_id = "listProxyPresets",
    tag = "代理仓库",
    summary = "查询上游预设",
    description = "返回当前生效的上游预设基地址与协议类型。预设来自 proxy.presets.external_path 指向的外部 TOML 文件；文件不存在时回退内置的 rsproxy、crates-io、rustup-official、tuna、ustc 等 13 条预设。",
    responses(ApiArray<ProxyUpstreamPresetView>)
)]
async fn list_presets(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<Vec<ProxyUpstreamPresetView>>>, ApiError> {
    let data = state.proxy_presets().list_views();
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/proxy-repositories/test",
    operation_id = "testEffectiveEndpoints",
    tag = "代理仓库",
    summary = "探测全部生效端点",
    description = "按仓库绑定的代理优先级依次探测 Cargo index、Cargo crates、rustup dist、rustup update 四类端点。",
    responses(ApiOk<ProxyTestView>)
)]
async fn test_effective_endpoints(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<ProxyTestView>>, ApiError> {
    let data = service(&state)?.test_effective_endpoints().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

#[utoipa::path(
    get,
    path = "/api/proxy-repositories/{proxy_repository_id}/test",
    operation_id = "testProxyRepository",
    tag = "代理仓库",
    summary = "探测单个代理仓库端点",
    description = "对四类端点逐个发 `HEAD`，失败时回退 `GET` + `Range: bytes=0-0`。",
    params(
        ("proxy_repository_id" = i64, Path, description = "代理仓库 ID"),
    ),
    responses(ApiOk<ProxyTestView>)
)]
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

#[utoipa::path(
    get,
    path = "/api/proxy-repositories/bindings",
    operation_id = "listProxyBindings",
    tag = "代理仓库",
    summary = "查询仓库的代理绑定",
    description = "`repositoryId` 必填；结果按 `priority` 升序、`id` 升序。",
    params(
        ("repositoryId" = Option<i64>, Query, description = "仓库 ID，必填"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiListOrPage<ProxyBindingView>)
)]
async fn list_bindings(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BindingQuery>,
) -> Result<Json<ApiResult<BindingListBody>>, ApiError> {
    let service = service(&state)?;
    let request_id = current_request_id().into_string();
    let body = if query.paged() {
        let page = cratestack_common::normalize_page(query.page.unwrap_or(1));
        let size = cratestack_common::normalize_size(query.size.unwrap_or(20));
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

#[utoipa::path(
    post,
    path = "/api/proxy-repositories/bindings",
    operation_id = "createProxyBinding",
    tag = "代理仓库",
    summary = "创建代理绑定",
    description = "同一仓库与代理仓库之间不允许重复绑定，且协议类型必须与仓库类型一致。",
    request_body = CreateBindingRequest,
    responses(ApiOk<ProxyBindingView>)
)]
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

#[utoipa::path(
    put,
    path = "/api/proxy-repositories/bindings/{binding_id}",
    operation_id = "updateProxyBinding",
    tag = "代理仓库",
    summary = "更新代理绑定",
    description = "仅允许修改优先级、失败切换策略与启用状态。",
    params(
        ("binding_id" = i64, Path, description = "绑定 ID"),
    ),
    request_body = UpdateBindingRequest,
    responses(ApiOk<ProxyBindingView>)
)]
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

#[utoipa::path(
    delete,
    path = "/api/proxy-repositories/bindings/{binding_id}",
    operation_id = "deleteProxyBinding",
    tag = "代理仓库",
    summary = "删除代理绑定",
    description = "默认绑定不允许删除。",
    params(
        ("binding_id" = i64, Path, description = "绑定 ID"),
    ),
    responses(ApiNoData)
)]
async fn delete_binding(
    State(state): State<Arc<AppState>>,
    Path(binding_id): Path<i64>,
) -> Result<Json<ApiResult<()>>, ApiError> {
    service(&state)?.delete_binding(binding_id).await?;
    Ok(Json(ApiResult::ok((), current_request_id().into_string())))
}
