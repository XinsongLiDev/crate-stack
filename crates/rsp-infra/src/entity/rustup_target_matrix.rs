//! 表 rustup_target_matrix 实体：rustup host target 矩阵表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_target_matrix")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 所属快照 ID
    pub snapshot_id: i64,
    /// host triple
    pub host_triple: String,
    /// target triple
    pub target_triple: String,
    /// 组件名称
    pub component_name: String,
    /// 组件分类
    pub component_kind: String,
    /// 是否可用
    pub available: bool,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
