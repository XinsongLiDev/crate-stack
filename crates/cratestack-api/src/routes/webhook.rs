//! Webhook 管理接口：事件订阅 CRUD 与投递记录查询。
//!
//! 订阅、更新与删除只改配置，实际投递由后台循环 `spawn_webhook_dispatch` 完成；
//! 每次投递携带 `X-CrateStack-Signature: sha256=<hex>`，签名为 `HMAC-SHA256(secret, timestamp + "." + body)`。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use cratestack_common::{ApiResult, PageResult};
use cratestack_platform::{
    CreateWebhookRequest, UpdateWebhookRequest, WebhookDeliveryView, WebhookEndpointView,
    WebhookService,
};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiOk, ApiPage, ApiString};
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装 Webhook 路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list, create))
        .utoipa(routes!(detail, update, delete_webhook))
        .utoipa(routes!(list_deliveries))
}

/// 构造 Webhook 服务，注入配置中的投递策略。
fn service(state: &AppState) -> Result<WebhookService, ApiError> {
    let database = state.require_database().map_err(ApiError::from)?;
    let config = state.config();
    Ok(WebhookService::new(database.clone())
        .with_dispatch_policy(
            config.webhook.timeout_ms,
            config.webhook.max_attempts,
            config.webhook.retry_backoff_ms,
        )
        .with_subscriptions(Arc::clone(state.webhook_subscriptions())))
}

/// `GET /api/webhooks`。
#[utoipa::path(
    get,
    path = "/api/webhooks",
    operation_id = "listWebhooks",
    tag = "Webhook",
    summary = "分页查询 Webhook 订阅",
    description = "按创建顺序返回订阅；`secret` 一律以掩码返回。",
    params(
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<WebhookEndpointView>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<WebhookEndpointView>>>, ApiError> {
    let (page, size) = query.normalized();
    let view = service(&state)?
        .list(page, size)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `POST /api/webhooks`。
#[utoipa::path(
    post,
    path = "/api/webhooks",
    operation_id = "createWebhook",
    tag = "Webhook",
    summary = "创建 Webhook 订阅",
    description = "`url` 必须是 http/https 绝对地址且全局唯一；`secret` 长度 16–256，用于 HMAC-SHA256 签名；`events` 取 1 crate.published、2 crate.yanked、3 crate.unyanked、4 owner.added、5 owner.removed，最多 16 项。",
    request_body = CreateWebhookRequest,
    responses(ApiOk<WebhookEndpointView>)
)]
async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateWebhookRequest>,
) -> Result<Json<ApiResult<WebhookEndpointView>>, ApiError> {
    let view = service(&state)?
        .create(request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `GET /api/webhooks/{webhook_id}`。
#[utoipa::path(
    get,
    path = "/api/webhooks/{webhook_id}",
    operation_id = "getWebhook",
    tag = "Webhook",
    summary = "查询 Webhook 订阅详情",
    description = "返回订阅配置，`secret` 以掩码返回。",
    params(
        ("webhook_id" = i64, Path, description = "Webhook 订阅 ID"),
    ),
    responses(ApiOk<WebhookEndpointView>)
)]
async fn detail(
    State(state): State<Arc<AppState>>,
    Path(webhook_id): Path<i64>,
) -> Result<Json<ApiResult<WebhookEndpointView>>, ApiError> {
    let view = service(&state)?
        .get(webhook_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `PATCH /api/webhooks/{webhook_id}`。
#[utoipa::path(
    patch,
    path = "/api/webhooks/{webhook_id}",
    operation_id = "updateWebhook",
    tag = "Webhook",
    summary = "更新 Webhook 订阅",
    description = "全量覆盖式更新；`secret` 省略或为 null 时保持原密钥不变。",
    params(
        ("webhook_id" = i64, Path, description = "Webhook 订阅 ID"),
    ),
    request_body = UpdateWebhookRequest,
    responses(ApiOk<WebhookEndpointView>)
)]
async fn update(
    State(state): State<Arc<AppState>>,
    Path(webhook_id): Path<i64>,
    Json(request): Json<UpdateWebhookRequest>,
) -> Result<Json<ApiResult<WebhookEndpointView>>, ApiError> {
    let view = service(&state)?
        .update(webhook_id, request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// `DELETE /api/webhooks/{webhook_id}`。
#[utoipa::path(
    delete,
    path = "/api/webhooks/{webhook_id}",
    operation_id = "deleteWebhook",
    tag = "Webhook",
    summary = "删除 Webhook 订阅",
    description = "同时删除该订阅下的全部投递记录。",
    params(
        ("webhook_id" = i64, Path, description = "Webhook 订阅 ID"),
    ),
    responses(ApiString)
)]
async fn delete_webhook(
    State(state): State<Arc<AppState>>,
    Path(webhook_id): Path<i64>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    service(&state)?
        .delete(webhook_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "Webhook 订阅已删除".to_owned(),
        current_request_id().into_string(),
    )))
}

/// `GET /api/webhooks/{webhook_id}/deliveries`。
#[utoipa::path(
    get,
    path = "/api/webhooks/{webhook_id}/deliveries",
    operation_id = "listWebhookDeliveries",
    tag = "Webhook",
    summary = "分页查询投递记录",
    description = "按投递记录 ID 倒序返回；`status` 取 1 待投递、2 投递中、3 成功、4 失败。",
    params(
        ("webhook_id" = i64, Path, description = "Webhook 订阅 ID"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<WebhookDeliveryView>)
)]
async fn list_deliveries(
    State(state): State<Arc<AppState>>,
    Path(webhook_id): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Result<Json<ApiResult<PageResult<WebhookDeliveryView>>>, ApiError> {
    let (page, size) = query.normalized();
    let view = service(&state)?
        .list_deliveries(webhook_id, page, size)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
