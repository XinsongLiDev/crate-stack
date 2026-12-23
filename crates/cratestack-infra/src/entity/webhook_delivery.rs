//! 表 webhook_delivery 实体：Webhook 投递记录。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "webhook_delivery")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 所属订阅 ID
    pub endpoint_id: i64,
    /// 事件类型 code
    pub event_type: i32,
    /// 事件业务键，用于排查与去重
    pub event_key: String,
    /// 事件负载 JSON
    pub payload_json: String,
    /// 投递状态 code
    pub status: i32,
    /// 已尝试次数
    pub attempts: i32,
    /// 最近一次失败原因
    pub last_error: Option<String>,
    /// 上游返回的 HTTP 状态码
    pub response_status: Option<i32>,
    /// 下次重试时间
    pub next_retry_at: DateTimeWithTimeZone,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
    /// 投递租约到期时间；仅 `status = Delivering` 时非空，过期后可被其他 worker 重新抢占
    pub lease_expires_at: Option<DateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
