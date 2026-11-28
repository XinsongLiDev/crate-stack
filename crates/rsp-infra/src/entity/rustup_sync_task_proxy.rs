//! 表 rustup_sync_task_proxy 实体：rustup 同步任务代理快照表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rustup_sync_task_proxy")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 任务 ID
    pub task_id: i64,
    /// 代理仓库 ID
    pub proxy_repository_id: Option<i64>,
    /// 代理编码
    pub proxy_code: Option<String>,
    /// 优先级
    pub priority: i32,
    /// rustup dist 上游根地址
    pub rustup_dist_url: String,
    /// 连接超时毫秒
    pub connect_timeout_ms: Option<i32>,
    /// 读取超时毫秒
    pub read_timeout_ms: Option<i32>,
    /// 响应超时毫秒
    pub response_timeout_ms: Option<i32>,
    /// 下载空闲超时毫秒
    pub download_idle_timeout_ms: Option<i32>,
    /// 下载总超时毫秒
    pub download_total_timeout_ms: Option<i32>,
    /// 重试次数
    pub retry_count: Option<i32>,
    /// 重试退避毫秒
    pub retry_backoff_ms: Option<i32>,
    /// 最大重定向次数
    pub max_redirects: Option<i32>,
    /// 最大并发下载数
    pub max_concurrent_downloads: Option<i32>,
    /// HTTP 代理地址
    pub http_proxy_url: Option<String>,
    /// 是否校验证书
    pub tls_verify: Option<bool>,
    /// 自定义 User-Agent
    pub user_agent: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
