//! 端点连通性测试：覆盖全部有效端点、单个代理仓库与单条绑定。

use cratestack_common::AppError;
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

use super::super::model::{
    ProxyEndpointKind, ProxyEndpointTestView, ProxyProtocolSet, ProxyProtocolType, ProxyTestView,
};
use super::super::support;
use super::ProxyService;
use super::shared::{
    apply_outcome, context_row, map_db_error, probe_relative_path, probe_timeout_ms,
    supports_endpoint,
};

impl ProxyService {
    /// 测试全部有效端点。
    pub async fn test_effective_endpoints(&self) -> Result<ProxyTestView, AppError> {
        let repositories = repository::Entity::find()
            .order_by_asc(repository::Column::Kind)
            .order_by_asc(repository::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        let mut results: Vec<ProxyEndpointTestView> = Vec::new();
        let mut tested_proxies: Vec<i64> = Vec::new();

        for repository in repositories.iter().filter(|row| row.enabled) {
            let protocol = ProxyProtocolType::from_code(repository.kind)?;
            for kind in support::endpoint_kinds(protocol) {
                let rows = self
                    .test_repository_endpoint_kind(repository, kind, &mut tested_proxies)
                    .await?;
                results.extend(rows);
            }
        }

        let proxies = proxy_repository::Entity::find()
            .order_by_asc(proxy_repository::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        for proxy in proxies
            .iter()
            .filter(|row| !tested_proxies.contains(&row.id))
        {
            results.extend(self.test_proxy_endpoints(proxy).await?);
        }

        Ok(ProxyTestView {
            enabled: !results.is_empty(),
            endpoints: results,
        })
    }

    /// 测试单个代理仓库的全部端点。
    pub async fn test_proxy_repository(
        &self,
        proxy_repository_id: i64,
    ) -> Result<ProxyTestView, AppError> {
        let proxy = self.require_proxy(proxy_repository_id).await?;
        let endpoints = self.test_proxy_endpoints(&proxy).await?;
        Ok(ProxyTestView {
            enabled: !endpoints.is_empty(),
            endpoints,
        })
    }

    /// 测试某本地仓库某端点类型下的全部启用绑定。
    async fn test_repository_endpoint_kind(
        &self,
        repository: &repository::Model,
        kind: ProxyEndpointKind,
        tested_proxies: &mut Vec<i64>,
    ) -> Result<Vec<ProxyEndpointTestView>, AppError> {
        let bindings = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.eq(repository.id))
            .filter(repository_proxy_binding::Column::Enabled.eq(true))
            .order_by_asc(repository_proxy_binding::Column::Priority)
            .order_by_asc(repository_proxy_binding::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;

        if bindings.is_empty() {
            let mut row = context_row(kind, None, Some(repository), None);
            row.message = "没有启用的代理绑定".to_owned();
            return Ok(vec![row]);
        }

        let mut rows = Vec::with_capacity(bindings.len());
        for binding in &bindings {
            tested_proxies.push(binding.proxy_repository_id);
            rows.push(
                self.test_binding_endpoint(repository, binding, kind)
                    .await?,
            );
        }
        Ok(rows)
    }

    /// 测试单条绑定下的端点。
    async fn test_binding_endpoint(
        &self,
        repository: &repository::Model,
        binding: &repository_proxy_binding::Model,
        kind: ProxyEndpointKind,
    ) -> Result<ProxyEndpointTestView, AppError> {
        let proxy = proxy_repository::Entity::find_by_id(binding.proxy_repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let Some(proxy) = proxy else {
            let mut row = context_row(kind, None, Some(repository), Some(binding));
            row.message = "绑定的代理仓库不存在".to_owned();
            return Ok(row);
        };
        if !supports_endpoint(&proxy, kind) {
            let mut row = context_row(kind, Some(&proxy), Some(repository), Some(binding));
            row.name = format!("{} / {}", kind.label(), proxy.code);
            row.message = "代理仓库协议与本地仓库端点不匹配".to_owned();
            return Ok(row);
        }
        Ok(self
            .test_proxy_endpoint(&proxy, kind, Some(repository), Some(binding))
            .await)
    }

    /// 测试单个代理仓库的全部端点。
    async fn test_proxy_endpoints(
        &self,
        proxy: &proxy_repository::Model,
    ) -> Result<Vec<ProxyEndpointTestView>, AppError> {
        let protocols = ProxyProtocolSet::parse(&proxy.protocol_types);
        let mut rows = Vec::with_capacity(4);
        for protocol in protocols.protocols() {
            for kind in support::endpoint_kinds(protocol) {
                rows.push(self.test_proxy_endpoint(proxy, kind, None, None).await);
            }
        }
        Ok(rows)
    }

    /// 探测单个代理端点。
    async fn test_proxy_endpoint(
        &self,
        proxy: &proxy_repository::Model,
        kind: ProxyEndpointKind,
        repository: Option<&repository::Model>,
        binding: Option<&repository_proxy_binding::Model>,
    ) -> ProxyEndpointTestView {
        let mut row = context_row(kind, Some(proxy), repository, binding);
        row.name = format!("{} / {}", kind.label(), proxy.code);
        let Some(root) = support::endpoint_upstream_root(proxy, kind) else {
            row.message = "上游根地址未配置".to_owned();
            return row;
        };
        row.upstream_root = Some(root.clone());
        row.probe_path = Some(kind.probe_path().to_owned());
        if !proxy.enabled {
            row.message = "代理仓库已禁用".to_owned();
            return row;
        }
        if let Err(error) = support::ensure_capability_allowed(&self.config, kind) {
            row.message = error.message().to_owned();
            return row;
        }
        let relative = probe_relative_path(&root, kind);
        let outcome = self
            .prober
            .probe(&root, &relative, probe_timeout_ms(proxy))
            .await;
        apply_outcome(&mut row, outcome);
        row
    }
}
