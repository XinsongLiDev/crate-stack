//! 表 rustup_sync_task 实体：rustup 同步任务表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_sync_task")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 关联通用 job ID
    pub job_id: Option<i64>,
    /// JobRunr 后台任务 ID
    pub jobrunr_job_id: Option<String>,
    /// 关联快照 ID
    pub snapshot_id: Option<i64>,
    /// 用户请求版本
    pub requested_version: String,
    /// 解析后的精确版本
    pub resolved_version: Option<String>,
    /// 同步模式 code
    pub sync_mode: i32,
    /// 是否同步 rustup update-root 资源
    pub include_rustup: bool,
    /// 任务状态 code
    pub status: i32,
    /// 任务阶段 code
    pub phase: i32,
    /// 代理选择模式 code
    pub proxy_selection_mode: i32,
    /// host triple 过滤条件 JSON
    pub host_triples_json: Option<String>,
    /// target triple 过滤条件 JSON
    pub target_triples_json: Option<String>,
    /// 组件过滤条件 JSON
    pub components_json: Option<String>,
    /// 文件总数
    pub total_files: i64,
    /// 已完成文件数
    pub finished_files: i64,
    /// 失败文件数
    pub failed_files: i64,
    /// 跳过文件数
    pub skipped_files: i64,
    /// 总字节数
    pub total_bytes: i64,
    /// 已下载字节数
    pub downloaded_bytes: i64,
    /// 是否请求暂停
    pub pause_requested: bool,
    /// 是否请求停止
    pub stop_requested: bool,
    /// 补齐缓存时保留既有 selected 范围
    pub preserve_selected: bool,
    /// 限定规划仅处理这些快照文件 ID（JSON）
    pub scope_file_ids: Option<String>,
    /// 已校验缓存跳过下载的文件 ID（JSON）
    pub skip_file_ids: Option<String>,
    /// 错误摘要
    pub error_message: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
