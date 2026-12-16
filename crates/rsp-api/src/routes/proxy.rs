//! 代理仓库域路由：代理仓库 CRUD、上游发现、预设、绑定与连通性测试。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use rsp_common::{ApiResult, PageResult};
use rsp_platform::proxy::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyBindingView, ProxyRepositoryView, ProxyService, ProxyTestView, ProxyUpstreamDiscoveryView,
    ProxyUpstreamPresetView, UpdateBindingRequest, UpdateProxyRepositoryRequest,
};
use serde::Deserialize;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    any_of, array, boolean, int64, integer, json_body, obj, ok, ok_page_of, op, page_of, path_id,
    query_param, reference, string, with_ok,
};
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
    let create_body = obj(
        &[
            ("code", string()),
            ("name", string()),
            ("protocolTypes", array(integer())),
            ("upstreamBaseUrl", string()),
            ("cargoIndexUrl", string()),
            ("cargoCratesUrl", string()),
            ("rustupDistUrl", string()),
            ("rustupUpdateUrl", string()),
            ("enabled", boolean()),
            ("connectTimeoutMs", integer()),
            ("readTimeoutMs", integer()),
            ("responseTimeoutMs", integer()),
            ("downloadIdleTimeoutMs", integer()),
            ("downloadTotalTimeoutMs", integer()),
            ("retryCount", integer()),
            ("retryBackoffMs", integer()),
            ("maxRedirects", integer()),
            ("maxConcurrentDownloads", integer()),
            ("httpProxyUrl", string()),
            ("tlsVerify", boolean()),
            ("userAgent", string()),
        ],
        &["code", "name", "protocolTypes"],
    );
    let update_body = obj(
        &[
            ("name", string()),
            ("protocolTypes", array(integer())),
            ("upstreamBaseUrl", string()),
            ("cargoIndexUrl", string()),
            ("cargoCratesUrl", string()),
            ("rustupDistUrl", string()),
            ("rustupUpdateUrl", string()),
            ("enabled", boolean()),
            ("connectTimeoutMs", integer()),
            ("readTimeoutMs", integer()),
            ("responseTimeoutMs", integer()),
            ("downloadIdleTimeoutMs", integer()),
            ("downloadTotalTimeoutMs", integer()),
            ("retryCount", integer()),
            ("retryBackoffMs", integer()),
            ("maxRedirects", integer()),
            ("maxConcurrentDownloads", integer()),
            ("httpProxyUrl", string()),
            ("tlsVerify", boolean()),
            ("userAgent", string()),
        ],
        &["name", "protocolTypes"],
    );
    let discover_body = obj(&[("url", string())], &["url"]);
    let create_binding_body = obj(
        &[
            ("repositoryId", int64()),
            ("proxyRepositoryId", int64()),
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
        ],
        &["repositoryId", "proxyRepositoryId"],
    );
    let update_binding_body = obj(
        &[
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/proxy-repositories",
            get(list).post(create),
            vec![
                op(
                    HttpMethod::Get,
                    "listProxyRepositories",
                    "代理仓库",
                    "分页查询代理仓库",
                    "按 ID 升序返回；`protocolTypes` 为代理支持的协议 code 列表，取 1 Cargo、2 rustup，非空且不允许重复。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("ProxyRepositoryView"))),
            ),
            op(
                HttpMethod::Post,
                "createProxyRepository",
                "代理仓库",
                "创建代理仓库",
                "`code` 归一化为小写且仅含 `[a-z0-9_-]`；超时单位为毫秒，`retryCount` 默认 0、`maxRedirects` 默认 10。",
                vec![],
                Some(json_body(create_body, true)),
                with_ok(ok(Some(reference("ProxyRepositoryView")))),
            ),
            ],
        )
        .documented(
            "/api/proxy-repositories/test",
            get(test_effective_endpoints),
            vec![
                op(
                    HttpMethod::Get,
                    "testEffectiveEndpoints",
                    "代理仓库",
                    "探测全部生效端点",
                    "按仓库绑定的代理优先级依次探测 Cargo index、Cargo crates、rustup dist、rustup update 四类端点。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("ProxyTestView")))),
                ),
            ],
        )
        .documented(
            "/api/proxy-repositories/presets",
            get(list_presets),
            vec![
                op(
                    HttpMethod::Get,
                    "listProxyPresets",
                    "代理仓库",
                    "查询上游预设",
                    "返回当前生效的上游预设基地址与协议类型。预设来自 proxy.presets.external_path 指向的外部 TOML 文件；文件不存在时回退内置的 rsproxy、crates-io、rustup-official、tuna、ustc 等 13 条预设。",
                    vec![],
                    None,
                    with_ok(ok(Some(array(reference("ProxyUpstreamPresetView"))))),
                ),
            ],
        )
        .documented(
            "/api/proxy-repositories/discover",
            post(discover),
            vec![
                op(
                    HttpMethod::Post,
                    "discoverProxyUpstream",
                    "代理仓库",
                    "探测上游端点",
                    "归一化 URL 后按预设或通用约定推断四类端点，返回来源、置信度与告警。命中预设时 source = 1、confidence = 1。",
                    vec![],
                    Some(json_body(discover_body, true)),
                    with_ok(ok(Some(reference("ProxyUpstreamDiscoveryView")))),
                ),
            ],
        )
        .documented(
            "/api/proxy-repositories/bindings",
            get(list_bindings).post(create_binding),
            vec![
                op(
                    HttpMethod::Get,
                    "listProxyBindings",
                    "代理仓库",
                    "查询仓库的代理绑定",
                    "`repositoryId` 必填；结果按 `priority` 升序、`id` 升序。",
                    vec![
                        query_param("repositoryId", "仓库 ID，必填", int64()),
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok(Some(any_of(vec![array(reference("ProxyBindingView")), page_of(reference("ProxyBindingView"))])))),
            ),
            op(
                HttpMethod::Post,
                "createProxyBinding",
                "代理仓库",
                "创建代理绑定",
                "同一仓库与代理仓库之间不允许重复绑定，且协议类型必须与仓库类型一致。",
                vec![],
                Some(json_body(create_binding_body, true)),
                with_ok(ok(Some(reference("ProxyBindingView")))),
            ),
            ],
        )
        .documented(
            "/api/proxy-repositories/bindings/{binding_id}",
            axum::routing::put(update_binding).delete(delete_binding),
            vec![
                op(
                    HttpMethod::Put,
                    "updateProxyBinding",
                    "代理仓库",
                    "更新代理绑定",
                    "仅允许修改优先级、失败切换策略与启用状态。",
                    vec![path_id("binding_id", "绑定 ID")],
                    Some(json_body(update_binding_body, true)),
                    with_ok(ok(Some(reference("ProxyBindingView")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteProxyBinding",
                    "代理仓库",
                    "删除代理绑定",
                    "默认绑定不允许删除。",
                    vec![path_id("binding_id", "绑定 ID")],
                    None,
                    with_ok(ok(None)),
                ),
            ],
        )
        .documented(
            "/api/proxy-repositories/{proxy_repository_id}",
            axum::routing::put(update).delete(delete_proxy),
            vec![
                op(
                    HttpMethod::Put,
                    "updateProxyRepository",
                    "代理仓库",
                    "更新代理仓库",
                    "`code` 不可变更；未提供的字段保留原值。",
                    vec![path_id("proxy_repository_id", "代理仓库 ID")],
                    Some(json_body(update_body, true)),
                    with_ok(ok(Some(reference("ProxyRepositoryView")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteProxyRepository",
                    "代理仓库",
                    "删除代理仓库",
                    "默认代理仓库或仍被绑定时不允许删除。",
                    vec![path_id("proxy_repository_id", "代理仓库 ID")],
                    None,
                    with_ok(ok(None)),
                ),
            ],
        )
        .documented(
            "/api/proxy-repositories/{proxy_repository_id}/test",
            get(test_proxy),
            vec![
                op(
                    HttpMethod::Get,
                    "testProxyRepository",
                    "代理仓库",
                    "探测单个代理仓库端点",
                    "对四类端点逐个发 `HEAD`，失败时回退 `GET` + `Range: bytes=0-0`。",
                    vec![path_id("proxy_repository_id", "代理仓库 ID")],
                    None,
                    with_ok(ok(Some(reference("ProxyTestView")))),
                ),
            ],
        )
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
