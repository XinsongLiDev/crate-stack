//! 管理端用户表。

use sea_orm::entity::prelude::*;

/// 管理端用户：口令以 Argon2id 摘要保存，通过 role_code 引用 admin_role。
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "admin_user")]
pub struct Model {
    /// 主键。
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 登录用户名，唯一。
    pub username: String,
    /// Argon2id 口令摘要（PHC 字符串）。
    pub password_hash: String,
    /// 显示名称。
    pub display_name: Option<String>,
    /// 角色编码，引用 admin_role.code。
    pub role_code: String,
    /// 是否启用。
    pub enabled: bool,
    /// 说明。
    pub description: Option<String>,
    /// 最近登录时间。
    pub last_login_at: Option<DateTimeWithTimeZone>,
    /// 创建时间。
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间。
    pub updated_at: DateTimeWithTimeZone,
    /// 凭据版本；口令变更时递增，用于让旧会话失效。
    pub credential_version: i64,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Model")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("password_hash", &"<redacted>")
            .field("display_name", &self.display_name)
            .field("role_code", &self.role_code)
            .field("enabled", &self.enabled)
            .field("description", &self.description)
            .field("last_login_at", &self.last_login_at)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("credential_version", &self.credential_version)
            .finish()
    }
}

/// 关系。
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
