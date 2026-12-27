//! 代理绑定：本地仓库到代理仓库的绑定维护与视图组装。

use std::collections::HashMap;

use chrono::Utc;
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set,
};

use super::super::model::{
    CreateBindingRequest, ProxyProtocolSet, ProxyProtocolType, UpdateBindingRequest,
};
use super::ProxyService;
use super::shared::map_db_error;
use crate::repository::model::{ProxyBindingView, ProxyRepositoryView, normalize_failover_policy};

impl ProxyService {
    /// 列出本地仓库的全部代理绑定。
    pub async fn list_bindings(
        &self,
        repository_id: i64,
    ) -> Result<Vec<ProxyBindingView>, AppError> {
        self.require_repository(repository_id).await?;
        let bindings = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
            .order_by_asc(repository_proxy_binding::Column::Priority)
            .order_by_asc(repository_proxy_binding::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        self.binding_views(&bindings).await
    }

    /// 分页列出本地仓库的代理绑定。
    pub async fn list_bindings_page(
        &self,
        repository_id: i64,
        page: u64,
        size: u64,
    ) -> Result<PageResult<ProxyBindingView>, AppError> {
        self.require_repository(repository_id).await?;
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
            .order_by_asc(repository_proxy_binding::Column::Priority)
            .order_by_asc(repository_proxy_binding::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = self.binding_views(&rows).await?;
        Ok(PageResult::new(items, page, size, total))
    }

    /// 创建代理绑定。
    pub async fn create_binding(
        &self,
        request: CreateBindingRequest,
    ) -> Result<ProxyBindingView, AppError> {
        let repository = self.require_repository(request.repository_id).await?;
        let proxy = self.require_proxy(request.proxy_repository_id).await?;
        if !supports_repository(&proxy, repository.kind) {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryExportFileCorrupted,
                "本地仓库与代理仓库的协议类型不匹配",
            ));
        }
        self.ensure_binding_unique(repository.id, proxy.id).await?;

        let now = cratestack_common::time::now().fixed_offset();
        let active = repository_proxy_binding::ActiveModel {
            repository_id: Set(repository.id),
            proxy_repository_id: Set(proxy.id),
            priority: Set(request.priority),
            failover_policy: Set(normalize_failover_policy(
                request.failover_policy.as_deref(),
            )),
            enabled: Set(request.enabled),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let model = active.insert(&self.db).await.map_err(map_db_error)?;
        self.runtime.invalidate_endpoint_plans();
        Ok(binding_view(&model, Some(&proxy)))
    }

    /// 更新代理绑定。
    pub async fn update_binding(
        &self,
        binding_id: i64,
        request: UpdateBindingRequest,
    ) -> Result<ProxyBindingView, AppError> {
        let existing = self.require_binding(binding_id).await?;
        let now = cratestack_common::time::now().fixed_offset();
        let mut active: repository_proxy_binding::ActiveModel = existing.into();
        active.priority = Set(request.priority);
        active.failover_policy = Set(normalize_failover_policy(
            request.failover_policy.as_deref(),
        ));
        active.enabled = Set(request.enabled);
        active.updated_at = Set(now);
        let model = active.update(&self.db).await.map_err(map_db_error)?;
        let proxy = proxy_repository::Entity::find_by_id(model.proxy_repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        self.runtime.invalidate_endpoint_plans();
        Ok(binding_view(&model, proxy.as_ref()))
    }

    /// 删除代理绑定，默认绑定受保护。
    pub async fn delete_binding(&self, binding_id: i64) -> Result<(), AppError> {
        let existing = self.require_binding(binding_id).await?;
        let repository = repository::Entity::find_by_id(existing.repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let proxy = proxy_repository::Entity::find_by_id(existing.proxy_repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if let (Some(repository), Some(proxy)) = (repository.as_ref(), proxy.as_ref())
            && is_default_binding(&repository.code, &proxy.code)
        {
            return Err(AppError::new(ErrorCode::DefaultProxyBindingDeleteDenied));
        }
        repository_proxy_binding::Entity::delete_by_id(binding_id)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        self.runtime.invalidate_endpoint_plans();
        Ok(())
    }

    /// 批量组装绑定视图。
    pub(super) async fn binding_views(
        &self,
        bindings: &[repository_proxy_binding::Model],
    ) -> Result<Vec<ProxyBindingView>, AppError> {
        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = bindings.iter().map(|row| row.proxy_repository_id).collect();
        let proxies = proxy_repository::Entity::find()
            .filter(proxy_repository::Column::Id.is_in(ids))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let map: HashMap<i64, proxy_repository::Model> =
            proxies.into_iter().map(|row| (row.id, row)).collect();
        Ok(bindings
            .iter()
            .map(|binding| binding_view(binding, map.get(&binding.proxy_repository_id)))
            .collect())
    }
}

/// 组装单条绑定视图。
pub(super) fn binding_view(
    binding: &repository_proxy_binding::Model,
    proxy: Option<&proxy_repository::Model>,
) -> ProxyBindingView {
    ProxyBindingView {
        id: binding.id,
        repository_id: binding.repository_id,
        proxy_repository_id: binding.proxy_repository_id,
        priority: binding.priority,
        failover_policy: binding.failover_policy.clone(),
        enabled: binding.enabled,
        proxy_repository: proxy.map(ProxyRepositoryView::from_model),
        created_at: binding.created_at.with_timezone(&Utc),
        updated_at: binding.updated_at.with_timezone(&Utc),
    }
}

/// 判断是否为受保护的默认绑定。
fn is_default_binding(repository_code: &str, proxy_code: &str) -> bool {
    (repository_code == crate::repository::model::DEFAULT_CARGO_REPOSITORY_CODE
        && proxy_code == super::DEFAULT_CARGO_PROXY_CODE)
        || (repository_code == crate::repository::model::DEFAULT_RUSTUP_REPOSITORY_CODE
            && proxy_code == super::DEFAULT_RUSTUP_PROXY_CODE)
}

/// 代理仓库是否支持指定仓库类型对应的协议。
pub(super) fn supports_repository(proxy: &proxy_repository::Model, kind: i32) -> bool {
    ProxyProtocolType::from_code(kind)
        .map(|protocol| ProxyProtocolSet::parse(&proxy.protocol_types).contains(protocol))
        .unwrap_or(false)
}
