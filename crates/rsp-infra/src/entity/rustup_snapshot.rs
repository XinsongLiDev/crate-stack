//! 表 rustup_snapshot 实体：rustup 工具链版本快照表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_snapshot")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 用户请求版本
    pub requested_version: Option<String>,
    /// 精确 Rust 工具链版本
    pub version: String,
    /// 快照唯一身份
    pub version_key: Option<String>,
    /// channel 名称
    pub channel: String,
    /// 发布日期
    pub release_date: Option<String>,
    /// 同步模式 code
    pub sync_mode: i32,
    /// 快照状态 code
    pub status: i32,
    /// 发布状态 code
    pub release_status: Option<i32>,
    /// 已提升到的内网 channel
    pub promoted_channel: Option<String>,
    /// 文件总数
    pub total_files: i64,
    /// 已下载文件数
    pub downloaded_files: i64,
    /// 失败文件数
    pub failed_files: i64,
    /// 总字节数
    pub total_bytes: i64,
    /// 已下载字节数
    pub downloaded_bytes: i64,
    /// manifest 存储相对路径
    pub manifest_path: Option<String>,
    /// 失败原因
    pub error_message: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
