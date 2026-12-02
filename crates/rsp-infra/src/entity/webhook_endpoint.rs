//! 表 webhook_endpoint 实体：Webhook 订阅端点。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "webhook_endpoint")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 订阅名称
    pub name: String,
    /// 回调地址
    pub url: String,
    /// HMAC-SHA256 签名密钥
    pub secret: String,
    /// 订阅的事件类型 code 数组（JSON）
    pub events_json: String,
    /// 是否启用
    pub enabled: bool,
    /// 订阅说明
    pub description: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
