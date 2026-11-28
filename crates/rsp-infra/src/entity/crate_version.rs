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
