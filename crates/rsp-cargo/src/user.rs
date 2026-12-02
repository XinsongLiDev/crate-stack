//! Cargo registry 用户与 token 管理。
//!
//! 对应 Java CargoUserServiceImpl：用户名规则、token 摘要存储、启停、重置与删除。
//! token 一律以 SHA-256 小写十六进制存储，明文只在创建与重置时返回一次。

use chrono::Utc;
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_config::CargoAuthConfig;
use rsp_infra::entity::cargo_crate_owner::{Column as OwnerColumn, Entity as OwnerEntity};
use rsp_infra::entity::cargo_user::{self, Column, Entity};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, Set, TransactionError, TransactionTrait,
};
use sha2::{Digest, Sha256};

use crate::model::{CargoUserCreateRequest, CargoUserResponse, CargoUserUpdateRequest};

/// 用户名最小长度。
pub const USERNAME_MIN_LEN: usize = 3;
/// 用户名最大长度。
pub const USERNAME_MAX_LEN: usize = 128;
/// 用户描述最大长度。
pub const DESCRIPTION_MAX_LEN: usize = 512;
/// last_used_at 更新节流间隔。
const LAST_USED_UPDATE_INTERVAL: chrono::Duration = chrono::Duration::minutes(10);

/// Cargo 用户业务服务。
#[derive(Debug, Clone)]
pub struct CargoUserService {
    db: DatabaseConnection,
}

impl CargoUserService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 创建用户并返回一次性明文 token。
    pub async fn create(
        &self,
        request: CargoUserCreateRequest,
    ) -> Result<CargoUserResponse, AppError> {
        let username = normalize_username(&request.username)?;
        let description = normalize_description(request.description.as_deref())?;
        if self.find_by_username(&username).await.is_ok() {
            return Err(AppError::new(ErrorCode::CargoUserExists));
        }
        let raw_token = generate_token();
        let now = Utc::now().fixed_offset();
        let active = cargo_user::ActiveModel {
            username: Set(username),
            token: Set(hash_token(&raw_token)),
            enabled: Set(true),
            description: Set(description),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let model = active.insert(&self.db).await.map_err(|error| {
            if is_unique_violation(&error) {
                AppError::new(ErrorCode::CargoUserExists)
            } else {
                map_db_error(error)
            }
        })?;
        Ok(to_response(&model, Some(raw_token)))
    }

    /// 分页列出用户，按创建时间倒序，响应中一律省略 token。
    pub async fn list(
        &self,
        page: Option<u64>,
        size: Option<u64>,
    ) -> Result<PageResult<CargoUserResponse>, AppError> {
        let page = normalize_page(page.unwrap_or(1));
        let size = normalize_size(size.unwrap_or(20));
        let paginator = Entity::find()
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows
            .into_iter()
            .map(|model| to_response(&model, None))
            .collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询单个用户，响应中省略 token。
    pub async fn get(&self, username: &str) -> Result<CargoUserResponse, AppError> {
        let model = self.find_by_username(username).await?;
        Ok(to_response(&model, None))
    }

    /// 重置 token 并返回一次性明文 token。
    pub async fn regenerate_token(&self, username: &str) -> Result<CargoUserResponse, AppError> {
        let existing = self.find_by_username(username).await?;
        let raw_token = generate_token();
        let active = cargo_user::ActiveModel {
            id: Set(existing.id),
            token: Set(hash_token(&raw_token)),
            updated_at: Set(Utc::now().fixed_offset()),
            ..Default::default()
        };
        let model = active.update(&self.db).await.map_err(map_db_error)?;
        Ok(to_response(&model, Some(raw_token)))
    }

    /// 启用或禁用用户。
    pub async fn set_enabled(&self, username: &str, enabled: bool) -> Result<(), AppError> {
        let existing = self.find_by_username(username).await?;
        let active = cargo_user::ActiveModel {
            id: Set(existing.id),
            enabled: Set(enabled),
            updated_at: Set(Utc::now().fixed_offset()),
            ..Default::default()
        };
        active.update(&self.db).await.map_err(map_db_error)?;
        Ok(())
    }

    /// 更新用户描述。
    pub async fn update_description(
        &self,
        username: &str,
        request: CargoUserUpdateRequest,
    ) -> Result<(), AppError> {
        let existing = self.find_by_username(username).await?;
        let description = normalize_description(request.description.as_deref())?;
        let active = cargo_user::ActiveModel {
            id: Set(existing.id),
            description: Set(description),
            updated_at: Set(Utc::now().fixed_offset()),
            ..Default::default()
        };
        active.update(&self.db).await.map_err(map_db_error)?;
        Ok(())
    }

    /// 删除用户，同时清理其 crate owner 关系。
    pub async fn delete(&self, username: &str) -> Result<(), AppError> {
        let existing = self.find_by_username(username).await?;
        let db = self.db.clone();
        db.transaction(move |txn| {
            Box::pin(async move {
                OwnerEntity::delete_many()
                    .filter(OwnerColumn::CargoUserId.eq(existing.id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                OwnerEntity::delete_many()
                    .filter(OwnerColumn::OwnerLogin.eq(existing.username.as_str()))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Entity::delete_by_id(existing.id)
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 校验 Cargo token，命中启用用户时返回用户名并按需刷新 last_used_at。
    ///
    /// 兼容历史明文 token：命中后自动升级为摘要。
    pub async fn authenticate(
        &self,
        raw_token: &str,
        config: &CargoAuthConfig,
    ) -> Result<Option<String>, AppError> {
        let token = raw_token.trim();
        if token.is_empty() {
            return Ok(None);
        }
        let hashed = hash_token(token);
        let found = Entity::find()
            .filter(Column::Token.eq(hashed.as_str()))
            .filter(Column::Enabled.eq(true))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let user = match found {
            Some(user) => user,
            None => {
                let plain = Entity::find()
                    .filter(Column::Token.eq(token))
                    .filter(Column::Enabled.eq(true))
                    .one(&self.db)
                    .await
                    .map_err(map_db_error)?;
                let Some(user) = plain else {
                    return Ok(None);
                };
                let active = cargo_user::ActiveModel {
                    id: Set(user.id),
                    token: Set(hashed),
                    ..Default::default()
                };
                if let Err(error) = active.update(&self.db).await {
                    tracing::warn!(error = %error, "升级明文 Cargo token 失败");
                }
                user
            }
        };
        if config.update_last_used_time {
            let now = Utc::now().fixed_offset();
            let should_touch = match user.last_used_at {
                None => true,
                Some(value) => value.with_timezone(&Utc) + LAST_USED_UPDATE_INTERVAL < Utc::now(),
            };
            if should_touch {
                let active = cargo_user::ActiveModel {
                    id: Set(user.id),
                    last_used_at: Set(Some(now)),
                    ..Default::default()
                };
                if let Err(error) = active.update(&self.db).await {
                    tracing::warn!(error = %error, "更新 Cargo token 最近使用时间失败");
                }
            }
        }
        Ok(Some(user.username))
    }

    /// 按用户名查询用户记录。
    pub async fn find_by_username(&self, username: &str) -> Result<cargo_user::Model, AppError> {
        let found = Entity::find()
            .filter(Column::Username.eq(username.trim()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        found.ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoUserNotFound,
                format!("用户不存在: {}", username.trim()),
            )
        })
    }
}

/// 计算 token 摘要：SHA-256 小写十六进制。
pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

/// 判断存储值是否已是 64 位小写十六进制摘要。
pub fn is_hashed(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 生成一次性明文 token。
fn generate_token() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// 规整并校验用户名。
fn normalize_username(username: &str) -> Result<String, AppError> {
    let trimmed = username.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "用户名不能为空",
        ));
    }
    if trimmed.len() < USERNAME_MIN_LEN || trimmed.len() > USERNAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "用户名长度必须在 3-128 之间",
        ));
    }
    if !trimmed
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "用户名只能包含字母、数字、下划线和中划线",
        ));
    }
    Ok(trimmed.to_owned())
}

/// 校验描述长度，None 保持 None。
fn normalize_description(description: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(value) = description else {
        return Ok(None);
    };
    if value.chars().count() > DESCRIPTION_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "描述最多 512 字符",
        ));
    }
    Ok(Some(value.to_owned()))
}

/// 实体转响应，token 为 None 时省略。
fn to_response(model: &cargo_user::Model, token: Option<String>) -> CargoUserResponse {
    CargoUserResponse {
        id: model.id,
        username: model.username.clone(),
        token,
        enabled: model.enabled,
        description: model.description.clone(),
        created_at: model.created_at.with_timezone(&Utc),
        updated_at: model.updated_at.with_timezone(&Utc),
        last_used_at: model.last_used_at.map(|value| value.with_timezone(&Utc)),
    }
}

fn is_unique_violation(error: &DbErr) -> bool {
    match error {
        DbErr::RecordNotInserted => true,
        DbErr::Query(sea_orm::RuntimeErr::Internal(message)) => message.contains("duplicate key"),
        _ => false,
    }
}

fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "Cargo 用户操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_lowercase_sha256() {
        assert_eq!(
            hash_token("secret"),
            "2bb80d537b1da3e38bd30361aa855686bde0eacd7162fef6a25fe97bf527a25b"
        );
    }

    #[test]
    fn hashed_detection_requires_64_lowercase_hex() {
        assert!(is_hashed(&"a".repeat(64)));
        assert!(!is_hashed(&"A".repeat(64)));
        assert!(!is_hashed("abc"));
    }

    #[test]
    fn username_rules_match_java_validation() {
        assert_eq!(
            normalize_username(" ab ").expect_err("应失败").message(),
            "用户名长度必须在 3-128 之间"
        );
        assert_eq!(
            normalize_username("bad name")
                .expect_err("应失败")
                .message(),
            "用户名只能包含字母、数字、下划线和中划线"
        );
        assert_eq!(
            normalize_username("  ").expect_err("应失败").message(),
            "用户名不能为空"
        );
        assert_eq!(normalize_username(" user_1 ").expect("应成功"), "user_1");
    }

    #[test]
    fn description_is_capped_at_512_chars() {
        let long = "字".repeat(513);
        assert!(normalize_description(Some(&long)).is_err());
        assert_eq!(
            normalize_description(Some("")).expect("应成功"),
            Some(String::new())
        );
        assert_eq!(normalize_description(None).expect("应成功"), None);
    }
}
