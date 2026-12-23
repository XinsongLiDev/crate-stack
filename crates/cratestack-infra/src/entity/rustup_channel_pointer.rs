//! 表 rustup_channel_pointer 实体：rustup 内网 channel 指针表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_channel_pointer")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 内网 channel 名称
    pub channel: String,
    /// 指向的精确 Rust 版本
    pub version: String,
    /// 指向的 rustup 快照 ID
    pub snapshot_id: i64,
    /// 指针状态 code
    pub status: i32,
    /// 提升范围 code：0 完整快照，1 仅同步范围
    pub scope_kind: i32,
    /// 提升范围包含的包文件数
    pub scope_file_count: i64,
    /// 指向版本 manifest 存储相对路径
    pub manifest_path: Option<String>,
    /// 指针操作说明
    pub description: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
