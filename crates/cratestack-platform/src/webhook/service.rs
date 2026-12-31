//! Webhook 域服务：订阅 CRUD、事件入队与投递。
//!
//! 事件入队只写 `webhook_delivery` 行，HTTP 投递由后台循环
//! （`crates/cratestack-api/src/background.rs` 的 `spawn_webhook_dispatch`）驱动，
//! 避免把出网请求压在业务流程里。
//!
//! 入队不再每次扫表：启用订阅列表缓存在 [`WebhookSubscriptionCache`]，
//! 订阅增删改时失效，兜底 TTL 见 `WEBHOOK_SUBSCRIPTION_TTL`。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_infra::entity::{webhook_delivery, webhook_endpoint};
use cratestack_infra::transaction_write;
use futures_util::stream::{self, StreamExt};
use sea_orm::DatabaseBackend;
use sea_orm::sea_query::{Expr, Value};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, FromQueryResult,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set, Statement, TransactionError,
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
/// 单轮最多抢占并投递的记录数。
pub const DEFAULT_BATCH_SIZE: u64 = 32;
/// 默认重试退避基数。
pub const DEFAULT_RETRY_BACKOFF_MS: u64 = 30_000;
/// 单次加载订阅规则的最大条数。
///
/// 订阅表异常膨胀时按 ID 顺序截断并记 warn，避免把整表读进进程内存。
pub const MAX_SUBSCRIPTION_ROWS: u64 = 500;
/// 重试退避基数与单次退避时长的上限（24 小时）。
///
/// 指数退避无上限时，配置稍大就会把 `next_retry_at` 推到几十年之后，
/// 因此基数配置与该次退避时长都夹到本值。
pub const MAX_RETRY_BACKOFF_MS: i64 = 86_400_000;
/// 单轮投递的受控并发上限。
///
/// 一批最多 [`DEFAULT_BATCH_SIZE`] 条，同时最多 8 条出网请求，
/// 避免瞬时打开过多连接或把后台循环拖成长任务。
pub const DELIVERY_CONCURRENCY: usize = 8;
/// 租约在投递超时之外预留的宽限时间（毫秒）。
///
/// 进程崩溃或网络卡住时，租约到期后其他 worker 才能重新抢占，
/// 宽限时间避免正常但慢的投递被并发重复抢走。
const LEASE_GRACE_MS: i64 = 30_000;
/// 订阅停用导致投递被终止时写入的失败原因，重新启用时据此恢复入队。
const DISABLED_REASON: &str = "订阅已停用";

/// 构造共享 HTTP 客户端；失败返回 None 并记录错误。
///
/// 不要求必须成功：reqwest 只在 TLS 后端初始化失败时返回 Err，
/// 此时不能回退到不带超时的 `Client::new()`（AGENTS §6 禁止运行时 expect，
/// 且回退会静默丢掉超时）。每请求超时在发送时用 `RequestBuilder::timeout` 单独指定，
/// 因此这里的客户端只需共享连接池，构造成功与否都不影响超时语义。
fn build_client() -> Option<reqwest::Client> {
    match reqwest::Client::builder()
        .timeout(Duration::from_millis(DEFAULT_TIMEOUT_MS))
        .build()
    {
        Ok(client) => Some(client),
        Err(error) => {
            tracing::error!(error = %error, "构造 Webhook HTTP 客户端失败，投递将按请求失败处理");
            None
        }
    }
}

/// Webhook 域服务。
#[derive(Debug, Clone)]
pub struct WebhookService {
    db: DatabaseConnection,
    timeout: Duration,
    max_attempts: i32,
    retry_backoff_ms: i64,
    subscriptions: Arc<WebhookSubscriptionCache>,
    clock: Clock,
    /// 复用的 HTTP 客户端：投递端点是短请求，按服务实例共享连接池与 DNS 状态。
    /// 构造失败时为 None，投递按请求失败走重试/终止，不静默丢超时。
    client: Option<reqwest::Client>,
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
            clock: Clock::system(),
            client: build_client(),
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
        self.retry_backoff_ms = clamp_retry_backoff(backoff);
        self
    }

    /// 换用指定的时间源，供重试计划与租约过期测试控制时间。
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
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
        let total = paginator
            .num_items()
            .await
            .map_err(|error| map_db_error("统计订阅总数", error))?;
        let rows = paginator
            .fetch_page(page - 1)
            .await
            .map_err(|error| map_db_error("查询订阅分页", error))?;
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

        let now = self.clock.now().fixed_offset();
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
        let model = active
            .insert(&self.db)
            .await
            .map_err(|error| map_db_error("创建订阅", error))?;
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
        let requeue_disabled = !existing.enabled && request.enabled;
        let name = normalize_name(&request.name)?;
        let url = normalize_url(&request.url)?;
        let events = normalize_events(&request.events)?;
        let description = normalize_description(request.description.as_deref())?;
        self.ensure_url_unique(&url, Some(endpoint_id)).await?;
        let secret = match request.secret.as_deref() {
            Some(raw) => Some(normalize_secret(raw)?),
            None => None,
        };

        let now = self.clock.now().fixed_offset();
        let mut active: webhook_endpoint::ActiveModel = existing.into();
        active.name = Set(name);
        active.url = Set(url);
        active.events_json = Set(encode_events(&events));
        active.enabled = Set(request.enabled);
        active.description = Set(description);
        active.updated_at = Set(now);
        if let Some(secret) = secret {
            active.secret = Set(secret);
        }
        let model = transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let model = active
                    .update(txn)
                    .await
                    .map_err(|error| map_db_error("更新订阅", error))?;
                if requeue_disabled {
                    webhook_delivery::Entity::update_many()
                        .col_expr(
                            webhook_delivery::Column::Status,
                            Expr::value(WebhookDeliveryStatus::Pending.code()),
                        )
                        .col_expr(webhook_delivery::Column::Attempts, Expr::value(0))
                        .col_expr(
                            webhook_delivery::Column::LastError,
                            Expr::value(None::<String>),
                        )
                        .col_expr(
                            webhook_delivery::Column::ResponseStatus,
                            Expr::value(None::<i32>),
                        )
                        .col_expr(webhook_delivery::Column::NextRetryAt, Expr::value(now))
                        .col_expr(webhook_delivery::Column::UpdatedAt, Expr::value(now))
                        .col_expr(
                            webhook_delivery::Column::LeaseExpiresAt,
                            Expr::value(None::<DateTime<FixedOffset>>),
                        )
                        .filter(webhook_delivery::Column::EndpointId.eq(model.id))
                        .filter(
                            webhook_delivery::Column::Status
                                .eq(WebhookDeliveryStatus::Failed.code()),
                        )
                        .filter(webhook_delivery::Column::LastError.eq(DISABLED_REASON))
                        .exec(txn)
                        .await
                        .map_err(|error| map_db_error("恢复停用期间失败的投递", error))?;
                }
                Ok::<_, AppError>(model)
            })
        })
        .await
        .map_err(|error| map_txn_error("更新订阅", error))?;
        self.subscriptions.invalidate();
        Ok(WebhookEndpointView::from_model(&model))
    }

    /// 删除订阅，同时删除其投递记录。
    pub async fn delete(&self, endpoint_id: i64) -> Result<(), AppError> {
        self.require_endpoint(endpoint_id).await?;
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                webhook_delivery::Entity::delete_many()
                    .filter(webhook_delivery::Column::EndpointId.eq(endpoint_id))
                    .exec(txn)
                    .await
                    .map_err(|error| map_db_error("删除订阅的投递记录", error))?;
                webhook_endpoint::Entity::delete_by_id(endpoint_id)
                    .exec(txn)
                    .await
                    .map_err(|error| map_db_error("删除订阅", error))?;
                Ok::<_, AppError>(())
            })
        })
        .await
        .map_err(|error| map_txn_error("删除订阅", error))?;
        self.subscriptions.invalidate();
        Ok(())
    }

    /// 清理超过保留期的终态投递记录，返回删除条数。
    ///
    /// 只删除 `Succeeded` / `Failed`，`Pending` 与 `Delivering` 永不清理。
    pub async fn cleanup_expired_deliveries(&self, retention_ms: u64) -> Result<u64, AppError> {
        if retention_ms == 0 {
            return Ok(0);
        }
        let retention = i64::try_from(retention_ms).unwrap_or(i64::MAX);
        let cutoff = self
            .clock
            .now()
            .checked_sub_signed(chrono::Duration::milliseconds(retention))
            .map(|value| value.fixed_offset())
            .unwrap_or(chrono::DateTime::<Utc>::MIN_UTC.fixed_offset());
        let result = webhook_delivery::Entity::delete_many()
            .filter(webhook_delivery::Column::Status.is_in([
                WebhookDeliveryStatus::Succeeded.code(),
                WebhookDeliveryStatus::Failed.code(),
            ]))
            .filter(webhook_delivery::Column::UpdatedAt.lt(cutoff))
            .exec(&self.db)
            .await
            .map_err(|error| map_db_error("清理过期投递记录", error))?;
        Ok(result.rows_affected)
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
        let total = paginator
            .num_items()
            .await
            .map_err(|error| map_db_error("统计投递记录总数", error))?;
        let rows = paginator
            .fetch_page(page - 1)
            .await
            .map_err(|error| map_db_error("查询投递记录分页", error))?;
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

        let now = self.clock.now().fixed_offset();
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
        if u64::try_from(rows.len()).unwrap_or(u64::MAX) > MAX_SUBSCRIPTION_ROWS {
            tracing::warn!(
                limit = MAX_SUBSCRIPTION_ROWS,
                "启用的 Webhook 订阅数超过上限，超出部分不会收到事件"
            );
        }
        let rules: Vec<EndpointRule> = rows
            .iter()
            .take(usize::try_from(MAX_SUBSCRIPTION_ROWS).unwrap_or(usize::MAX))
            .map(EndpointRule::from_model)
            .collect();
        let rules = Arc::new(rules);
        self.subscriptions
            .store_if_current(generation, Arc::clone(&rules));
        Some(rules)
    }

    /// 投递一轮到期记录，返回本轮成功条数。
    ///
    /// 用一条条件 UPDATE 原子抢占：`status = Pending` 且 `next_retry_at <= now`，
    /// 或 `status = Delivering` 且租约已过期（`lease_expires_at` 为空或早于 `now`），
    /// 进程崩溃遗留的租约到期后会被其他 worker 重新抢占。抢占成功后状态置为
    /// `Delivering` 并写入 `lease_expires_at`；单轮最多抢占 `DEFAULT_BATCH_SIZE` 条，
    /// 并发上限 `DELIVERY_CONCURRENCY`。
    pub async fn dispatch_pending(&self) -> Result<usize, AppError> {
        let backend = self.db.get_database_backend();
        let now = self.clock.now();
        let lease_expires_at = now + lease_duration(self.timeout);
        let statement = claim_statement(
            backend,
            now.fixed_offset(),
            lease_expires_at.fixed_offset(),
            DEFAULT_BATCH_SIZE,
        );
        // SQLite 下抢占是一条 UPDATE：用写事务（BEGIN IMMEDIATE）排队等待写锁，
        // 避免导入等长事务持锁期间直接返回 SQLITE_BUSY；PostgreSQL 保持 FOR UPDATE SKIP LOCKED。
        let claimed = if backend == DatabaseBackend::Sqlite {
            transaction_write(&self.db, move |txn| {
                Box::pin(async move {
                    ClaimedDelivery::find_by_statement(statement)
                        .all(txn)
                        .await
                        .map_err(|error| map_db_error("抢占投递记录", error))
                })
            })
            .await
            .map_err(|error| match error {
                sea_orm::TransactionError::Connection(error) => map_db_error("抢占投递记录", error),
                sea_orm::TransactionError::Transaction(error) => error,
            })?
        } else {
            ClaimedDelivery::find_by_statement(statement)
                .all(&self.db)
                .await
                .map_err(|error| map_db_error("抢占投递记录", error))?
        };
        if claimed.is_empty() {
            return Ok(0);
        }

        let endpoints = self.load_endpoints(&claimed).await?;
        let results: Vec<Result<bool, AppError>> = stream::iter(claimed)
            .map(|delivery| {
                let endpoint = endpoints.get(&delivery.endpoint_id).cloned();
                async move { self.deliver(&delivery, endpoint).await }
            })
            .buffer_unordered(DELIVERY_CONCURRENCY)
            .collect()
            .await;

        let mut succeeded = 0usize;
        for result in results {
            if result? {
                succeeded += 1;
            }
        }
        Ok(succeeded)
    }

    /// 一次查询预取本批记录引用的订阅，避免逐条 `find_by_id` 的 N+1 查询。
    async fn load_endpoints(
        &self,
        deliveries: &[ClaimedDelivery],
    ) -> Result<HashMap<i64, webhook_endpoint::Model>, AppError> {
        let ids: Vec<i64> = deliveries
            .iter()
            .map(|delivery| delivery.endpoint_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = webhook_endpoint::Entity::find()
            .filter(webhook_endpoint::Column::Id.is_in(ids))
            .all(&self.db)
            .await
            .map_err(|error| map_db_error("加载订阅", error))?;
        Ok(rows.into_iter().map(|row| (row.id, row)).collect())
    }

    /// 投递单条已抢占的记录并条件回写状态；返回是否成功。
    async fn deliver(
        &self,
        delivery: &ClaimedDelivery,
        endpoint: Option<webhook_endpoint::Model>,
    ) -> Result<bool, AppError> {
        let Some(endpoint) = endpoint else {
            // 订阅已删除，记录一并作废；仍按租约条件清理，避免误删别人重新抢占的记录。
            webhook_delivery::Entity::delete_many()
                .filter(webhook_delivery::Column::Id.eq(delivery.id))
                .filter(
                    webhook_delivery::Column::Status.eq(WebhookDeliveryStatus::Delivering.code()),
                )
                .filter(webhook_delivery::Column::LeaseExpiresAt.eq(delivery.lease_expires_at))
                .exec(&self.db)
                .await
                .map_err(|error| map_db_error("清理孤立投递记录", error))?;
            return Ok(false);
        };
        if !endpoint.enabled {
            // 订阅被停用：保留记录但停止重试，恢复启用后可重新入队。
            self.finish(
                delivery,
                WebhookDeliveryStatus::Failed,
                Some(DISABLED_REASON),
                None,
            )
            .await?;
            return Ok(false);
        }

        let Some(client) = &self.client else {
            self.retry_or_fail(delivery, None, "HTTP 客户端初始化失败")
                .await?;
            return Ok(false);
        };

        let event_name = WebhookEventType::from_code(delivery.event_type)
            .map(WebhookEventType::as_str)
            .unwrap_or("unknown");
        let timestamp = self.clock.now().timestamp().to_string();
        let signature = signature_header(&endpoint.secret, &timestamp, &delivery.payload_json)?;

        let response = client
            .post(&endpoint.url)
            .timeout(self.timeout)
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
                .await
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

    /// 失败后按尝试次数决定重试或终止；只更新仍处于 `Delivering` 的租约持有记录。
    async fn retry_or_fail(
        &self,
        delivery: &ClaimedDelivery,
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
            .await?;
            return Ok(());
        }

        let now = self.clock.now();
        let delay_ms = retry_delay_ms(self.retry_backoff_ms, attempts);
        let next_retry_at = now + chrono::Duration::milliseconds(delay_ms);
        let updated = webhook_delivery::Entity::update_many()
            .col_expr(
                webhook_delivery::Column::Status,
                Expr::value(WebhookDeliveryStatus::Pending.code()),
            )
            .col_expr(webhook_delivery::Column::Attempts, Expr::value(attempts))
            .col_expr(
                webhook_delivery::Column::LastError,
                Expr::value(Some(truncate_reason(reason))),
            )
            .col_expr(
                webhook_delivery::Column::ResponseStatus,
                Expr::value(response_status),
            )
            .col_expr(
                webhook_delivery::Column::NextRetryAt,
                Expr::value(next_retry_at.fixed_offset()),
            )
            .col_expr(
                webhook_delivery::Column::UpdatedAt,
                Expr::value(now.fixed_offset()),
            )
            .col_expr(
                webhook_delivery::Column::LeaseExpiresAt,
                Expr::value(None::<DateTime<FixedOffset>>),
            )
            .filter(webhook_delivery::Column::Id.eq(delivery.id))
            .filter(webhook_delivery::Column::Status.eq(WebhookDeliveryStatus::Delivering.code()))
            .filter(webhook_delivery::Column::LeaseExpiresAt.eq(delivery.lease_expires_at))
            .exec(&self.db)
            .await
            .map_err(|error| map_db_error("回写重试计划", error))?;
        if updated.rows_affected == 0 {
            tracing::warn!(
                delivery_id = delivery.id,
                "Webhook 投递租约已失效，重试结果未落地"
            );
        }
        Ok(())
    }

    /// 写入终态；返回是否真正落库（租约已失效则为 false）。
    async fn finish(
        &self,
        delivery: &ClaimedDelivery,
        status: WebhookDeliveryStatus,
        reason: Option<&str>,
        response_status: Option<i32>,
    ) -> Result<bool, AppError> {
        // attempts 记录「已尝试投递次数」，成功与终止都算一次尝试：
        // retry_or_fail 判定达到上限后交给 finish 时传入的仍是同一条原始记录，
        // 因此这里统一 +1 与重试路径的计数口径一致，不会重复累加。
        let attempts = delivery.attempts.saturating_add(1);
        let updated = webhook_delivery::Entity::update_many()
            .col_expr(webhook_delivery::Column::Status, Expr::value(status.code()))
            .col_expr(webhook_delivery::Column::Attempts, Expr::value(attempts))
            .col_expr(
                webhook_delivery::Column::LastError,
                Expr::value(reason.map(truncate_reason)),
            )
            .col_expr(
                webhook_delivery::Column::ResponseStatus,
                Expr::value(response_status),
            )
            .col_expr(
                webhook_delivery::Column::UpdatedAt,
                Expr::value(self.clock.now().fixed_offset()),
            )
            .col_expr(
                webhook_delivery::Column::LeaseExpiresAt,
                Expr::value(None::<DateTime<FixedOffset>>),
            )
            .filter(webhook_delivery::Column::Id.eq(delivery.id))
            .filter(webhook_delivery::Column::Status.eq(WebhookDeliveryStatus::Delivering.code()))
            .filter(webhook_delivery::Column::LeaseExpiresAt.eq(delivery.lease_expires_at))
            .exec(&self.db)
            .await
            .map_err(|error| map_db_error("回写投递终态", error))?;
        if updated.rows_affected == 0 {
            tracing::warn!(
                delivery_id = delivery.id,
                "Webhook 投递租约已失效，终态未落地"
            );
            return Ok(false);
        }
        Ok(true)
    }

    /// 按 ID 读取订阅，不存在时返回 WEBHOOK_NOT_FOUND。
    async fn require_endpoint(
        &self,
        endpoint_id: i64,
    ) -> Result<webhook_endpoint::Model, AppError> {
        webhook_endpoint::Entity::find_by_id(endpoint_id)
            .one(&self.db)
            .await
            .map_err(|error| map_db_error("读取订阅", error))?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "Webhook 订阅不存在")
            })
    }

    /// 回调地址唯一性校验。
    async fn ensure_url_unique(&self, url: &str, exclude: Option<i64>) -> Result<(), AppError> {
        let mut query = webhook_endpoint::Entity::find()
            .filter(webhook_endpoint::Column::Url.eq(url.to_owned()));
        if let Some(endpoint_id) = exclude {
            query = query.filter(webhook_endpoint::Column::Id.ne(endpoint_id));
        }
        if query
            .one(&self.db)
            .await
            .map_err(|error| map_db_error("校验回调地址唯一性", error))?
            .is_some()
        {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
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

/// 已通过条件 UPDATE 抢占到租约的投递记录（投递所需的最小字段集）。
#[derive(Debug, FromQueryResult)]
struct ClaimedDelivery {
    id: i64,
    endpoint_id: i64,
    event_type: i32,
    payload_json: String,
    attempts: i32,
    /// 本次抢占写入的租约值，作为 fencing token：只有仍持有同一租约的 worker 才能落地结果。
    lease_expires_at: Option<DateTime<FixedOffset>>,
}

/// 单轮抢占用 SQL：一条条件 UPDATE 原子地把到期或租约过期的记录置为
/// `Delivering` 并写入租约，同时 RETURNING 本 worker 抢到的记录。
///
/// PostgreSQL 在子查询后用 `FOR UPDATE SKIP LOCKED`，多实例并发抢占时互相跳过
/// 已被锁定的行；SQLite 不支持行锁，改用 `UPDATE ... WHERE id IN (SELECT ... LIMIT n)`
/// 的写入锁串行化，不检查 rows_affected（RETURNING 直接给出实际命中的行）。
fn claim_statement(
    backend: DatabaseBackend,
    now: DateTime<FixedOffset>,
    lease_expires_at: DateTime<FixedOffset>,
    limit: u64,
) -> Statement {
    let pending = WebhookDeliveryStatus::Pending.code();
    let delivering = WebhookDeliveryStatus::Delivering.code();
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    match backend {
        DatabaseBackend::Sqlite => {
            let sql = "UPDATE webhook_delivery SET status = ?, lease_expires_at = ?, updated_at = ? \
                       WHERE id IN (SELECT id FROM webhook_delivery \
                       WHERE (status = ? AND next_retry_at <= ?) \
                          OR (status = ? AND (lease_expires_at IS NULL OR lease_expires_at < ?)) \
                       ORDER BY next_retry_at ASC, id ASC LIMIT ?) \
                       RETURNING id, endpoint_id, event_type, payload_json, attempts, lease_expires_at";
            Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    Value::from(delivering),
                    Value::from(lease_expires_at),
                    Value::from(now),
                    Value::from(pending),
                    Value::from(now),
                    Value::from(delivering),
                    Value::from(now),
                    Value::from(limit),
                ],
            )
        }
        _ => {
            let sql = "UPDATE webhook_delivery SET status = $1, lease_expires_at = $2, updated_at = $3 \
                       WHERE id IN (SELECT id FROM webhook_delivery \
                       WHERE (status = $4 AND next_retry_at <= $5) \
                          OR (status = $1 AND (lease_expires_at IS NULL OR lease_expires_at < $5)) \
                       ORDER BY next_retry_at ASC, id ASC LIMIT $6 FOR UPDATE SKIP LOCKED) \
                       RETURNING id, endpoint_id, event_type, payload_json, attempts, lease_expires_at";
            Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    Value::from(delivering),
                    Value::from(lease_expires_at),
                    Value::from(now),
                    Value::from(pending),
                    Value::from(now),
                    Value::from(limit),
                ],
            )
        }
    }
}

/// 把配置的退避基数夹到 `1..=MAX_RETRY_BACKOFF_MS` 毫秒。
fn clamp_retry_backoff(retry_backoff_ms: u64) -> i64 {
    let upper = u64::try_from(MAX_RETRY_BACKOFF_MS).unwrap_or(u64::MAX);
    let clamped = retry_backoff_ms.clamp(1, upper);
    i64::try_from(clamped).unwrap_or(MAX_RETRY_BACKOFF_MS)
}

/// 第 `attempt` 次失败后的退避时长：`base * 2^(attempt-1)`，夹到 24 小时上限。
fn retry_delay_ms(base_ms: i64, attempt: i32) -> i64 {
    let base = base_ms.clamp(1, MAX_RETRY_BACKOFF_MS);
    let exponent = u32::try_from(attempt.saturating_sub(1).clamp(0, 30)).unwrap_or(0);
    base.saturating_mul(1_i64 << exponent)
        .min(MAX_RETRY_BACKOFF_MS)
}

/// 租约时长：单次投递超时加宽限，避免正常慢请求被其他 worker 重复抢占。
fn lease_duration(timeout: Duration) -> chrono::Duration {
    let timeout_ms = i64::try_from(timeout.as_millis()).unwrap_or(MAX_RETRY_BACKOFF_MS);
    let capped = timeout_ms.clamp(1, MAX_RETRY_BACKOFF_MS);
    chrono::Duration::milliseconds(capped + LEASE_GRACE_MS)
}

/// 把数据库错误转换成统一错误：日志保留底层错误与操作名，对外只暴露操作名。
fn map_db_error(operation: &'static str, error: DbErr) -> AppError {
    if cratestack_infra::db::error::is_unique_violation(&error) {
        tracing::warn!(error = %error, operation, "Webhook 数据库唯一约束冲突");
        return AppError::with_message(ErrorCode::ArtifactDuplicate, "Webhook 配置已存在");
    }
    tracing::error!(error = %error, operation, "Webhook 数据库操作失败");
    AppError::with_message(ErrorCode::InternalError, format!("Webhook {operation}失败"))
        .with_source(error)
}

/// 把写事务错误映射为统一错误：连接错误走数据库映射，事务内业务错误原样返回。
fn map_txn_error(operation: &'static str, error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(error) => map_db_error(operation, error),
        TransactionError::Transaction(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_grows_exponentially_from_the_base() {
        assert_eq!(retry_delay_ms(30_000, 1), 30_000);
        assert_eq!(retry_delay_ms(30_000, 2), 60_000);
        assert_eq!(retry_delay_ms(30_000, 3), 120_000);
    }

    #[test]
    fn retry_delay_is_clamped_to_the_24_hour_cap() {
        assert_eq!(
            retry_delay_ms(30_000, 20),
            MAX_RETRY_BACKOFF_MS,
            "超过 24 小时的指数退避必须被截断"
        );
        assert_eq!(retry_delay_ms(i64::MAX, 5), MAX_RETRY_BACKOFF_MS);
    }

    #[test]
    fn retry_delay_handles_out_of_range_inputs() {
        assert_eq!(retry_delay_ms(0, 1), 1, "基数下限为 1 毫秒");
        assert_eq!(retry_delay_ms(-5, 1), 1, "负基数被夹到 1 毫秒");
        assert_eq!(retry_delay_ms(1_000, 0), 1_000, "第 0 次尝试按基数计算");
        assert_eq!(retry_delay_ms(2, i32::MAX), MAX_RETRY_BACKOFF_MS);
    }

    #[test]
    fn backoff_base_is_clamped_to_the_allowed_range() {
        assert_eq!(clamp_retry_backoff(0), 1);
        assert_eq!(clamp_retry_backoff(1), 1);
        assert_eq!(clamp_retry_backoff(30_000), 30_000);
        assert_eq!(clamp_retry_backoff(u64::MAX), MAX_RETRY_BACKOFF_MS);
    }

    #[test]
    fn lease_covers_the_request_timeout_plus_grace() {
        assert_eq!(
            lease_duration(Duration::from_millis(1_000)),
            chrono::Duration::milliseconds(31_000)
        );
        assert_eq!(
            lease_duration(Duration::from_secs(0)),
            chrono::Duration::milliseconds(1 + LEASE_GRACE_MS)
        );
        let capped = lease_duration(Duration::from_millis(u64::MAX));
        assert_eq!(
            capped,
            chrono::Duration::milliseconds(MAX_RETRY_BACKOFF_MS + LEASE_GRACE_MS)
        );
    }

    #[test]
    fn dispatch_policy_clamps_timeout_and_backoff() {
        let db = DatabaseConnection::default();
        let service = WebhookService::new(db).with_dispatch_policy(0, 0, u64::MAX);
        assert_eq!(service.timeout, Duration::from_millis(DEFAULT_TIMEOUT_MS));
        assert_eq!(service.max_attempts, 1);
        assert_eq!(service.retry_backoff_ms, MAX_RETRY_BACKOFF_MS);
    }

    #[test]
    fn dispatch_policy_keeps_explicit_timeout() {
        let db = DatabaseConnection::default();
        let service = WebhookService::new(db).with_dispatch_policy(2_000, 3, 500);
        assert_eq!(service.timeout, Duration::from_millis(2_000));
        assert_eq!(service.max_attempts, 3);
        assert_eq!(service.retry_backoff_ms, 500);
    }
}
