//! 表 artifact 实体：制品元数据表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "artifact")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 制品类型 code
    pub kind: i32,
    /// 制品来源 code
    pub source: i32,
    /// 包名或工具链名称
    pub package_name: Option<String>,
    /// 包版本或工具链版本
    pub package_version: Option<String>,
    /// 原始文件名
    pub file_name: String,
    /// 存储相对路径
    pub storage_path: String,
    /// 文件字节数
    pub size_bytes: i64,
    /// 文件 SHA-256
    pub sha256: String,
    /// 内容类型
    pub content_type: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
