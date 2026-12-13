//! 表 proxy_repository 实体：代理仓库表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "proxy_repository")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 代理仓库编码
    pub code: String,
    /// 代理仓库名称
    pub name: String,
    /// 代理支持的协议类型 code 列表，逗号分隔（如 "1,2"）
    pub protocol_types: String,
    /// 镜像基础地址
    pub upstream_base_url: Option<String>,
    /// Cargo sparse index 上游根地址
    pub cargo_index_url: Option<String>,
    /// Cargo crate 文件上游根地址
    pub cargo_crates_url: Option<String>,
    /// rustup dist server 上游根地址
    pub rustup_dist_url: Option<String>,
    /// rustup update root 上游根地址
    pub rustup_update_url: Option<String>,
    /// 是否启用
    pub enabled: bool,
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
    /// 失败重试次数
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
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
