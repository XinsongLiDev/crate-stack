//! 表 rustup_release_version 实体：rustup 官方发布版本目录表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_release_version")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// Rust 精确发布版本
    pub version: String,
    /// 版本所属 channel
    pub channel: String,
    /// 发布日期
    pub release_date: Option<String>,
    /// 官方发布公告 URL
    pub announcement_url: Option<String>,
    /// rustup channel manifest 相对路径
    pub manifest_path: String,
    /// 是否可选择
    pub available: bool,
    /// 同步来源
    pub source: String,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
