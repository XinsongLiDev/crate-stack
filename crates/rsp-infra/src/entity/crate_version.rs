//! 表 crate_version 实体：Cargo registry crate 版本表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "crate_version")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// registry 编码
    pub registry_code: String,
    /// crate 名称
    pub crate_name: String,
    /// crate 展示名称
    pub crate_display_name: Option<String>,
    /// crate 版本
    pub crate_version: String,
    /// 忽略 build metadata 的 SemVer 唯一键
    pub semver_key: Option<String>,
    /// Cargo index 依赖 JSON
    pub dependencies_json: String,
    /// Cargo index features JSON
    pub features_json: String,
    /// Cargo index features2 JSON
    pub features2_json: Option<String>,
    /// Cargo links 字段
    pub links: Option<String>,
    /// rust-version 字段
    pub rust_version: Option<String>,
    /// crate 描述
    pub description: Option<String>,
    /// 许可证 SPDX 表达式
    pub license: Option<String>,
    /// 许可证文件相对路径
    pub license_file: Option<String>,
    /// README 相对路径
    pub readme: Option<String>,
    /// 文档地址
    pub documentation: Option<String>,
    /// 主页地址
    pub homepage: Option<String>,
    /// 源码仓库地址
    pub repository: Option<String>,
    /// 关键词 JSON 数组
    pub keywords_json: Option<String>,
    /// 分类 JSON 数组
    pub categories_json: Option<String>,
    /// 发布者登录名
    pub publisher: Option<String>,
    /// 累计下载次数；未显式赋值时由列默认值 0 补齐。
    #[sea_orm(default_value = 0)]
    pub downloads: i64,
    /// 最近一次下载时间
    pub last_downloaded_at: Option<DateTimeWithTimeZone>,
    /// 上游发布时间；稀疏索引 pubtime 的来源，缺失表示未知。
    pub published_at: Option<DateTimeWithTimeZone>,
    /// 是否 yanked
    pub yanked: bool,
    /// 文件字节数
    pub size_bytes: i64,
    /// crate 文件 SHA-256
    pub sha256: String,
    /// 原始文件名
    pub file_name: String,
    /// 存储相对路径
    pub storage_path: String,
    /// 来源 code
    pub source: i32,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
