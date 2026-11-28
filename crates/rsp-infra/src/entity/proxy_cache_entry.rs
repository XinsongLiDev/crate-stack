//! 表 proxy_cache_entry 实体：代理缓存条目元数据表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "proxy_cache_entry")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 缓存命名空间 code
    pub namespace: i32,
    /// 仓库编码
    pub repository_code: String,
    /// 缓存键
    pub cache_key: String,
    /// 文件存储相对路径
    pub storage_path: String,
    /// 文件字节数
    pub size_bytes: i64,
    /// 文件 SHA-256
    pub sha256: String,
    /// 内容类型
    pub content_type: Option<String>,
    /// 上游 ETag
    pub upstream_etag: Option<String>,
    /// 上游 Last-Modified
    pub upstream_last_modified: Option<String>,
    /// 来源指纹
    pub source_fingerprint: Option<String>,
    /// 来源代理仓库 ID
    pub source_proxy_repository_id: Option<i64>,
    /// 来源代理仓库编码
    pub source_proxy_code: Option<String>,
    /// 来源上游根地址
    pub source_upstream_root: Option<String>,
    /// 条目状态 code
    pub state: i32,
    /// 是否已校验
    pub verified: bool,
    /// 是否已登记领域表
    pub domain_registered: bool,
    /// 文件最后修改时间毫秒
    pub file_modified_at: i64,
    /// 最近完整下载时间毫秒
    pub fetched_at: i64,
    /// 最近验证时间毫秒
    pub last_validated_at: i64,
    /// 最近访问时间毫秒
    pub last_access_at: i64,
    /// 新鲜期截止时间毫秒
    pub expires_at: i64,
    /// 创建时间毫秒
    pub created_at: i64,
    /// 更新时间毫秒
    pub updated_at: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
