//! 表 rustup_sync_task_file 实体：rustup 文件级同步任务表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_sync_task_file")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 任务 ID
    pub task_id: i64,
    /// 快照 ID
    pub snapshot_id: i64,
    /// rustup 包文件 ID
    pub rustup_package_file_id: i64,
    /// 运行令牌
    pub run_token: Option<String>,
    /// 文件任务状态 code
    pub status: i32,
    /// 上游 URL
    pub upstream_url: String,
    /// 本地缓存路径
    pub cache_path: String,
    /// 断点临时文件路径
    pub temp_path: Option<String>,
    /// 期望 SHA-256
    pub expected_sha256: Option<String>,
    /// 期望大小
    pub expected_size_bytes: i64,
    /// 已下载字节数
    pub downloaded_bytes: i64,
    /// 上游 ETag
    pub etag: Option<String>,
    /// 上游 Last-Modified
    pub last_modified: Option<String>,
    /// 是否支持 Range
    pub accept_ranges: Option<bool>,
    /// 重试次数
    pub retry_count: i32,
    /// 最后代理仓库 ID
    pub last_proxy_repository_id: Option<i64>,
    /// 最后错误
    pub last_error: Option<String>,
    /// 锁持有者
    pub locked_by: Option<String>,
    /// 锁过期时间
    pub lock_until: Option<DateTimeWithTimeZone>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
