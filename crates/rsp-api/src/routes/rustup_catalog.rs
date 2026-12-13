//! rustup 全域候选值目录路由。
//!
//! 供同步任务的目标平台/组件下拉与导出的预设选择使用。

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::routing::get;
use rsp_common::ApiResult;
use rsp_rustup::{RustupCatalogService, RustupCatalogView, resolve_dist_server};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{ok, op, reference, with_ok};
use crate::state::AppState;

/// 组装候选值目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .documented(
            "/api/rustup/catalog",
            get(catalog),
            vec![op(
                HttpMethod::Get,
                "getRustupCatalog",
                "rustup 快照",
                "查询 rustup 候选值目录",
                "汇总目标矩阵与包文件表中的 host、target、component 与 package 去重取值，\
             同时下发平台组/组件组预设、滚动通道与压缩格式白名单。\
             目标矩阵为空时（尚未同步任何快照）平台候选回落到内置白名单，\
             此时响应中的 platformsSource 为 builtin。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupCatalogView")))),
            )],
        )
        .documented(
            "/api/rustup/catalog/client-config",
            get(client_config),
            vec![op(
                HttpMethod::Get,
                "getRustupClientConfig",
                "rustup 快照",
                "查询 rustup 客户端接入配置",
                "按当前请求推断客户端应使用的 RUSTUP_DIST_SERVER 与 RUSTUP_UPDATE_ROOT，\
             并回显服务端写回 manifest 的下载前缀 distServer。推断顺序与 manifest 重写一致：\
             proxy.rustup.client_dist_server → server.public_base_url → 请求头，\
             都未配置时回落到本机地址。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupClientConfigView")))),
            )],
        )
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

/// 由请求头推断对外基地址，与 rustup 代理路由保持一致。
fn inferred_base_url(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let config = state.config();
    rsp_cargo::resolve_public_base_url(
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        config.server.forward_headers,
        header_str(headers, header::HOST),
        header_str(
            headers,
            header::HeaderName::from_static("x-forwarded-proto"),
        ),
        header_str(headers, header::HeaderName::from_static("x-forwarded-host")),
    )
    .ok()
}

/// 读取请求头字符串。
fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn service(state: &AppState) -> Result<RustupCatalogService, ApiError> {
    Ok(RustupCatalogService::new(state.require_database()?.clone()))
}

/// 查询候选值目录：GET /api/rustup/catalog。
async fn catalog(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<RustupCatalogView>>, ApiError> {
    let data = service(&state)?.catalog().await?;
    Ok(Json(ApiResult::ok(
        data,
        current_request_id().into_string(),
    )))
}
