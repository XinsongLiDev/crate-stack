//! Webhook 域：事件订阅、HMAC-SHA256 签名与投递记录。

pub mod cache;
pub mod model;
pub mod service;
pub mod sign;

pub use cache::{EndpointRule, WEBHOOK_SUBSCRIPTION_TTL, WebhookSubscriptionCache};
pub use model::{
    CreateWebhookRequest, DESCRIPTION_MAX_LEN, EVENT_KEY_MAX_LEN, EVENTS_MAX, NAME_MAX_LEN,
    PAYLOAD_MAX_BYTES, SECRET_MASK, SECRET_MAX_LEN, SECRET_MIN_LEN, URL_MAX_LEN,
    UpdateWebhookRequest, WebhookDeliveryStatus, WebhookDeliveryView, WebhookEndpointView,
    WebhookEvent, WebhookEventType, decode_events, encode_events, normalize_events, normalize_url,
};
pub use service::WebhookService;
pub use sign::{
    DELIVERY_HEADER, EVENT_HEADER, SIGNATURE_HEADER, SIGNATURE_PREFIX, TIMESTAMP_HEADER,
    hmac_sha256_hex, signature_header,
};
