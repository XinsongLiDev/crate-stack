//! 仓库域服务：本地仓库 CRUD 与代理聚合配置。
//!
//! 业务规则逐条，错误码见
//! docs/protocols/errors.md。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Utc;
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_infra::db::error::is_unique_violation;
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, Set, TransactionError,
};

use crate::proxy::ProxyRuntime;
use crate::proxy::model::ProxyProtocolSet;

use super::model::{
    CreateRepositoryRequest, DEFAULT_CARGO_REPOSITORY_CODE, DEFAULT_RUSTUP_REPOSITORY_CODE,
    DESCRIPTION_MAX_LEN, FAILOVER_POLICY_MAX_LEN, NAME_MAX_LEN, ProxyBindingView,
    ProxyMemberRequest, ProxyRepositoryView, RepositoryConfigRequest, RepositoryConfigView,
    RepositoryKind, RepositoryView, normalize_code, normalize_failover_policy, normalize_optional,
};

/// 仓库域服务。
#[derive(Debug, Clone)]
pub struct RepositoryService {
    db: DatabaseConnection,
    runtime: Option<Arc<ProxyRuntime>>,
}

impl RepositoryService {
    /// 由数据库连接构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db, runtime: None }
    }

    /// 注入共享代理运行期状态；仓库或代理成员变更后同步失效端点计划缓存。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    fn invalidate_endpoint_plans(&self) {
        if let Some(runtime) = self.runtime.as_ref() {
            runtime.invalidate_endpoint_plans();
        }
    }

    /// 分页列出本地仓库，按 ID 升序。
    pub async fn list(&self, page: u64, size: u64) -> Result<PageResult<RepositoryView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = repository::Entity::find()
            .order_by_asc(repository::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(RepositoryView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 分页列出仓库及其代理聚合配置。
    pub async fn list_configs(
        &self,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RepositoryConfigView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = repository::Entity::find()
            .order_by_asc(repository::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        // 整页一次性取回绑定与代理，避免每个仓库各发三条查询（N+1）。
        let items = self.build_config_views(&rows).await?;
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询单个仓库的配置聚合。
    pub async fn get_config(&self, repository_id: i64) -> Result<RepositoryConfigView, AppError> {
        let model = self.require_repository(repository_id).await?;
        let mut views = self
            .build_config_views(std::slice::from_ref(&model))
            .await?;
        views
            .pop()
            .ok_or_else(|| AppError::new(ErrorCode::InternalError))
    }

    /// 创建仓库，仅写入基础字段。
    pub async fn create(
        &self,
        request: CreateRepositoryRequest,
    ) -> Result<RepositoryView, AppError> {
        let code = normalize_code(&request.code)?;
        let name = normalize_name(&request.name)?;
        let description = normalize_description(request.description.as_deref())?;
        RepositoryKind::from_code(request.kind)?;
        self.ensure_code_unique(&code).await?;

        let now = cratestack_common::time::now().fixed_offset();
        let active = repository::ActiveModel {
            code: Set(code),
            name: Set(name),
            kind: Set(request.kind),
            description: Set(description),
            enabled: Set(request.enabled),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let model = active.insert(&self.db).await.map_err(map_db_error)?;
        self.invalidate_endpoint_plans();
        Ok(RepositoryView::from_model(&model))
    }

    /// 创建仓库并写入代理聚合成员。
    pub async fn create_config(
        &self,
        request: RepositoryConfigRequest,
    ) -> Result<RepositoryConfigView, AppError> {
        let kind = RepositoryKind::from_code(request.kind)?;
        let code = normalize_code(&request.code)?;
        let name = normalize_name(&request.name)?;
        let description = normalize_description(request.description.as_deref())?;
        self.ensure_code_unique(&code).await?;

        let members = request.proxy_members;
        let normalized = normalize_members(&members)?;

        let now = cratestack_common::time::now().fixed_offset();
        let active = repository::ActiveModel {
            code: Set(code),
            name: Set(name),
            kind: Set(kind.code()),
            description: Set(description),
            enabled: Set(request.enabled),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let service = self.clone();

        let repository_id = transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let model = active.insert(txn).await.map_err(map_db_error)?;
                let validated = service.validate_members(kind, &normalized, txn).await?;
                insert_members(txn, model.id, &validated, now).await?;
                Ok::<i64, AppError>(model.id)
            })
        })
        .await
        .map_err(map_txn_error)?;

        self.invalidate_endpoint_plans();

        self.get_config(repository_id).await
    }

    /// 更新仓库配置：类型与编码不可变更。
    pub async fn update_config(
        &self,
        repository_id: i64,
        request: RepositoryConfigRequest,
    ) -> Result<RepositoryConfigView, AppError> {
        let existing = self.require_repository(repository_id).await?;
        let kind = RepositoryKind::from_code(request.kind)?;
        if existing.kind != kind.code() {
            return Err(AppError::with_message(
                ErrorCode::OperationNotAllowed,
                "仓库类型不可修改",
            ));
        }
        let code = normalize_code(&request.code)?;
        if code != existing.code {
            return Err(AppError::with_message(
                ErrorCode::OperationNotAllowed,
                "仓库编码不可修改",
            ));
        }
        let name = normalize_name(&request.name)?;
        let description = normalize_description(request.description.as_deref())?;

        let members = request.proxy_members;
        let normalized = normalize_members(&members)?;
        let service = self.clone();

        let now = cratestack_common::time::now().fixed_offset();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let mut active: repository::ActiveModel = existing.into();
                active.name = Set(name);
                active.kind = Set(kind.code());
                active.description = Set(description);
                active.enabled = Set(request.enabled);
                active.updated_at = Set(now);
                active.update(txn).await.map_err(map_db_error)?;

                let validated = service.validate_members(kind, &normalized, txn).await?;
                repository_proxy_binding::Entity::delete_many()
                    .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                insert_members(txn, repository_id, &validated, now).await?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)?;

        self.invalidate_endpoint_plans();

        self.get_config(repository_id).await
    }

    /// 删除仓库配置，默认仓库受保护。
    pub async fn delete_config(&self, repository_id: i64) -> Result<(), AppError> {
        let existing = self.require_repository(repository_id).await?;
        if is_default_repository(&existing.code) {
            return Err(AppError::with_message(
                ErrorCode::OperationNotAllowed,
                "默认仓库受保护，不允许删除",
            ));
        }

        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                repository_proxy_binding::Entity::delete_many()
                    .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                repository::Entity::delete_by_id(repository_id)
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)?;
        self.invalidate_endpoint_plans();
        Ok(())
    }

    /// 按 ID 读取仓库，不存在时返回 REPOSITORY_NOT_FOUND。
    async fn require_repository(&self, repository_id: i64) -> Result<repository::Model, AppError> {
        repository::Entity::find_by_id(repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::with_message(ErrorCode::ResourceNotFound, "本地仓库不存在"))
    }

    /// 编码唯一性校验。
    async fn ensure_code_unique(&self, code: &str) -> Result<(), AppError> {
        let found = repository::Entity::find()
            .filter(repository::Column::Code.eq(code.to_owned()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if found.is_some() {
            return Err(AppError::with_message(
                ErrorCode::ResourceDuplicate,
                format!("仓库编码已存在: {code}"),
            ));
        }
        Ok(())
    }

    /// 校验代理成员：去重、存在性与协议匹配。
    async fn validate_members<C: ConnectionTrait>(
        &self,
        kind: RepositoryKind,
        members: &[NormalizedMember],
        txn: &C,
    ) -> Result<Vec<NormalizedMember>, AppError> {
        let mut seen = HashSet::with_capacity(members.len());
        for member in members {
            if !seen.insert(member.proxy_repository_id) {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    format!("代理成员重复: {}", member.proxy_repository_id),
                ));
            }
        }
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = members.iter().map(|m| m.proxy_repository_id).collect();
        let rows = with_row_lock(
            proxy_repository::Entity::find().filter(proxy_repository::Column::Id.is_in(ids)),
            txn.get_database_backend(),
        )
        .all(txn)
        .await
        .map_err(map_db_error)?;
        let found: HashMap<i64, String> = rows
            .into_iter()
            .map(|row| (row.id, row.protocol_types))
            .collect();
        for member in members {
            let Some(protocol_types) = found.get(&member.proxy_repository_id) else {
                return Err(AppError::with_message(
                    ErrorCode::ResourceNotFound,
                    "代理仓库不存在",
                ));
            };
            let protocols = ProxyProtocolSet::parse(protocol_types);
            if !protocols.contains(kind.protocol()) {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    format!(
                        "代理仓库协议不匹配: {} 期望 {} 实际 {}",
                        member.proxy_repository_id,
                        kind.code(),
                        protocols.encoded()
                    ),
                ));
            }
        }
        Ok(members.to_vec())
    }

    /// 批量组装仓库配置聚合视图。
    ///
    /// 无论多少个仓库，固定只发两条查询：整批绑定、整批候选代理。
    /// 候选代理按协议类型一次性取回，同时充当「已绑定代理」的数据来源，
    /// 再在内存里剔除各仓库已绑定的 ID。
    async fn build_config_views(
        &self,
        models: &[repository::Model],
    ) -> Result<Vec<RepositoryConfigView>, AppError> {
        if models.is_empty() {
            return Ok(Vec::new());
        }
        let repository_ids: Vec<i64> = models.iter().map(|model| model.id).collect();
        let bindings = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.is_in(repository_ids))
            .order_by_asc(repository_proxy_binding::Column::Priority)
            .order_by_asc(repository_proxy_binding::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        // 一个代理可同时支持多种协议，无法用单值列过滤，
        // 因此这里取全部代理再在内存里按协议集合筛选。
        let candidates = proxy_repository::Entity::find()
            .order_by_asc(proxy_repository::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        let proxy_map: HashMap<i64, ProxyRepositoryView> = candidates
            .iter()
            .map(|row| (row.id, ProxyRepositoryView::from_model(row)))
            .collect();
        let mut bindings_by_repository: HashMap<i64, Vec<repository_proxy_binding::Model>> =
            HashMap::with_capacity(models.len());
        for binding in bindings {
            bindings_by_repository
                .entry(binding.repository_id)
                .or_default()
                .push(binding);
        }

        let mut views = Vec::with_capacity(models.len());
        for model in models {
            let bindings = bindings_by_repository.remove(&model.id).unwrap_or_default();
            let bound_ids: HashSet<i64> = bindings
                .iter()
                .map(|binding| binding.proxy_repository_id)
                .collect();
            let proxy_members = bindings
                .into_iter()
                .map(|binding| ProxyBindingView {
                    id: binding.id,
                    repository_id: binding.repository_id,
                    proxy_repository_id: binding.proxy_repository_id,
                    priority: binding.priority,
                    failover_policy: binding.failover_policy,
                    enabled: binding.enabled,
                    proxy_repository: proxy_map.get(&binding.proxy_repository_id).cloned(),
                    created_at: binding.created_at.with_timezone(&Utc),
                    updated_at: binding.updated_at.with_timezone(&Utc),
                })
                .collect();
            let kind = RepositoryKind::from_code(model.kind).ok();
            let available = candidates
                .iter()
                .filter(|proxy| {
                    kind.map(|kind| {
                        ProxyProtocolSet::parse(&proxy.protocol_types).contains(kind.protocol())
                    })
                    .unwrap_or(false)
                        && !bound_ids.contains(&proxy.id)
                })
                .filter_map(|proxy| proxy_map.get(&proxy.id).cloned())
                .collect();
            views.push(RepositoryConfigView {
                repository: RepositoryView::from_model(model),
                proxy_members,
                available_proxy_repositories: available,
            });
        }
        Ok(views)
    }
}

/// 规整后的代理成员。
#[derive(Debug, Clone)]
struct NormalizedMember {
    proxy_repository_id: i64,
    priority: i32,
    failover_policy: String,
    enabled: bool,
}

/// 规整代理成员列表：按数组顺序重排优先级，并校验失败策略长度。
///
/// 优先级不再由客户端填写，数组下标即优先级（从 0 递增），这样前端拖动排序
/// 就等价于提交顺序，不会出现手填数字重复或与展示顺序不一致。
fn normalize_members(members: &[ProxyMemberRequest]) -> Result<Vec<NormalizedMember>, AppError> {
    members
        .iter()
        .enumerate()
        .map(|(index, member)| {
            let policy = normalize_failover_policy(member.failover_policy.as_deref());
            if policy.len() > FAILOVER_POLICY_MAX_LEN {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    format!("失败切换策略长度不能超过 {FAILOVER_POLICY_MAX_LEN}"),
                ));
            }
            Ok(NormalizedMember {
                proxy_repository_id: member.proxy_repository_id,
                priority: i32::try_from(index).unwrap_or(i32::MAX),
                failover_policy: policy,
                enabled: member.enabled,
            })
        })
        .collect()
}

/// 在事务内批量写入代理成员。
async fn insert_members<C>(
    db: &C,
    repository_id: i64,
    members: &[NormalizedMember],
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), AppError>
where
    C: ConnectionTrait,
{
    if members.is_empty() {
        return Ok(());
    }
    let rows: Vec<repository_proxy_binding::ActiveModel> = members
        .iter()
        .map(|member| repository_proxy_binding::ActiveModel {
            repository_id: Set(repository_id),
            proxy_repository_id: Set(member.proxy_repository_id),
            priority: Set(member.priority),
            failover_policy: Set(member.failover_policy.clone()),
            enabled: Set(member.enabled),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        })
        .collect();
    repository_proxy_binding::Entity::insert_many(rows)
        .exec(db)
        .await
        .map_err(map_db_error)?;
    Ok(())
}

/// 判断是否为受保护的默认仓库。
fn is_default_repository(code: &str) -> bool {
    code == DEFAULT_CARGO_REPOSITORY_CODE || code == DEFAULT_RUSTUP_REPOSITORY_CODE
}

/// 规整仓库名称，空白视为非法。
fn normalize_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "仓库名称不能为空",
        ));
    }
    if trimmed.chars().count() > NAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("仓库名称长度不能超过 {NAME_MAX_LEN}"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 规整仓库说明，超长视为非法。
fn normalize_description(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let value = normalize_optional(raw);
    if let Some(text) = value.as_deref()
        && text.chars().count() > DESCRIPTION_MAX_LEN
    {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!("仓库说明长度不能超过 {DESCRIPTION_MAX_LEN}"),
        ));
    }
    Ok(value)
}

/// 将事务错误拆解为业务错误或数据库错误。
fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

/// 将数据库错误映射为统一内部错误，保留诊断信息用于日志。
fn map_db_error(error: DbErr) -> AppError {
    if is_unique_violation(&error) {
        tracing::warn!(error = %error, "数据库唯一约束冲突");
        return AppError::with_message(ErrorCode::ResourceDuplicate, "仓库配置已存在");
    }
    tracing::error!(error = %error, "数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
