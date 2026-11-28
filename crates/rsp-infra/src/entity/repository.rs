//! 表 repository 实体：仓库配置表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "repository")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 仓库编码
    pub code: String,
    /// 仓库名称
    pub name: String,
    /// 仓库类型 code
    pub kind: i32,
    /// 仓库说明
    pub description: Option<String>,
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
