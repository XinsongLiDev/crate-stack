//! Cargo crate owner 管理。
//!
//! CargoOwnerServiceImpl：owner 列表、增删 owner、发布权限校验与
//! 发布者自动登记。权限规则完全：crate 尚无 owner 时任何启用的
//! Cargo 用户都可成为首个 owner，之后只有既有 owner 能继续管理。

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_infra::entity::cargo_crate_owner::{self, Column as OwnerColumn, Entity as OwnerEntity};
use rsp_infra::entity::cargo_user::{self, Column as UserColumn, Entity as UserEntity};
use rsp_infra::entity::crate_version::{Column as VersionColumn, Entity as VersionEntity};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
    TransactionError, TransactionTrait,
};

use crate::index::CargoIndexPath;
use crate::model::{CargoOwnerListResponse, CargoOwnerMutationResponse, CargoOwnerUserResponse};
use crate::registry::normalize_registry_code;

/// Cargo owner 业务服务。
#[derive(Debug, Clone)]
pub struct CargoOwnerService {
    db: DatabaseConnection,
}

impl CargoOwnerService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 列出 crate owner，按登录名升序。
    pub async fn list_owners(
        &self,
        registry_code: &str,
        crate_name: &str,
    ) -> Result<CargoOwnerListResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let name = CargoIndexPath::parse_crate_name(crate_name)?;
        ensure_crate_exists(&self.db, &registry, &name).await?;
        let owners = load_owners(&self.db, &registry, &name).await?;
        Ok(CargoOwnerListResponse {
            users: owners
                .into_iter()
                .map(|owner| CargoOwnerUserResponse {
                    id: owner.cargo_user_id.unwrap_or(0),
                    login: owner.owner_login,
                    name: None,
                })
                .collect(),
        })
    }

    /// 添加 owner；调用者必须是既有 owner 或成为首个 owner。
    pub async fn add_owners(
        &self,
        registry_code: &str,
        crate_name: &str,
        users: &[String],
        caller_login: Option<&str>,
    ) -> Result<CargoOwnerMutationResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let name = CargoIndexPath::parse_crate_name(crate_name)?;
        ensure_crate_exists(&self.db, &registry, &name).await?;
        let logins = normalize_logins(users)?;
        let caller = normalize_login(caller_login);

        let db = self.db.clone();
        let crate_for_msg = name.clone();
        let added = db
            .transaction(move |txn| {
                Box::pin(async move {
                    let current = load_owners(txn, &registry, &name).await?;
                    let caller_user =
                        require_manage_permission(txn, &current, caller.as_deref()).await?;
                    let mut caller_inserted = false;
                    if current.is_empty() {
                        let user = caller_user.as_ref().ok_or_else(owner_forbidden)?;
                        insert_owner(txn, &registry, &name, user).await?;
                        caller_inserted = true;
                    }
                    let mut added = 0_i64;
                    for login in &logins {
                        let user = find_enabled_user(txn, login).await?;
                        let already = is_owner(&current, &user)
                            || (caller_inserted
                                && caller_user
                                    .as_ref()
                                    .is_some_and(|caller| caller.username == user.username));
                        if already {
                            continue;
                        }
                        insert_owner(txn, &registry, &name, &user).await?;
                        added += 1;
                    }
                    Ok::<i64, AppError>(added)
                })
            })
            .await
            .map_err(map_txn_error)?;

        let msg = if added == 0 {
            "owner 已存在，无需重复添加".to_owned()
        } else {
            format!("已添加 {added} 个 owner 到 crate {crate_for_msg}")
        };
        Ok(CargoOwnerMutationResponse { ok: true, msg })
    }

    /// 移除 owner；不允许移除 crate 的全部 owner。
    pub async fn remove_owners(
        &self,
        registry_code: &str,
        crate_name: &str,
        users: &[String],
        caller_login: Option<&str>,
    ) -> Result<CargoOwnerMutationResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let name = CargoIndexPath::parse_crate_name(crate_name)?;
        ensure_crate_exists(&self.db, &registry, &name).await?;
        let logins = normalize_logins(users)?;
        let caller = normalize_login(caller_login);

        let db = self.db.clone();
        db.transaction(move |txn| {
            Box::pin(async move {
                let current = load_owners(txn, &registry, &name).await?;
                require_manage_permission(txn, &current, caller.as_deref()).await?;
                let removable = logins
                    .iter()
                    .filter(|login| is_owner_login(&current, login))
                    .count();
                if removable >= current.len() {
                    return Err(AppError::new(ErrorCode::CargoOwnerLast));
                }
                for login in &logins {
                    OwnerEntity::delete_many()
                        .filter(OwnerColumn::RegistryCode.eq(registry.as_str()))
                        .filter(OwnerColumn::CrateName.eq(name.as_str()))
                        .filter(OwnerColumn::OwnerLogin.eq(login.as_str()))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                }
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)?;

        Ok(CargoOwnerMutationResponse {
            ok: true,
            msg: "owners successfully removed".to_owned(),
        })
    }

    /// 校验发布者是否有权发布到该 crate。
    pub async fn ensure_publish_allowed(
        &self,
        registry_code: &str,
        crate_name: &str,
        publisher_login: Option<&str>,
    ) -> Result<(), AppError> {
        let owners = load_owners(&self.db, registry_code, crate_name).await?;
        if owners.is_empty() {
            return Ok(());
        }
        let login = normalize_login(publisher_login);
        let user = find_enabled_user(&self.db, login.as_deref().unwrap_or_default()).await?;
        if is_owner(&owners, &user) {
            return Ok(());
        }
        Err(AppError::with_message(
            ErrorCode::CargoOwnerForbidden,
            format!("当前用户不是 crate {crate_name} 的 owner"),
        ))
    }

    /// 发布成功后登记发布者为 owner；已在 owner 列表内时跳过。
    pub async fn register_publisher_owner<C: ConnectionTrait>(
        db: &C,
        registry_code: &str,
        crate_name: &str,
        publisher_login: Option<&str>,
    ) -> Result<(), AppError> {
        let Some(login) = normalize_login(publisher_login) else {
            return Ok(());
        };
        let user = find_enabled_user(db, &login).await?;
        let owners = load_owners(db, registry_code, crate_name).await?;
        if is_owner(&owners, &user) {
            return Ok(());
        }
        insert_owner(db, registry_code, crate_name, &user).await
    }
}

/// 校验 crate 至少存在一个版本记录。
async fn ensure_crate_exists<C: ConnectionTrait>(
    db: &C,
    registry_code: &str,
    crate_name: &str,
) -> Result<(), AppError> {
    let found = VersionEntity::find()
        .filter(VersionColumn::RegistryCode.eq(registry_code))
        .filter(VersionColumn::CrateName.eq(crate_name))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if found.is_none() {
        return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
    }
    Ok(())
}

/// 读取 owner 列表，按登录名升序。
async fn load_owners<C: ConnectionTrait>(
    db: &C,
    registry_code: &str,
    crate_name: &str,
) -> Result<Vec<cargo_crate_owner::Model>, AppError> {
    OwnerEntity::find()
        .filter(OwnerColumn::RegistryCode.eq(registry_code))
        .filter(OwnerColumn::CrateName.eq(crate_name))
        .order_by_asc(OwnerColumn::OwnerLogin)
        .all(db)
        .await
        .map_err(map_db_error)
}

/// 按用户名查询启用的 Cargo 用户。
async fn find_enabled_user<C: ConnectionTrait>(
    db: &C,
    login: &str,
) -> Result<cargo_user::Model, AppError> {
    let found = UserEntity::find()
        .filter(UserColumn::Username.eq(login))
        .filter(UserColumn::Enabled.eq(true))
        .one(db)
        .await
        .map_err(map_db_error)?;
    found.ok_or_else(|| {
        AppError::with_message(
            ErrorCode::ArtifactFileNotFound,
            format!("用户不存在或已禁用: {login}"),
        )
    })
}

/// 校验调用者有权管理 owner，返回调用者用户记录。
async fn require_manage_permission<C: ConnectionTrait>(
    db: &C,
    owners: &[cargo_crate_owner::Model],
    caller_login: Option<&str>,
) -> Result<Option<cargo_user::Model>, AppError> {
    let Some(login) = caller_login else {
        return Err(owner_forbidden());
    };
    let user = find_enabled_user(db, login).await?;
    if owners.is_empty() || is_owner(owners, &user) {
        return Ok(Some(user));
    }
    Err(owner_forbidden())
}

/// 插入一条 owner 记录。
///
/// 并发发布同一 crate 的不同版本时，多个事务可能同时读到空 owner 列表并
/// 尝试登记同一个发布者。这里对唯一索引 `uk_cargo_owner_registry_crate_login`
/// 使用 `ON CONFLICT DO NOTHING`：冲突时不产生数据库错误，既保证 owner 只
/// 登记一条，也避免捕获唯一约束异常导致 Postgres 事务进入 aborted 状态、
/// 连带后续 artifact 登记失败并被回滚成 500。
async fn insert_owner<C: ConnectionTrait>(
    db: &C,
    registry_code: &str,
    crate_name: &str,
    user: &cargo_user::Model,
) -> Result<(), AppError> {
    let active = cargo_crate_owner::ActiveModel {
        registry_code: Set(registry_code.to_owned()),
        crate_name: Set(crate_name.to_owned()),
        cargo_user_id: Set(Some(user.id)),
        owner_login: Set(user.username.clone()),
        created_at: Set(Utc::now().fixed_offset()),
        ..Default::default()
    };
    OwnerEntity::insert(active)
        .on_conflict_do_nothing_on([
            OwnerColumn::RegistryCode,
            OwnerColumn::CrateName,
            OwnerColumn::OwnerLogin,
        ])
        .exec(db)
        .await
        .map(|_| ())
        .map_err(map_db_error)
}

/// 判断用户是否已在 owner 列表内：存在用户 ID 时同时比对 ID 与登录名。
fn is_owner(owners: &[cargo_crate_owner::Model], user: &cargo_user::Model) -> bool {
    owners.iter().any(|owner| match owner.cargo_user_id {
        Some(id) => id == user.id && owner.owner_login == user.username,
        None => owner.owner_login == user.username,
    })
}

/// 仅按登录名判断是否为 owner。
fn is_owner_login(owners: &[cargo_crate_owner::Model], login: &str) -> bool {
    owners.iter().any(|owner| owner.owner_login == login)
}

/// 规整 owner 登录名列表：去空白、去重，空列表报错。
fn normalize_logins(users: &[String]) -> Result<Vec<String>, AppError> {
    if users.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportRegistryLimitExceeded,
            "owner 用户列表不能为空",
        ));
    }
    let mut logins = Vec::with_capacity(users.len());
    for user in users {
        let login = user.trim();
        if login.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportRegistryLimitExceeded,
                "owner 用户不能为空",
            ));
        }
        if !logins.iter().any(|existing: &String| existing == login) {
            logins.push(login.to_owned());
        }
    }
    Ok(logins)
}

/// 空白登录名归一为 None。
fn normalize_login(login: Option<&str>) -> Option<String> {
    login
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 统一的 owner 权限错误。
fn owner_forbidden() -> AppError {
    AppError::with_message(
        ErrorCode::CargoOwnerForbidden,
        "当前用户无权管理该 crate 的 owner",
    )
}

fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "crate owner 操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(login: &str, user_id: Option<i64>) -> cargo_crate_owner::Model {
        cargo_crate_owner::Model {
            id: 1,
            registry_code: "hosted".to_owned(),
            crate_name: "demo".to_owned(),
            cargo_user_id: user_id,
            owner_login: login.to_owned(),
            created_at: Utc::now().fixed_offset(),
        }
    }

    fn user(id: i64, login: &str) -> cargo_user::Model {
        cargo_user::Model {
            id,
            username: login.to_owned(),
            token: String::new(),
            enabled: true,
            description: None,
            created_at: Utc::now().fixed_offset(),
            updated_at: Utc::now().fixed_offset(),
            last_used_at: None,
        }
    }

    #[test]
    fn owner_matching_prefers_user_id_when_present() {
        let owners = vec![owner("alice", Some(7))];
        assert!(is_owner(&owners, &user(7, "alice")));
        assert!(!is_owner(&owners, &user(8, "alice")));
        assert!(is_owner_login(&owners, "alice"));
    }

    #[test]
    fn owner_matching_falls_back_to_login_when_user_id_absent() {
        let owners = vec![owner("bob", None)];
        assert!(is_owner(&owners, &user(9, "bob")));
        assert!(!is_owner(&owners, &user(9, "carol")));
    }

    #[test]
    fn logins_are_trimmed_and_deduplicated() {
        let users = vec![" alice ".to_owned(), "alice".to_owned(), "bob".to_owned()];
        let logins = normalize_logins(&users).expect("应规整成功");
        assert_eq!(logins, vec!["alice".to_owned(), "bob".to_owned()]);
    }

    #[test]
    fn empty_and_blank_logins_are_rejected() {
        assert_eq!(
            normalize_logins(&[]).expect_err("应失败").code(),
            ErrorCode::CargoExportRegistryLimitExceeded
        );
        let blank = vec!["   ".to_owned()];
        assert_eq!(
            normalize_logins(&blank).expect_err("应失败").code(),
            ErrorCode::CargoExportRegistryLimitExceeded
        );
    }
}
