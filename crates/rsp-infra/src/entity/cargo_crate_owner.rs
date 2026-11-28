//! 表 cargo_crate_owner 实体：Cargo crate owner 关系表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cargo_crate_owner")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// registry 编码
    pub registry_code: String,
    /// crate 小写名称
    pub crate_name: String,
    /// Cargo 用户 ID
    pub cargo_user_id: Option<i64>,
    /// Cargo 用户登录名
    pub owner_login: String,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
