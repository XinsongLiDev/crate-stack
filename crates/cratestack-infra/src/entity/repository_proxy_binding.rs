//! 表 repository_proxy_binding 实体：本地仓库代理绑定表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "repository_proxy_binding")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 本地仓库 ID
    pub repository_id: i64,
    /// 代理仓库 ID
    pub proxy_repository_id: i64,
    /// 优先级
    pub priority: i32,
    /// 失败切换策略
    pub failover_policy: String,
    /// 是否启用
    pub enabled: bool,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
