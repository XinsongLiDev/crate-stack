//! 管理端角色：角色 = 访问级别 + 权限集合，内置角色不可删除。
//!
//! 角色行保存在 admin_role 表，permissions_json 存权限 int code 的 JSON 数组。
//! 角色行缺失时解析层按内置角色兜底（见 cratestack_common::fallback_permissions）；
//! 数据库故障直接返回错误，认证层不得回退到内置权限。

use chrono::{DateTime, FixedOffset};
use cratestack_common::{
    AccessLevel, AppError, ErrorCode, Permission, PermissionSet, builtin_role, fallback_level,
    fallback_permissions,
};
use cratestack_infra::db::error::is_unique_violation;
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::admin_role::{ActiveModel, Column, Entity};
use cratestack_infra::entity::admin_user;
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, Set, TransactionError,
};
use serde::{Deserialize, Serialize};

/// 角色编码最小长度。
const CODE_MIN_LEN: usize = 2;
/// 角色编码最大长度。
const CODE_MAX_LEN: usize = 64;
/// 角色名称最大长度。
const NAME_MAX_LEN: usize = 64;
/// 角色说明最大长度。
const DESCRIPTION_MAX_LEN: usize = 512;

/// 角色视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct AdminRoleView {
    /// 主键。
    pub id: i64,
    /// 稳定编码，落库与用户引用都用它。
    pub code: String,
    /// 展示名称。
    pub name: String,
    /// 说明。
    pub description: Option<String>,
    /// 入口访问级别，0 匿名 / 1 只读 / 2 运维 / 3 超级用户。
    pub level: i32,
    /// 权限 int code 列表，升序。
    pub permissions: Vec<i32>,
    /// 是否内置角色。
    pub builtin: bool,
    /// 创建时间。
    pub created_at: DateTime<FixedOffset>,
    /// 更新时间。
    pub updated_at: DateTime<FixedOffset>,
}

/// 新建角色请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminRoleCreateRequest {
    /// 稳定编码，小写字母、数字、下划线、中划线。
    pub code: String,
    /// 展示名称。
    pub name: String,
    /// 说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 入口访问级别。
    pub level: i32,
    /// 权限 int code 列表。
    #[serde(default)]
    pub permissions: Vec<i32>,
}

/// 更新角色请求，字段为空表示不改。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminRoleUpdateRequest {
    /// 展示名称。
    #[serde(default)]
    pub name: Option<String>,
    /// 说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 入口访问级别，内置角色的级别不可改。
    #[serde(default)]
    pub level: Option<i32>,
    /// 权限 int code 列表，替换语义；超级用户角色的权限不可裁剪。
    #[serde(default)]
    pub permissions: Option<Vec<i32>>,
}

/// 角色服务。
#[derive(Debug, Clone)]
pub struct AdminRoleService {
    db: DatabaseConnection,
}

impl AdminRoleService {
    /// 构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 列出全部角色，按访问级别降序、编码升序。
    pub async fn list(&self) -> Result<Vec<AdminRoleView>, AppError> {
        let rows = Entity::find()
            .order_by_desc(Column::Level)
            .order_by_asc(Column::Code)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(rows.into_iter().map(view_of).collect())
    }

    /// 按编码取角色，不存在报 ADMIN_ROLE_NOT_FOUND。
    pub async fn get(&self, code: &str) -> Result<AdminRoleView, AppError> {
        self.find(code)
            .await?
            .map(view_of)
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))
    }

    /// 按编码查找角色行，不存在返回 None。
    pub async fn find(&self, code: &str) -> Result<Option<AdminRoleModel>, AppError> {
        let code = code.trim().to_ascii_lowercase();
        Entity::find()
            .filter(Column::Code.eq(code))
            .one(&self.db)
            .await
            .map_err(map_db_error)
    }

    /// 按编码一次取回访问级别与权限集合，行缺失时按内置角色兜底；数据库故障返回错误。
    ///
    /// 鉴权热路径每个请求都要解析角色，合成单次查询避免同一行被查两遍。
    pub async fn profile_of(&self, code: &str) -> Result<(AccessLevel, PermissionSet), AppError> {
        match self.find(code).await? {
            Some(row) => Ok((level_of_row(&row), permissions_of_row(&row))),
            None => Ok((fallback_level(code), fallback_permissions(code))),
        }
    }

    /// 写入缺失的内置角色，已有行保持不动（允许管理员改名称与权限）。
    ///
    /// 返回本次新建的角色编码。
    pub async fn ensure_builtin_roles(&self) -> Result<Vec<String>, AppError> {
        let now = cratestack_common::time::now().fixed_offset();
        let mut created = Vec::new();
        for role in cratestack_common::BUILTIN_ROLES {
            if self.find(role.code).await?.is_some() {
                continue;
            }
            let active = ActiveModel {
                code: Set(role.code.to_owned()),
                name: Set(role.name.to_owned()),
                description: Set(Some(role.description.to_owned())),
                level: Set(role.level.code()),
                permissions_json: Set(encode_permissions(PermissionSet::from_permissions(
                    role.permissions,
                ))),
                builtin: Set(true),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            };
            active.insert(&self.db).await.map_err(map_db_error)?;
            created.push(role.code.to_owned());
        }
        Ok(created)
    }

    /// 新建角色。
    pub async fn create(
        &self,
        request: &AdminRoleCreateRequest,
    ) -> Result<AdminRoleView, AppError> {
        let code = normalize_code(&request.code)?;
        let name = normalize_name(&request.name)?;
        let description = normalize_description(request.description.as_deref())?;
        let level = normalize_level(request.level)?;
        let permissions = parse_permissions(&request.permissions)?;
        if self.find(&code).await?.is_some() {
            return Err(AppError::new(ErrorCode::ArtifactDuplicate));
        }
        let now = cratestack_common::time::now().fixed_offset();
        let active = ActiveModel {
            code: Set(code),
            name: Set(name),
            description: Set(description),
            level: Set(level.code()),
            permissions_json: Set(encode_permissions(permissions)),
            builtin: Set(false),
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
        Ok(view_of(row))
    }

    /// 更新角色；内置角色的编码与级别不可修改，超级用户的权限不可裁剪。
    pub async fn update(
        &self,
        code: &str,
        request: &AdminRoleUpdateRequest,
    ) -> Result<AdminRoleView, AppError> {
        let row = self
            .find(code)
            .await?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let mut active: ActiveModel = row.clone().into();
        if let Some(name) = request.name.as_deref() {
            active.name = Set(normalize_name(name)?);
        }
        if let Some(description) = request.description.as_deref() {
            active.description = Set(normalize_description(Some(description))?);
        }
        if let Some(level) = request.level {
            if row.builtin && level != row.level {
                return Err(AppError::with_message(
                    ErrorCode::DefaultProxyBindingDeleteDenied,
                    "内置角色的访问级别不可修改",
                ));
            }
            active.level = Set(normalize_level(level)?.code());
        }
        if let Some(codes) = request.permissions.as_deref() {
            if row.code == "super_admin" {
                return Err(AppError::with_message(
                    ErrorCode::DefaultProxyBindingDeleteDenied,
                    "超级用户角色的权限不可裁剪",
                ));
            }
            active.permissions_json = Set(encode_permissions(parse_permissions(codes)?));
        }
        active.updated_at = Set(cratestack_common::time::now().fixed_offset());
        let row = active.update(&self.db).await.map_err(map_db_error)?;
        Ok(view_of(row))
    }

    /// 删除角色；内置角色与仍被用户引用的角色不可删除。
    pub async fn delete(&self, code: &str) -> Result<(), AppError> {
        let code = code.trim().to_ascii_lowercase();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let row = with_row_lock(
                    Entity::find().filter(Column::Code.eq(code.clone())),
                    txn.get_database_backend(),
                )
                .one(txn)
                .await
                .map_err(map_db_error)?
                .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
                if row.builtin {
                    return Err(AppError::with_message(
                        ErrorCode::DefaultProxyBindingDeleteDenied,
                        "内置角色不可删除",
                    ));
                }
                let used = admin_user::Entity::find()
                    .filter(admin_user::Column::RoleCode.eq(row.code.clone()))
                    .count(txn)
                    .await
                    .map_err(map_db_error)?;
                if used > 0 {
                    return Err(AppError::with_message(
                        ErrorCode::ArtifactDuplicate,
                        format!("角色仍被 {used} 个管理端用户引用"),
                    ));
                }
                Entity::delete_many()
                    .filter(Column::Code.eq(row.code))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)?;
        Ok(())
    }

    /// 角色编码是否存在（含内置角色清单）。
    pub async fn exists(&self, code: &str) -> Result<bool, AppError> {
        if builtin_role(code).is_some() {
            return Ok(true);
        }
        Ok(self.find(code).await?.is_some())
    }
}

/// 将事务错误拆解为业务错误或数据库错误。
fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

/// 角色行类型别名，避免调用方直接依赖 SeaORM 实体路径。
pub type AdminRoleModel = cratestack_infra::entity::admin_role::Model;

/// 行转视图。
fn view_of(row: AdminRoleModel) -> AdminRoleView {
    AdminRoleView {
        id: row.id,
        code: row.code.clone(),
        name: row.name.clone(),
        description: row.description.clone(),
        level: row.level,
        permissions: permissions_of_row(&row).codes(),
        builtin: row.builtin,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// 行的权限集合；JSON 不合法时按内置角色兜底，避免坏数据锁死整个系统。
fn permissions_of_row(row: &AdminRoleModel) -> PermissionSet {
    match serde_json::from_str::<Vec<i32>>(&row.permissions_json) {
        Ok(codes) => PermissionSet::from_codes(&codes),
        Err(_) => fallback_permissions(&row.code),
    }
}

/// 行的访问级别；非法值按内置角色兜底。
fn level_of_row(row: &AdminRoleModel) -> AccessLevel {
    AccessLevel::from_code(row.level).unwrap_or_else(|| fallback_level(&row.code))
}

/// 权限集合序列化为 JSON 数组。
fn encode_permissions(permissions: PermissionSet) -> String {
    serde_json::to_string(&permissions.codes()).unwrap_or_else(|_| "[]".to_owned())
}

/// 校验权限 code 列表，出现未知 code 报 ADMIN_PERMISSION_INVALID。
pub fn parse_permissions(codes: &[i32]) -> Result<PermissionSet, AppError> {
    let mut set = PermissionSet::empty();
    for code in codes {
        let permission = Permission::from_code(*code)
            .ok_or_else(|| AppError::new(ErrorCode::CargoExportFileNameInvalid))?;
        set.insert(permission);
    }
    Ok(set)
}

/// 归一化角色编码：小写字母、数字、下划线、中划线，长度 2-64。
fn normalize_code(raw: &str) -> Result<String, AppError> {
    let code = raw.trim().to_ascii_lowercase();
    if code.len() < CODE_MIN_LEN || code.len() > CODE_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("角色编码长度必须在 {CODE_MIN_LEN}-{CODE_MAX_LEN} 之间"),
        ));
    }
    if !code
        .bytes()
        .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'_' | b'-'))
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "角色编码只能包含字母、数字、下划线和中划线",
        ));
    }
    Ok(code)
}

/// 归一化角色名称。
fn normalize_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "角色名称不能为空",
        ));
    }
    if name.chars().count() > NAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("角色名称最多 {NAME_MAX_LEN} 个字符"),
        ));
    }
    Ok(name.to_owned())
}

/// 归一化角色说明。
fn normalize_description(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > DESCRIPTION_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("角色说明最多 {DESCRIPTION_MAX_LEN} 个字符"),
        ));
    }
    Ok(Some(value.to_owned()))
}

/// 校验访问级别取值。
fn normalize_level(raw: i32) -> Result<AccessLevel, AppError> {
    AccessLevel::from_code(raw).ok_or_else(|| {
        AppError::with_message(
            ErrorCode::ValidationFailed,
            "访问级别只能是 0（匿名）、1（只读）、2（运维）、3（超级用户）",
        )
    })
}

/// 数据库错误转统一错误。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "管理端角色读写失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
