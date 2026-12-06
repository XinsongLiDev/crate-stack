//! 管理端角色表。

use sea_orm::entity::prelude::*;

/// 角色：访问级别 + 权限集合。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "admin_role")]
pub struct Model {
    /// 主键。
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 稳定角色编码，例如 super_admin。
    pub code: String,
    /// 显示名称。
    pub name: String,
    /// 说明。
    pub description: Option<String>,
    /// 访问级别 int code（0 匿名、1 只读、2 运维、3 超级用户）。
    pub level: i32,
    /// 权限 int code 数组的 JSON 文本。
    pub permissions_json: String,
    /// 是否内置角色；内置角色不可删除，编码与级别不可修改。
    pub builtin: bool,
    /// 创建时间。
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间。
    pub updated_at: DateTimeWithTimeZone,
}

/// 关系。
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
