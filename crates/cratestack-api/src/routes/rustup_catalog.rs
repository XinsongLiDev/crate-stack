//! rustup 全域候选值目录路由。
//!
//! 供同步任务的目标平台/组件下拉与导出的预设选择使用。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use cratestack_common::ApiResult;
use cratestack_rustup::{
    RustupCatalogService, RustupCatalogView, RustupVersionPlatformsService,
    RustupVersionPlatformsView, resolve_dist_server,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::http_util::inferred_base_url;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::ApiOk;
use crate::state::AppState;

/// 组装候选值目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(catalog))
        .utoipa(routes!(client_config))
        .utoipa(routes!(version_platforms))
}

/// rustup 客户端接入配置。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupClientConfigView {
    /// 客户端导出给 RUSTUP_DIST_SERVER 的地址，工具链清单与包都走它。
    pub dist_server: String,
    /// 客户端导出给 RUSTUP_UPDATE_ROOT 的地址，rustup-init 引导走它。
    pub update_root: String,
    /// 服务端写回 channel manifest 的下载前缀，正常情况下与 distServer 相同。
    pub manifest_dist_server: String,
    /// 该地址是否来自显式配置；false 表示由请求头或本机回退推断。
    pub configured: bool,
}

/// 查询客户端接入配置：GET /api/rustup/catalog/client-config。
#[utoipa::path(
    get,
    path = "/api/rustup/catalog/client-config",
    operation_id = "getRustupClientConfig",
    tag = "rustup 快照",
    summary = "查询 rustup 客户端接入配置",
    description = "按当前请求推断客户端应使用的 RUSTUP_DIST_SERVER 与 RUSTUP_UPDATE_ROOT，并回显服务端写回 manifest 的下载前缀 distServer。推断顺序与 manifest 重写一致：proxy.rustup.client_dist_server → server.public_base_url → 请求头，都未配置时回落到本机地址。",
    responses(ApiOk<RustupClientConfigView>)
)]
async fn client_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<ApiResult<RustupClientConfigView>>, ApiError> {
    let config = state.config();
    let inferred = inferred_base_url(&state, &headers);
    let dist_server = resolve_dist_server(
        config.proxy.rustup.client_dist_server.as_deref(),
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .or(inferred.as_deref()),
        config.server.port,
    )
    .map_err(ApiError::from)?;
    let update_root = format!("{dist_server}/update");
    let configured = config
        .proxy
        .rustup
        .client_dist_server
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        || config
            .server
            .public_base_url
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
    Ok(Json(ApiResult::ok(
        RustupClientConfigView {
            dist_server: dist_server.clone(),
            update_root,
            manifest_dist_server: dist_server,
            configured,
        },
        current_request_id().into_string(),
    )))
}

fn service(state: &AppState) -> Result<RustupCatalogService, ApiError> {
    Ok(RustupCatalogService::new(state.require_database()?.clone()))
}

fn version_platforms_service(state: &AppState) -> Result<RustupVersionPlatformsService, ApiError> {
    Ok(RustupVersionPlatformsService::new(
        state.require_database()?.clone(),
        state.config().clone(),
        state.storage().clone(),
    )
    .with_health(Arc::clone(state.proxy_health()))
    .with_cache(Arc::clone(state.rustup_version_platforms_cache()))
    .with_runtime(Arc::clone(state.proxy_runtime())))
}

/// 查询指定版本可用的主机平台、目标平台与组件：GET /api/rustup/versions/{version}/platforms。
#[utoipa::path(
    get,
    path = "/api/rustup/versions/{version}/platforms",
    operation_id = "getRustupVersionPlatforms",
    tag = "rustup 快照",
    summary = "查询指定版本的可用平台与组件",
    description = "按版本解析 rustup 平台目录，依次使用本地已有快照、本地 manifest 缓存（rustup/dist-cache/dist），最后经代理拉取上游 manifest。响应给出主机平台（具备 rust/cargo/rustc/rust-std 基础闭包）与目标平台（全部可用目标，含交叉编译目标）及各自组件；通道名会先解析为当前生效版本。",
    params(
        ("version" = String, Path, description = "rustup 版本或通道，例如 1.99.0 或 stable"),
    ),
    responses(ApiOk<RustupVersionPlatformsView>)
)]
async fn version_platforms(
    State(state): State<Arc<AppState>>,
    Path(version): Path<String>,
) -> Result<Json<ApiResult<RustupVersionPlatformsView>>, ApiError> {
    let data = version_platforms_service(&state)?
        .platforms(&version)
        .await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}

/// 查询候选值目录：GET /api/rustup/catalog。
#[utoipa::path(
    get,
    path = "/api/rustup/catalog",
    operation_id = "getRustupCatalog",
    tag = "rustup 快照",
    summary = "查询 rustup 候选值目录",
    description = "汇总目标矩阵与包文件表中的 host、target、component 与 package 去重取值，同时下发平台组/组件组预设、滚动通道与压缩格式白名单。目标矩阵为空时（尚未同步任何快照）平台候选回落到内置白名单，此时响应中的 platformsSource 为 builtin。",
    responses(ApiOk<RustupCatalogView>)
)]
async fn catalog(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupCatalogView>>, ApiError> {
    let data = service(&state)?.catalog().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
