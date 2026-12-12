//! Webhook 管理接口：事件订阅 CRUD 与投递记录查询。
//!
//! 订阅、更新与删除只改配置，实际投递由后台循环 `spawn_webhook_dispatch` 完成；
//! 每次投递携带 `X-RSP-Signature: sha256=<hex>`，签名为 `HMAC-SHA256(secret, timestamp + "." + body)`。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use rsp_common::{ApiResult, PageResult};
use rsp_platform::{
    CreateWebhookRequest, UpdateWebhookRequest, WebhookDeliveryView, WebhookEndpointView,
    WebhookService,
};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, boolean, int64, integer, json_body, obj, ok, ok_page_of, op, path_id, query_param,
    reference, string, with_ok,
};
use crate::routes::repository::PageQuery;
use crate::state::AppState;

/// 组装 Webhook 路由。
pub fn routes() -> DocumentedRoutes {
    let create_body = obj(
        &[
            ("name", string()),
            ("url", string()),
            ("secret", string()),
            ("events", array(integer())),
            ("description", string()),
            ("enabled", boolean()),
        ],
        &["name", "url", "secret", "events"],
    );
    let update_body = obj(
        &[
            ("name", string()),
            ("url", string()),
            ("secret", string()),
            ("events", array(integer())),
            ("description", string()),
            ("enabled", boolean()),
        ],
        &["name", "url", "events", "enabled"],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/webhooks",
            get(list).post(create),
            vec![
                op(
                    HttpMethod::Get,
                    "listWebhooks",
                    "Webhook",
                    "分页查询 Webhook 订阅",
                    "按创建顺序返回订阅；`secret` 一律以掩码返回。",
                    vec![
                        query_param("page", "页码，从 1 开始，默认 1", int64()),
                        query_param("size", "每页数量，默认 20，上限 100", int64()),
                    ],
                    None,
                    with_ok(ok_page_of(reference("WebhookEndpointView"))),
                ),
                op(
                    HttpMethod::Post,
                    "createWebhook",
                    "Webhook",
                    "创建 Webhook 订阅",
                    "`url` 必须是 http/https 绝对地址且全局唯一；`secret` 长度 16–256，用于 HMAC-SHA256 签名；`events` 取 1 crate.published、2 crate.yanked、3 crate.unyanked、4 owner.added、5 owner.removed，最多 16 项。",
                    vec![],
                    Some(json_body(create_body, true)),
                    with_ok(ok(Some(reference("WebhookEndpointView")))),
                ),
            ],
        )
        .documented(
            "/api/webhooks/{webhook_id}",
            get(detail).patch(update).delete(delete_webhook),
            vec![
                op(
                    HttpMethod::Get,
                    "getWebhook",
                    "Webhook",
                    "查询 Webhook 订阅详情",
                    "返回订阅配置，`secret` 以掩码返回。",
                    vec![path_id("webhook_id", "Webhook 订阅 ID")],
                    None,
                    with_ok(ok(Some(reference("WebhookEndpointView")))),
                ),
                op(
                    HttpMethod::Patch,
                    "updateWebhook",
                    "Webhook",
                    "更新 Webhook 订阅",
                    "全量覆盖式更新；`secret` 省略或为 null 时保持原密钥不变。",
                    vec![path_id("webhook_id", "Webhook 订阅 ID")],
                    Some(json_body(update_body, true)),
                    with_ok(ok(Some(reference("WebhookEndpointView")))),
                ),
                op(
                    HttpMethod::Delete,
                    "deleteWebhook",
                    "Webhook",
                    "删除 Webhook 订阅",
                    "同时删除该订阅下的全部投递记录。",
                    vec![path_id("webhook_id", "Webhook 订阅 ID")],
                    None,
                    with_ok(ok(Some(string()))),
                ),
            ],
        )
        .documented(
            "/api/webhooks/{webhook_id}/deliveries",
            get(list_deliveries),
            vec![op(
                HttpMethod::Get,
                "listWebhookDeliveries",
                "Webhook",
                "分页查询投递记录",
                "按投递记录 ID 倒序返回；`status` 取 1 待投递、2 投递中、3 成功、4 失败。",
                vec![
                    path_id("webhook_id", "Webhook 订阅 ID"),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page_of(reference("WebhookDeliveryView"))),
            )],
        )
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
