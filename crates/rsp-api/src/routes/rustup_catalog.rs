//! rustup 全域候选值目录路由。
//!
//! 供同步任务的目标平台/组件下拉与导出的预设选择使用。

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use rsp_common::ApiResult;
use rsp_rustup::{RustupCatalogService, RustupCatalogView};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{ok, op, reference, with_ok};
use crate::state::AppState;

/// 组装候选值目录路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new().documented(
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
