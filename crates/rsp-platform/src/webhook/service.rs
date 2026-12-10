//! Webhook 域服务：订阅 CRUD、事件入队与投递。
//!
//! 事件入队只写 `webhook_delivery` 行，HTTP 投递由后台循环
//! （`crates/rsp-api/src/background.rs` 的 `spawn_webhook_dispatch`）驱动，
//! 避免把出网请求压在业务流程里。
//!
//! 入队不再每次扫表：启用订阅列表缓存在 [`WebhookSubscriptionCache`]，
//! 订阅增删改时失效，兜底 TTL 见 `WEBHOOK_SUBSCRIPTION_TTL`。

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_infra::entity::{webhook_delivery, webhook_endpoint};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set,
};

use super::cache::{EndpointRule, WebhookSubscriptionCache};
use super::model::{
    CreateWebhookRequest, UpdateWebhookRequest, WebhookDeliveryStatus, WebhookDeliveryView,
    WebhookEndpointView, WebhookEvent, WebhookEventType, encode_events, normalize_description,
    normalize_events, normalize_name, normalize_secret, normalize_url,
};
use super::sign::{
    DELIVERY_HEADER, EVENT_HEADER, SIGNATURE_HEADER, TIMESTAMP_HEADER, signature_header,
};

/// 单次投递的默认超时。
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// 单轮最多投递的记录数。
pub const DEFAULT_BATCH_SIZE: u64 = 32;
/// 默认重试退避基数。
pub const DEFAULT_RETRY_BACKOFF_MS: u64 = 30_000;
/// 单次加载订阅规则的最大条数。
///
/// 订阅表异常膨胀时按 ID 顺序截断并记 warn，避免把整表读进进程内存。
pub const MAX_SUBSCRIPTION_ROWS: u64 = 500;

/// 构造带统一超时的共享 HTTP 客户端。
///
/// reqwest 只在 TLS 后端初始化失败时返回 Err；此处回退到默认客户端，
/// 避免投递路径因构造失败而 panic（AGENTS §6 禁止运行时 expect）。
fn build_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Webhook 域服务。
#[derive(Debug, Clone)]
pub struct WebhookService {
    db: DatabaseConnection,
    timeout: Duration,
    max_attempts: i32,
    retry_backoff_ms: i64,
    subscriptions: Arc<WebhookSubscriptionCache>,
    /// 复用的 HTTP 客户端：投递端点是短请求，按服务实例共享连接池与 DNS 状态。
    client: reqwest::Client,
}

impl WebhookService {
    /// 由数据库连接构造，使用默认超时与重试次数。
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS),
            max_attempts: 5,
            retry_backoff_ms: i64::try_from(DEFAULT_RETRY_BACKOFF_MS).unwrap_or(30_000),
            subscriptions: WebhookSubscriptionCache::new(),
            client: build_client(Duration::from_millis(DEFAULT_TIMEOUT_MS)),
        }
    }

    /// 注入共享的订阅缓存，使同一进程内的入队方复用同一份快照。
    ///
    /// 不注入时每个服务实例自带一份缓存，但缓存失效只在本实例内可见，
    /// 因此生产装配应通过 `AppState` 注入同一实例。
    #[must_use]
    pub fn with_subscriptions(mut self, subscriptions: Arc<WebhookSubscriptionCache>) -> Self {
        self.subscriptions = subscriptions;
        self
    }

    /// 订阅缓存，供管理端改动后由外部统一失效。
    pub fn subscriptions(&self) -> &Arc<WebhookSubscriptionCache> {
        &self.subscriptions
    }

    /// 覆盖投递超时、最大尝试次数与退避基数；0 或非法值回退默认。
    #[must_use]
    pub fn with_dispatch_policy(
        mut self,
        timeout_ms: u64,
        max_attempts: u32,
        retry_backoff_ms: u64,
    ) -> Self {
        self.timeout = Duration::from_millis(if timeout_ms == 0 {
            DEFAULT_TIMEOUT_MS
        } else {
            timeout_ms
        });
        self.max_attempts = i32::try_from(max_attempts).unwrap_or(5).max(1);
        let backoff = if retry_backoff_ms == 0 {
            DEFAULT_RETRY_BACKOFF_MS
        } else {
            retry_backoff_ms
        };
        self.retry_backoff_ms = i64::try_from(backoff).unwrap_or(i64::MAX);
        // 投递超时改变时必须重建客户端，否则连接层仍沿用旧超时。
        self.client = build_client(self.timeout);
        self
    }

    /// 分页列出订阅，按 ID 升序。
    pub async fn list(
        &self,
        page: u64,
        size: u64,
    ) -> Result<PageResult<WebhookEndpointView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = webhook_endpoint::Entity::find()
            .order_by_asc(webhook_endpoint::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(WebhookEndpointView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 创建订阅。
    pub async fn create(
        &self,
        request: CreateWebhookRequest,
    ) -> Result<WebhookEndpointView, AppError> {
        let name = normalize_name(&request.name)?;
        let url = normalize_url(&request.url)?;
        let secret = normalize_secret(&request.secret)?;
        let events = normalize_events(&request.events)?;
        let description = normalize_description(request.description.as_deref())?;
        self.ensure_url_unique(&url, None).await?;

        let now = Utc::now().fixed_offset();
        let active = webhook_endpoint::ActiveModel {
            name: Set(name),
            url: Set(url),
            secret: Set(secret),
            events_json: Set(encode_events(&events)),
            enabled: Set(request.enabled),
            description: Set(description),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let model = active.insert(&self.db).await.map_err(map_db_error)?;
        self.subscriptions.invalidate();
        Ok(WebhookEndpointView::from_model(&model))
    }

    /// 读取单个订阅。
    pub async fn get(&self, endpoint_id: i64) -> Result<WebhookEndpointView, AppError> {
        let model = self.require_endpoint(endpoint_id).await?;
        Ok(WebhookEndpointView::from_model(&model))
    }

    /// 更新订阅；`secret` 省略时保持原值。
    pub async fn update(
        &self,
        endpoint_id: i64,
        request: UpdateWebhookRequest,
    ) -> Result<WebhookEndpointView, AppError> {
        let existing = self.require_endpoint(endpoint_id).await?;
        let name = normalize_name(&request.name)?;
        let url = normalize_url(&request.url)?;
        let events = normalize_events(&request.events)?;
        let description = normalize_description(request.description.as_deref())?;
        self.ensure_url_unique(&url, Some(endpoint_id)).await?;
        let secret = match request.secret.as_deref() {
            Some(raw) => Some(normalize_secret(raw)?),
            None => None,
        };

        let mut active: webhook_endpoint::ActiveModel = existing.into();
        active.name = Set(name);
        active.url = Set(url);
        active.events_json = Set(encode_events(&events));
        active.enabled = Set(request.enabled);
        active.description = Set(description);
        active.updated_at = Set(Utc::now().fixed_offset());
        if let Some(secret) = secret {
            active.secret = Set(secret);
        }
        let model = active.update(&self.db).await.map_err(map_db_error)?;
        self.subscriptions.invalidate();
        Ok(WebhookEndpointView::from_model(&model))
    }

    /// 删除订阅，同时删除其投递记录。
    pub async fn delete(&self, endpoint_id: i64) -> Result<(), AppError> {
        self.require_endpoint(endpoint_id).await?;
        webhook_delivery::Entity::delete_many()
            .filter(webhook_delivery::Column::EndpointId.eq(endpoint_id))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        webhook_endpoint::Entity::delete_by_id(endpoint_id)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        self.subscriptions.invalidate();
        Ok(())
    }

    /// 分页列出某个订阅的投递记录，按 ID 倒序。
    pub async fn list_deliveries(
        &self,
        endpoint_id: i64,
        page: u64,
        size: u64,
    ) -> Result<PageResult<WebhookDeliveryView>, AppError> {
        self.require_endpoint(endpoint_id).await?;
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = webhook_delivery::Entity::find()
            .filter(webhook_delivery::Column::EndpointId.eq(endpoint_id))
            .order_by_desc(webhook_delivery::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(WebhookDeliveryView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 把事件入队到所有订阅了该事件且启用的订阅；返回入队条数。
    ///
    /// 订阅列表来自进程内缓存（失效与兜底 TTL 见 [`WebhookSubscriptionCache`]），
    /// 单条语句批量写入投递记录，避免每个事件一次全表查询加 N 次往返。
    ///
    /// 入队失败只记日志不影响主流程：Webhook 属于旁路通知，
    /// 不能因为通知失败而让发布、yank 等业务操作回滚。
    pub async fn enqueue(&self, event: WebhookEvent) -> usize {
        let rules = match self.active_rules().await {
            Some(rules) => rules,
            None => return 0,
        };
        let target: Vec<&EndpointRule> = rules
            .iter()
            .filter(|rule| rule.subscribes(event.event_type.code()))
            .collect();
        if target.is_empty() {
            return 0;
        }

        let payload_json = match serde_json::to_string(&event.payload) {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(error = %error, event = event.event_type.as_str(), "序列化 Webhook 事件失败");
                return 0;
            }
        };

        let now = Utc::now().fixed_offset();
        let rows: Vec<webhook_delivery::ActiveModel> = target
            .iter()
            .map(|rule| webhook_delivery::ActiveModel {
                endpoint_id: Set(rule.id),
                event_type: Set(event.event_type.code()),
                event_key: Set(event.event_key.clone()),
                payload_json: Set(payload_json.clone()),
                status: Set(WebhookDeliveryStatus::Pending.code()),
                attempts: Set(0),
                last_error: Set(None),
                response_status: Set(None),
                next_retry_at: Set(now),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            })
            .collect();
        let queued = rows.len();
        match webhook_delivery::Entity::insert_many(rows)
            .exec(&self.db)
            .await
        {
            Ok(_) => queued,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    event = event.event_type.as_str(),
                    queued,
                    "Webhook 事件批量入队失败"
                );
                0
            }
        }
    }

    /// 读取启用订阅的入队规则，命中缓存时不再访问数据库。
    ///
    /// 加载失败返回 None（入队按 0 处理）：Webhook 是旁路通知，
    /// 读不到订阅不应把错误带给业务请求。
    async fn active_rules(&self) -> Option<Arc<Vec<EndpointRule>>> {
        if let Some(rules) = self.subscriptions.snapshot() {
            return Some(rules);
        }
        let generation = self.subscriptions.generation();
        // 多取一行用于判断是否超限，超限只截断并告警，不阻断入队。
        let rows = match webhook_endpoint::Entity::find()
            .filter(webhook_endpoint::Column::Enabled.eq(true))
            .order_by_asc(webhook_endpoint::Column::Id)
            .limit(MAX_SUBSCRIPTION_ROWS + 1)
            .all(&self.db)
            .await
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(error = %error, "读取 Webhook 订阅失败");
                return None;
            }
        };
        if rows.len() as u64 > MAX_SUBSCRIPTION_ROWS {
            tracing::warn!(
                limit = MAX_SUBSCRIPTION_ROWS,
                "启用的 Webhook 订阅数超过上限，超出部分不会收到事件"
            );
        }
        let rules: Vec<EndpointRule> = rows
            .iter()
            .take(MAX_SUBSCRIPTION_ROWS as usize)
            .map(EndpointRule::from_model)
            .collect();
        let rules = Arc::new(rules);
        self.subscriptions
            .store_if_current(generation, Arc::clone(&rules));
        Some(rules)
    }

    /// 投递一轮到期记录，返回本轮成功条数。
    ///
    /// 到期条件：`status = Pending` 且 `next_retry_at <= now`；
    /// 单轮最多取 `DEFAULT_BATCH_SIZE` 条，避免长时间占用后台循环。
    pub async fn dispatch_pending(&self) -> Result<usize, AppError> {
        let now = Utc::now().fixed_offset();
        let pending = webhook_delivery::Entity::find()
            .filter(webhook_delivery::Column::Status.eq(WebhookDeliveryStatus::Pending.code()))
            .filter(webhook_delivery::Column::NextRetryAt.lte(now))
            .order_by_asc(webhook_delivery::Column::NextRetryAt)
            .order_by_asc(webhook_delivery::Column::Id)
            .limit(DEFAULT_BATCH_SIZE)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        if pending.is_empty() {
            return Ok(0);
        }

        let mut succeeded = 0usize;
        for delivery in pending {
            if self.deliver(&delivery).await? {
                succeeded += 1;
            }
        }
        Ok(succeeded)
    }

    /// 投递单条记录并回写状态；返回是否成功。
    async fn deliver(&self, delivery: &webhook_delivery::Model) -> Result<bool, AppError> {
        let endpoint = webhook_endpoint::Entity::find_by_id(delivery.endpoint_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let Some(endpoint) = endpoint else {
            // 订阅已删除，记录一并作废。
            webhook_delivery::Entity::delete_by_id(delivery.id)
                .exec(&self.db)
                .await
                .map_err(map_db_error)?;
            return Ok(false);
        };
        if !endpoint.enabled {
            // 订阅被停用：保留记录但停止重试，恢复启用后可重新入队。
            self.finish(
                delivery,
                WebhookDeliveryStatus::Failed,
                Some("订阅已停用"),
                None,
            )
            .await?;
            return Ok(false);
        }

        let event_name = WebhookEventType::from_code(delivery.event_type)
            .map(WebhookEventType::as_str)
            .unwrap_or("unknown");
        let timestamp = Utc::now().timestamp().to_string();
        let signature = signature_header(&endpoint.secret, &timestamp, &delivery.payload_json);

        let response = self
            .client
            .post(&endpoint.url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(EVENT_HEADER, event_name)
            .header(DELIVERY_HEADER, delivery.id.to_string())
            .header(TIMESTAMP_HEADER, &timestamp)
            .header(SIGNATURE_HEADER, signature)
            .body(delivery.payload_json.clone())
            .send()
            .await;

        match response {
            Ok(response) if response.status().is_success() => {
                let status = i32::from(response.status().as_u16());
                self.finish(
                    delivery,
                    WebhookDeliveryStatus::Succeeded,
                    None,
                    Some(status),
                )
                .await?;
                Ok(true)
            }
            Ok(response) => {
                let status = i32::from(response.status().as_u16());
                let reason = format!("上游返回 HTTP {}", response.status().as_u16());
                self.retry_or_fail(delivery, Some(status), &reason).await?;
                Ok(false)
            }
            Err(error) => {
                let reason = format!("请求失败: {error}");
                self.retry_or_fail(delivery, None, &reason).await?;
                Ok(false)
            }
        }
    }

    /// 失败后按尝试次数决定重试或终止。
    async fn retry_or_fail(
        &self,
        delivery: &webhook_delivery::Model,
        response_status: Option<i32>,
        reason: &str,
    ) -> Result<(), AppError> {
        let attempts = delivery.attempts.saturating_add(1);
        if attempts >= self.max_attempts {
            self.finish(
                delivery,
                WebhookDeliveryStatus::Failed,
                Some(reason),
                response_status,
            )
            .await
        } else {
            let delay_ms = self.retry_backoff_ms.saturating_mul(i64::from(attempts));
            let next_retry_at = Utc::now() + chrono::Duration::milliseconds(delay_ms);
            let mut active: webhook_delivery::ActiveModel = delivery.clone().into();
            active.status = Set(WebhookDeliveryStatus::Pending.code());
            active.attempts = Set(attempts);
            active.last_error = Set(Some(truncate_reason(reason)));
            active.response_status = Set(response_status);
            active.next_retry_at = Set(next_retry_at.fixed_offset());
            active.updated_at = Set(Utc::now().fixed_offset());
            active.update(&self.db).await.map_err(map_db_error)?;
            Ok(())
        }
    }

    /// 写入终态。
    async fn finish(
        &self,
        delivery: &webhook_delivery::Model,
        status: WebhookDeliveryStatus,
        reason: Option<&str>,
        response_status: Option<i32>,
    ) -> Result<(), AppError> {
        // attempts 记录「已尝试投递次数」，成功与终止都算一次尝试：
        // retry_or_fail 判定达到上限后交给 finish 时传入的仍是同一条原始记录，
        // 因此这里统一 +1 与重试路径的计数口径一致，不会重复累加。
        let attempts = delivery.attempts.saturating_add(1);
        let mut active: webhook_delivery::ActiveModel = delivery.clone().into();
        active.status = Set(status.code());
        active.attempts = Set(attempts);
        active.last_error = Set(reason.map(truncate_reason));
        active.response_status = Set(response_status);
        active.updated_at = Set(Utc::now().fixed_offset());
        active.update(&self.db).await.map_err(map_db_error)?;
        Ok(())
    }

    /// 按 ID 读取订阅，不存在时返回 WEBHOOK_NOT_FOUND。
    async fn require_endpoint(
        &self,
        endpoint_id: i64,
    ) -> Result<webhook_endpoint::Model, AppError> {
        webhook_endpoint::Entity::find_by_id(endpoint_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::with_message(ErrorCode::WebhookNotFound, "Webhook 订阅不存在"))
    }

    /// 回调地址唯一性校验。
    async fn ensure_url_unique(&self, url: &str, exclude: Option<i64>) -> Result<(), AppError> {
        let mut query = webhook_endpoint::Entity::find()
            .filter(webhook_endpoint::Column::Url.eq(url.to_owned()));
        if let Some(endpoint_id) = exclude {
            query = query.filter(webhook_endpoint::Column::Id.ne(endpoint_id));
        }
        if query.one(&self.db).await.map_err(map_db_error)?.is_some() {
            return Err(AppError::with_message(
                ErrorCode::WebhookUrlExists,
                format!("回调地址已存在: {url}"),
            ));
        }
        Ok(())
    }
}

/// 截断失败原因到数据库列长度。
fn truncate_reason(reason: &str) -> String {
    const LIMIT: usize = 2000;
    if reason.chars().count() <= LIMIT {
        return reason.to_owned();
    }
    reason.chars().take(LIMIT).collect()
}

/// 判断时间是否已到期。
pub fn is_due(next_retry_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    next_retry_at <= now
}

/// 把数据库错误转换成统一错误。
fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "Webhook 数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
