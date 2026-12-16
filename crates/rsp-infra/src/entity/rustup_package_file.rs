//! 表 rustup_package_file 实体：rustup 快照包文件表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_package_file")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 所属快照 ID
    pub snapshot_id: i64,
    /// package 名称
    pub package_name: String,
    /// 组件分类
    pub component_kind: String,
    /// host triple
    pub host_triple: Option<String>,
    /// target triple
    pub target_triple: Option<String>,
    /// 文件名
    pub file_name: String,
    /// 上游下载 URL
    pub upstream_url: String,
    /// 存储相对路径
    pub storage_path: Option<String>,
    /// 文件 SHA-256
    pub sha256: Option<String>,
    /// 文件大小
    pub size_bytes: i64,
    /// 是否可用
    pub available: bool,
    /// 是否被同步任务选中纳入提升范围
    pub selected: bool,
    /// 文件状态 code
    pub status: i32,
    /// 重试次数
    pub retry_count: i32,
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
