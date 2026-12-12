//! Webhook 视图的 schema。

use super::*;

/// Webhook 订阅视图。
pub(super) fn webhook_endpoint_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("name", string()),
            ("url", string()),
            ("secret", string()),
            ("events", array(integer())),
            ("enabled", boolean()),
            ("description", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "name",
            "url",
            "secret",
            "events",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// Webhook 投递记录视图。
pub(super) fn webhook_delivery_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("endpointId", int64()),
            ("eventType", integer()),
            ("eventKey", string()),
            ("payloadJson", string()),
            ("status", integer()),
            ("attempts", integer()),
            ("lastError", string()),
            ("responseStatus", integer()),
            ("nextRetryAt", date_time()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "endpointId",
            "eventType",
            "eventKey",
            "payloadJson",
            "status",
            "attempts",
            "nextRetryAt",
            "createdAt",
            "updatedAt",
        ],
    )
}
