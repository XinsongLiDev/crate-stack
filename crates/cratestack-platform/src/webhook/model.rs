//! Webhook 域模型：事件类型、投递状态与请求/响应 DTO。
//!
//! 稳定 `int code` 见 `docs/protocols/enums.md`。

use chrono::{DateTime, Utc};
use cratestack_common::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

/// 订阅名称最大长度。
pub const NAME_MAX_LEN: usize = 128;
/// 回调地址最大长度。
pub const URL_MAX_LEN: usize = 2048;
/// 签名密钥最小长度。
pub const SECRET_MIN_LEN: usize = 16;
/// 签名密钥最大长度。
pub const SECRET_MAX_LEN: usize = 256;
/// 订阅说明最大长度。
pub const DESCRIPTION_MAX_LEN: usize = 1024;
/// 单个订阅最多可订阅的事件数。
pub const EVENTS_MAX: usize = 16;
/// 事件业务键最大长度。
pub const EVENT_KEY_MAX_LEN: usize = 512;
/// 事件负载最大字节数。
pub const PAYLOAD_MAX_BYTES: usize = 65_536;
/// 密钥在响应中的掩码。
pub const SECRET_MASK: &str = "********";

/// Webhook 事件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
#[non_exhaustive]
pub enum WebhookEventType {
    /// crate 发布。
    CratePublished = 1,
    /// crate 版本被 yank。
    CrateYanked = 2,
    /// crate 版本被 unyank。
    CrateUnyanked = 3,
    /// crate owner 新增。
    OwnerAdded = 4,
    /// crate owner 移除。
    OwnerRemoved = 5,
}

impl WebhookEventType {
    /// 全部事件类型，顺序与文档一致。
    pub const ALL: &'static [Self] = &[
        Self::CratePublished,
        Self::CrateYanked,
        Self::CrateUnyanked,
        Self::OwnerAdded,
        Self::OwnerRemoved,
    ];

    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 事件名称，用于 `X-CrateStack-Event` 请求头与文档。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CratePublished => "crate.published",
            Self::CrateYanked => "crate.yanked",
            Self::CrateUnyanked => "crate.unyanked",
            Self::OwnerAdded => "owner.added",
            Self::OwnerRemoved => "owner.removed",
        }
    }

    /// 事件中文名称。
    pub const fn label(self) -> &'static str {
        match self {
            Self::CratePublished => "crate 发布",
            Self::CrateYanked => "crate 版本 yank",
            Self::CrateUnyanked => "crate 版本 unyank",
            Self::OwnerAdded => "crate owner 新增",
            Self::OwnerRemoved => "crate owner 移除",
        }
    }

    /// 按稳定协议值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        Self::ALL
            .iter()
            .copied()
            .find(|item| item.code() == code)
            .ok_or_else(|| {
                AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("未知 Webhook 事件类型 code: {code}"),
                )
            })
    }
}

/// Webhook 投递状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum WebhookDeliveryStatus {
    /// 等待投递。
    Pending = 1,
    /// 投递中。
    Delivering = 2,
    /// 投递成功。
    Succeeded = 3,
    /// 投递失败且不再重试。
    Failed = 4,
}

impl WebhookDeliveryStatus {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 按稳定协议值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::Pending),
            2 => Ok(Self::Delivering),
            3 => Ok(Self::Succeeded),
            4 => Ok(Self::Failed),
            _ => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知 Webhook 投递状态 code: {code}"),
            )),
        }
    }
}

/// 创建订阅请求。
#[derive(Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateWebhookRequest {
    /// 订阅名称。
    pub name: String,
    /// 回调地址，必须是绝对 http(s) URL。
    pub url: String,
    /// HMAC-SHA256 签名密钥。
    pub secret: String,
    /// 订阅的事件类型 code 数组。
    pub events: Vec<i32>,
    /// 订阅说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 是否启用，默认 true。
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

impl std::fmt::Debug for CreateWebhookRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CreateWebhookRequest")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("secret", &"<redacted>")
            .field("events", &self.events)
            .field("description", &self.description)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// 更新订阅请求；`secret` 省略表示保持原值。
#[derive(Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateWebhookRequest {
    /// 订阅名称。
    pub name: String,
    /// 回调地址。
    pub url: String,
    /// 新签名密钥，省略表示不变。
    #[serde(default)]
    pub secret: Option<String>,
    /// 订阅的事件类型 code 数组。
    pub events: Vec<i32>,
    /// 订阅说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 是否启用。
    pub enabled: bool,
}

impl std::fmt::Debug for UpdateWebhookRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UpdateWebhookRequest")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .field("events", &self.events)
            .field("description", &self.description)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// 是否启用默认值。
fn default_enabled() -> bool {
    true
}

/// 订阅视图；响应中密钥一律掩码。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct WebhookEndpointView {
    /// 主键 ID。
    pub id: i64,
    /// 订阅名称。
    pub name: String,
    /// 回调地址。
    pub url: String,
    /// 掩码后的签名密钥。
    pub secret: String,
    /// 订阅的事件类型 code 数组。
    pub events: Vec<i32>,
    /// 是否启用。
    pub enabled: bool,
    /// 订阅说明。
    pub description: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

impl WebhookEndpointView {
    /// 由数据库模型构造视图。
    pub fn from_model(model: &cratestack_infra::entity::webhook_endpoint::Model) -> Self {
        Self {
            id: model.id,
            name: model.name.clone(),
            url: model.url.clone(),
            secret: SECRET_MASK.to_owned(),
            events: decode_events(&model.events_json),
            enabled: model.enabled,
            description: model.description.clone(),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// 投递记录视图。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct WebhookDeliveryView {
    /// 主键 ID。
    pub id: i64,
    /// 所属订阅 ID。
    pub endpoint_id: i64,
    /// 事件类型 code。
    pub event_type: i32,
    /// 事件业务键。
    pub event_key: String,
    /// 事件负载 JSON 文本。
    pub payload_json: String,
    /// 投递状态 code。
    pub status: i32,
    /// 已尝试次数。
    pub attempts: i32,
    /// 最近一次失败原因。
    pub last_error: Option<String>,
    /// 上游返回的 HTTP 状态码。
    pub response_status: Option<i32>,
    /// 下次重试时间。
    pub next_retry_at: DateTime<Utc>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

impl WebhookDeliveryView {
    /// 由数据库模型构造视图。
    pub fn from_model(model: &cratestack_infra::entity::webhook_delivery::Model) -> Self {
        Self {
            id: model.id,
            endpoint_id: model.endpoint_id,
            event_type: model.event_type,
            event_key: model.event_key.clone(),
            payload_json: model.payload_json.clone(),
            status: model.status,
            attempts: model.attempts,
            last_error: model.last_error.clone(),
            response_status: model.response_status,
            next_retry_at: model.next_retry_at.with_timezone(&Utc),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// 待投递事件。
#[derive(Debug, Clone)]
pub struct WebhookEvent {
    /// 事件类型。
    pub event_type: WebhookEventType,
    /// 事件业务键，用于排查与去重。
    pub event_key: String,
    /// 事件负载。
    pub payload: serde_json::Value,
}

impl WebhookEvent {
    /// 构造事件；业务键超长时截断，负载超限时返回错误。
    pub fn new(
        event_type: WebhookEventType,
        event_key: impl Into<String>,
        payload: serde_json::Value,
    ) -> Result<Self, AppError> {
        let mut event_key = event_key.into();
        if event_key.len() > EVENT_KEY_MAX_LEN {
            event_key.truncate(EVENT_KEY_MAX_LEN);
        }
        let encoded = serde_json::to_string(&payload)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        if encoded.len() > PAYLOAD_MAX_BYTES {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "Webhook 事件负载超过 65536 字节",
            ));
        }
        Ok(Self {
            event_type,
            event_key,
            payload,
        })
    }
}

/// 解析存储的事件类型数组；非法项直接忽略。
pub fn decode_events(raw: &str) -> Vec<i32> {
    serde_json::from_str::<Vec<i32>>(raw).unwrap_or_default()
}

/// 编码事件类型数组。
pub fn encode_events(events: &[i32]) -> String {
    serde_json::to_string(events).unwrap_or_else(|_| "[]".to_owned())
}

/// 规整订阅名称。
pub fn normalize_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("订阅名称必须为 1-{NAME_MAX_LEN} 个字符"),
        ));
    }
    Ok(name.to_owned())
}

/// 规整回调地址：必须是绝对 http(s) URL。
pub fn normalize_url(raw: &str) -> Result<String, AppError> {
    let url = raw.trim();
    if url.is_empty() || url.len() > URL_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("回调地址必须为 1-{URL_MAX_LEN} 个字符的绝对 http(s) URL"),
        ));
    }
    let parsed = url::Url::parse(url).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("回调地址不合法: {error}"),
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "回调地址必须以 http:// 或 https:// 开头",
        ));
    }
    if parsed.host_str().is_none() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "回调地址缺少主机名",
        ));
    }
    Ok(parsed.to_string())
}

/// 规整签名密钥。
pub fn normalize_secret(raw: &str) -> Result<String, AppError> {
    let secret = raw.trim();
    if secret.len() < SECRET_MIN_LEN || secret.len() > SECRET_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("签名密钥必须为 {SECRET_MIN_LEN}-{SECRET_MAX_LEN} 个字符"),
        ));
    }
    Ok(secret.to_owned())
}

/// 规整说明。
pub fn normalize_description(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(text) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > DESCRIPTION_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("订阅说明不能超过 {DESCRIPTION_MAX_LEN} 个字符"),
        ));
    }
    Ok(Some(text.to_owned()))
}

/// 规整事件类型数组：去重、排序、校验非空与上限。
pub fn normalize_events(events: &[i32]) -> Result<Vec<i32>, AppError> {
    if events.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "至少需要订阅一个事件类型",
        ));
    }
    if events.len() > EVENTS_MAX {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("单个订阅最多可订阅 {EVENTS_MAX} 个事件类型"),
        ));
    }
    let mut normalized = Vec::with_capacity(events.len());
    for code in events {
        WebhookEventType::from_code(*code)?;
        if !normalized.contains(code) {
            normalized.push(*code);
        }
    }
    normalized.sort_unstable();
    Ok(normalized)
}
