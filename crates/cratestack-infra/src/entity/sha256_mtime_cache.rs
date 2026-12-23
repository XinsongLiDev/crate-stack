//! 表 sha256_mtime_cache 实体：SHA-256 mtime 缓存表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "sha256_mtime_cache")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 文件相对路径
    pub file_path: String,
    /// 文件最后修改时间毫秒
    pub mtime: i64,
    /// 文件字节数
    pub size_bytes: i64,
    /// 文件 SHA-256
    pub sha256: String,
    /// 最后访问时间毫秒
    pub last_accessed_at: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
