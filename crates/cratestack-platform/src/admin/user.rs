//! 管理端用户：口令用 Argon2id 摘要保存，角色按 code 引用 admin_role。
//!
//! 口令哈希是 CPU 密集操作，按仓库异步纪律一律包在 spawn_blocking 里执行。

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use chrono::{DateTime, FixedOffset};
use cratestack_common::{AppError, ErrorCode, PageResult};
use cratestack_infra::db::error::is_unique_violation;
use cratestack_infra::entity::admin_user::{ActiveModel, Column, Entity};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::role::AdminRoleService;

/// 用户名最小长度。
const USERNAME_MIN_LEN: usize = 3;
/// 用户名最大长度。
const USERNAME_MAX_LEN: usize = 64;
/// 口令最小长度。
const PASSWORD_MIN_LEN: usize = 8;
/// 口令最大长度。
const PASSWORD_MAX_LEN: usize = 128;
/// 显示名最大长度。
const DISPLAY_NAME_MAX_LEN: usize = 128;
/// 说明最大长度。
const DESCRIPTION_MAX_LEN: usize = 512;
/// 必须保留的启用超级用户数量下限。
const MIN_SUPER_ADMINS: u64 = 1;

/// 用户视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct AdminUserView {
    /// 主键。
    pub id: i64,
    /// 登录名。
    pub username: String,
    /// 显示名。
    pub display_name: Option<String>,
    /// 角色编码。
    pub role_code: String,
    /// 角色名称，角色行缺失时为 None。
    pub role_name: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 说明。
    pub description: Option<String>,
    /// 最近登录时间。
    pub last_login_at: Option<DateTime<FixedOffset>>,
    /// 创建时间。
    pub created_at: DateTime<FixedOffset>,
    /// 更新时间。
    pub updated_at: DateTime<FixedOffset>,
}

/// 新建用户请求。
#[derive(Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminUserCreateRequest {
    /// 登录名。
    pub username: String,
    /// 初始口令，明文传输仅在 TLS 与同源反代之后。
    pub password: String,
    /// 显示名。
    #[serde(default)]
    pub display_name: Option<String>,
    /// 角色编码。
    pub role_code: String,
    /// 是否启用，缺省为 true。
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 说明。
    #[serde(default)]
    pub description: Option<String>,
}

impl std::fmt::Debug for AdminUserCreateRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminUserCreateRequest")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("display_name", &self.display_name)
            .field("role_code", &self.role_code)
            .field("enabled", &self.enabled)
            .field("description", &self.description)
            .finish()
    }
}

/// 更新用户请求，字段为空表示不改。
#[derive(Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminUserUpdateRequest {
    /// 新口令，非空时重置。
    #[serde(default)]
    pub password: Option<String>,
    /// 显示名，空串表示清空。
    #[serde(default)]
    pub display_name: Option<String>,
    /// 角色编码。
    #[serde(default)]
    pub role_code: Option<String>,
    /// 是否启用。
    #[serde(default)]
    pub enabled: Option<bool>,
    /// 说明，空串表示清空。
    #[serde(default)]
    pub description: Option<String>,
}

impl std::fmt::Debug for AdminUserUpdateRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdminUserUpdateRequest")
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("display_name", &self.display_name)
            .field("role_code", &self.role_code)
            .field("enabled", &self.enabled)
            .field("description", &self.description)
            .finish()
    }
}

/// 认证结果：口令校验通过时返回用户行与角色编码。
#[derive(Debug, Clone)]
pub struct AdminUserCredential {
    /// 用户主键。
    pub id: i64,
    /// 登录名。
    pub username: String,
    /// 角色编码。
    pub role_code: String,
    /// 凭据版本；口令变更时递增。
    pub credential_version: i64,
}

/// 会话重放时数据库用户的三种状态。
#[derive(Debug, Clone)]
pub enum AdminSessionSubject {
    /// 用户存在且启用，返回当前角色。
    Active(AdminUserCredential),
    /// 用户存在但已停用，旧会话必须立刻失效。
    Inactive,
    /// 用户不在数据库里；仅配置账号令牌可以使用，数据库令牌必须拒绝。
    Absent,
}

/// 用户服务。
#[derive(Debug, Clone)]
pub struct AdminUserService {
    db: DatabaseConnection,
}

/// 缺省启用。
fn default_enabled() -> bool {
    true
}

impl AdminUserService {
    /// 构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 分页列出用户，按创建时间倒序。
    pub async fn list(
        &self,
        page: Option<u64>,
        size: Option<u64>,
    ) -> Result<PageResult<AdminUserView>, AppError> {
        let page = page.unwrap_or(1).max(1);
        let size = size.unwrap_or(20).clamp(1, 200);
        let paginator = Entity::find()
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let names = self.role_names().await?;
        let items = rows
            .into_iter()
            .map(|row| view_of(row, &names))
            .collect::<Vec<_>>();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 按登录名取用户视图。
    pub async fn get(&self, username: &str) -> Result<AdminUserView, AppError> {
        let row = self
            .find(username)
            .await?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let names = self.role_names().await?;
        Ok(view_of(row, &names))
    }

    /// 按登录名查找用户行。
    pub async fn find(
        &self,
        username: &str,
    ) -> Result<Option<cratestack_infra::entity::admin_user::Model>, AppError> {
        let username = username.trim().to_ascii_lowercase();
        Entity::find()
            .filter(Column::Username.eq(username))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }

    /// 新建用户。
    pub async fn create(
        &self,
        request: &AdminUserCreateRequest,
    ) -> Result<AdminUserView, AppError> {
        let username = normalize_username(&request.username)?;
        let password = normalize_password(&request.password)?;
        let display_name =
            normalize_optional(request.display_name.as_deref(), DISPLAY_NAME_MAX_LEN)?;
        let description = normalize_optional(request.description.as_deref(), DESCRIPTION_MAX_LEN)?;
        let role_code = self.normalize_role_code(&request.role_code).await?;
        if self.find(&username).await?.is_some() {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        let password_hash = hash_password(password).await?;
        let now = cratestack_common::time::now().fixed_offset();
        let active = ActiveModel {
            username: Set(username.clone()),
            password_hash: Set(password_hash),
            display_name: Set(display_name),
            role_code: Set(role_code.clone()),
            enabled: Set(request.enabled),
            description: Set(description),
            credential_version: Set(1),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let row = active.insert(&self.db).await.map_err(|error| {
            if is_unique_violation(&error) {
                AppError::new(ErrorCode::ArtifactDuplicate)
            } else {
                map_db_error(error)
            }
        })?;
        let names = self.role_names().await?;
        Ok(view_of(row, &names))
    }

    /// 更新用户；不允许移除最后一个启用的超级用户。
    pub async fn update(
        &self,
        username: &str,
        request: &AdminUserUpdateRequest,
    ) -> Result<AdminUserView, AppError> {
        let row = self
            .find(username)
            .await?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let mut active: ActiveModel = row.clone().into();
        if let Some(password) = request.password.as_deref() {
            let password = normalize_password(password)?;
            active.password_hash = Set(hash_password(password).await?);
            active.credential_version = Set(row.credential_version.saturating_add(1));
        }
        if let Some(display_name) = request.display_name.as_deref() {
            active.display_name = Set(normalize_optional(
                Some(display_name),
                DISPLAY_NAME_MAX_LEN,
            )?);
        }
        if let Some(description) = request.description.as_deref() {
            active.description = Set(normalize_optional(Some(description), DESCRIPTION_MAX_LEN)?);
        }
        if let Some(role_code) = request.role_code.as_deref() {
            active.role_code = Set(self.normalize_role_code(role_code).await?);
        }
        if let Some(enabled) = request.enabled {
            active.enabled = Set(enabled);
        }
        let next_role = request
            .role_code
            .as_deref()
            .unwrap_or(row.role_code.as_str());
        let next_enabled = request.enabled.unwrap_or(row.enabled);
        let loses_super = row.role_code == "super_admin"
            && row.enabled
            && (next_role != "super_admin" || !next_enabled);
        if loses_super {
            self.ensure_super_admin_remains(Some(row.id)).await?;
        }
        active.updated_at = Set(cratestack_common::time::now().fixed_offset());
        let row = active.update(&self.db).await.map_err(map_db_error)?;
        let names = self.role_names().await?;
        Ok(view_of(row, &names))
    }

    /// 删除用户；不允许删除最后一个启用的超级用户。
    pub async fn delete(&self, username: &str) -> Result<(), AppError> {
        let row = self
            .find(username)
            .await?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        if row.role_code == "super_admin" && row.enabled {
            self.ensure_super_admin_remains(Some(row.id)).await?;
        }
        Entity::delete_many()
            .filter(Column::Id.eq(row.id))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    /// 校验登录名与口令，成功返回凭据。
    ///
    /// 用户不存在时也做一次哈希校验，避免通过响应耗时区分「用户不存在」与「口令错误」。
    pub async fn verify_credentials(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<AdminUserCredential>, AppError> {
        let Some(row) = self.find(username).await? else {
            verify_password(dummy_hash(), password).await?;
            return Ok(None);
        };
        if !row.enabled {
            return Ok(None);
        }
        if !verify_password(&row.password_hash, password).await? {
            return Ok(None);
        }
        Ok(Some(AdminUserCredential {
            id: row.id,
            username: row.username,
            role_code: row.role_code,
            credential_version: row.credential_version,
        }))
    }

    /// 会话重放时确认用户是否仍然可用，并取回当前角色编码。
    pub async fn session_subject(&self, username: &str) -> Result<AdminSessionSubject, AppError> {
        let Some(row) = self.find(username).await? else {
            return Ok(AdminSessionSubject::Absent);
        };
        if !row.enabled {
            return Ok(AdminSessionSubject::Inactive);
        }
        Ok(AdminSessionSubject::Active(AdminUserCredential {
            id: row.id,
            username: row.username,
            role_code: row.role_code,
            credential_version: row.credential_version,
        }))
    }

    /// 记录一次成功登录。
    pub async fn record_login(&self, id: i64) -> Result<(), AppError> {
        Entity::update_many()
            .col_expr(
                Column::LastLoginAt,
                sea_orm::sea_query::Expr::value(cratestack_common::time::now().fixed_offset()),
            )
            .filter(Column::Id.eq(id))
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    /// 校验角色编码存在。
    async fn normalize_role_code(&self, raw: &str) -> Result<String, AppError> {
        let code = raw.trim().to_ascii_lowercase();
        if code.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "角色编码不能为空",
            ));
        }
        let roles = AdminRoleService::new(self.db.clone());
        if !roles.exists(&code).await? {
            return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
        }
        Ok(code)
    }

    /// 确保除 exclude 之外仍至少有一个启用的超级用户。
    async fn ensure_super_admin_remains(&self, exclude: Option<i64>) -> Result<(), AppError> {
        let mut query = Entity::find()
            .filter(Column::RoleCode.eq("super_admin"))
            .filter(Column::Enabled.eq(true));
        if let Some(id) = exclude {
            query = query.filter(Column::Id.ne(id));
        }
        let remaining = query.count(&self.db).await.map_err(map_db_error)?;
        if remaining < MIN_SUPER_ADMINS {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "系统必须保留至少一个启用的超级用户",
            ));
        }
        Ok(())
    }

    /// 角色编码到名称的映射。
    async fn role_names(&self) -> Result<HashMap<String, String>, AppError> {
        let roles = AdminRoleService::new(self.db.clone()).list().await?;
        Ok(roles
            .into_iter()
            .map(|role| (role.code, role.name))
            .collect())
    }
}

/// 用户不存在时使用的等时校验摘要，首次使用时由固定口令现算一次。
fn dummy_hash() -> &'static str {
    static DUMMY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        hash_password_blocking("cratestack-dummy-password").unwrap_or_else(|_| String::new())
    });
    &DUMMY
}

/// 计算口令摘要（异步包装）。
pub async fn hash_password(password: String) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || hash_password_blocking(&password))
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "口令哈希任务失败");
            AppError::new(ErrorCode::InternalError)
        })?
}

/// 校验口令（异步包装）。
pub async fn verify_password(hash: &str, password: &str) -> Result<bool, AppError> {
    let hash = hash.to_owned();
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || verify_password_blocking(&hash, &password))
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "口令校验任务失败");
            AppError::new(ErrorCode::InternalError)
        })?
}

/// 同步计算口令摘要。
fn hash_password_blocking(password: &str) -> Result<String, AppError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| {
            tracing::error!(error = %error, "口令摘要失败");
            AppError::new(ErrorCode::InternalError)
        })
}

/// 同步校验口令；摘要格式不合法按校验失败处理。
fn verify_password_blocking(hash: &str, password: &str) -> Result<bool, AppError> {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return Ok(false);
    };
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// 行转视图。
fn view_of(
    row: cratestack_infra::entity::admin_user::Model,
    names: &HashMap<String, String>,
) -> AdminUserView {
    AdminUserView {
        role_name: names.get(&row.role_code).cloned(),
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        role_code: row.role_code,
        enabled: row.enabled,
        description: row.description,
        last_login_at: row.last_login_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// 归一化登录名：小写，3-64 位字母数字下划线中划线。
fn normalize_username(raw: &str) -> Result<String, AppError> {
    let username = raw.trim().to_ascii_lowercase();
    if username.len() < USERNAME_MIN_LEN || username.len() > USERNAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("用户名长度必须在 {USERNAME_MIN_LEN}-{USERNAME_MAX_LEN} 之间"),
        ));
    }
    if !username
        .bytes()
        .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'_' | b'-'))
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "用户名只能包含字母、数字、下划线和中划线",
        ));
    }
    Ok(username)
}

/// 归一化口令长度。
fn normalize_password(raw: &str) -> Result<String, AppError> {
    if raw.len() < PASSWORD_MIN_LEN || raw.len() > PASSWORD_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("口令长度必须在 {PASSWORD_MIN_LEN}-{PASSWORD_MAX_LEN} 之间"),
        ));
    }
    Ok(raw.to_owned())
}

/// 归一化可选文本，空串转 None。
fn normalize_optional(raw: Option<&str>, max: usize) -> Result<Option<String>, AppError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > max {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("文本长度不能超过 {max} 个字符"),
        ));
    }
    Ok(Some(value.to_owned()))
}

/// 数据库错误转统一错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "管理端用户读写失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
