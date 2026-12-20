//! 表 rustup_snapshot_scope 实体：rustup 快照显式范围模型。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_snapshot_scope")]
pub struct Model {
    /// 快照 ID（主键）
    #[sea_orm(primary_key, auto_increment = false)]
    pub snapshot_id: i64,
    /// 范围同步模式 code：2 仅选中范围，3 完整快照
    pub sync_mode: i32,
    /// 目标 host triple 列表 JSON
    pub host_triples: String,
    /// 目标 target triple 列表 JSON
    pub target_triples: String,
    /// 组件列表 JSON
    pub components: String,
    /// 是否包含 rustup 自身发行文件
    pub include_rustup: bool,
    /// 最近一次更新范围的同步任务 ID
    pub last_task_id: Option<i64>,
    /// 范围更新时间
    pub scope_updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
