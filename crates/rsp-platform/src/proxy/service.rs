//! 代理仓库域服务：代理仓库 CRUD、绑定维护与端点连通性测试。
//!
//! 业务规则逐条，错误码见
//! docs/protocols/errors.md。

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_config::Config;
use rsp_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, Set, TransactionError, TransactionTrait,
};

use super::discovery::{self, UpstreamDiscovery};
use super::endpoint::{EffectiveProxyEndpoint, endpoint_of, usable_endpoints};
use super::model::{
    CreateBindingRequest, CreateProxyRepositoryRequest, ProxyEndpointKind, ProxyEndpointTestView,
    ProxyFields, ProxyProtocolSet, ProxyProtocolType, ProxyRepositoryPageView, ProxyTestView,
    ProxyUpstreamDiscoveryView, ProxyUpstreamPresetView, UpdateBindingRequest,
    UpdateProxyRepositoryRequest,
};
use super::preset::ProxyPresetRegistry;
use super::probe::{ProbeOutcome, UpstreamProber};
use super::support;
use crate::repository::model::{
    ProxyBindingView, ProxyRepositoryView, normalize_code, normalize_failover_policy,
};

/// 默认 Cargo 代理仓库编码。
///
/// 取内置预设顺序的第一条（国内低延迟镜像优先），见
/// `crate::proxy::preset::PRESETS`；它只作为播种时的首选，之后由用户在
/// 仓库成员顺序里调整。
pub const DEFAULT_CARGO_PROXY_CODE: &str = "rsproxy";
/// 默认 rustup 代理仓库编码。
pub const DEFAULT_RUSTUP_PROXY_CODE: &str = "rsproxy";
/// Cargo crates 端点探测用的 crate 名。
const PROBE_CRATE_NAME: &str = "cfg-if";
/// Cargo crates 端点探测用的 crate 版本。
const PROBE_CRATE_VERSION: &str = "1.0.0";

/// 代理仓库域服务。
#[derive(Debug, Clone)]
pub struct ProxyService {
    db: DatabaseConnection,
    config: Config,
    discovery: UpstreamDiscovery,
    prober: UpstreamProber,
    presets: Arc<ProxyPresetRegistry>,
}

impl ProxyService {
    /// 由数据库连接与运行配置构造，使用进程级预设注册表。
    ///
    /// 预设由启动期从 `[proxy.presets] external_path` 加载，领域层无需感知配置来源；
    /// 未安装时 `super::runtime::presets` 回退内置预设。
    pub fn new(db: DatabaseConnection, config: Config) -> Result<Self, AppError> {
        Self::with_presets(db, config, super::runtime::presets())
    }

    /// 由数据库连接、运行配置与预设注册表构造。
    pub fn with_presets(
        db: DatabaseConnection,
        config: Config,
        presets: Arc<ProxyPresetRegistry>,
    ) -> Result<Self, AppError> {
        Ok(Self {
            db,
            config,
            discovery: UpstreamDiscovery::with_presets(Arc::clone(&presets))?,
            prober: UpstreamProber::new()?,
            presets,
        })
    }

    /// 分页列出代理仓库，按 ID 升序。
    pub async fn list(
        &self,
        page: u64,
        size: u64,
    ) -> Result<PageResult<ProxyRepositoryPageView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let paginator = proxy_repository::Entity::find()
            .order_by_asc(proxy_repository::Column::Id)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(ProxyRepositoryView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 创建代理仓库。
    pub async fn create(
        &self,
        request: CreateProxyRepositoryRequest,
    ) -> Result<ProxyRepositoryView, AppError> {
        let mut fields = request.into_fields()?;
        let raw_code = fields.code.clone().unwrap_or_default();
        let code = normalize_code(&raw_code)?;
        let protocols = fields.protocols;
        fields.name = normalize_name(&fields.name)?;
        self.ensure_code_unique(&code).await?;

        support::apply_network_defaults(&mut fields);
        support::validate_fields(&fields)?;
        support::validate_http_proxy_url(fields.http_proxy_url.as_deref())?;
        self.apply_discovered_endpoints(&mut fields, protocols)
            .await?;
        support::validate_protocol_urls(
            protocols,
            fields.cargo_index_url.as_deref(),
            fields.cargo_crates_url.as_deref(),
            fields.rustup_dist_url.as_deref(),
            fields.rustup_update_url.as_deref(),
        )?;

        let now = Utc::now().fixed_offset();
        let active = proxy_repository::ActiveModel {
            code: Set(code),
            name: Set(fields.name.clone()),
            protocol_types: Set(protocols.encoded()),
            upstream_base_url: Set(fields.upstream_base_url.clone()),
            cargo_index_url: Set(fields.cargo_index_url.clone()),
            cargo_crates_url: Set(fields.cargo_crates_url.clone()),
            rustup_dist_url: Set(fields.rustup_dist_url.clone()),
            rustup_update_url: Set(fields.rustup_update_url.clone()),
            enabled: Set(fields.enabled),
            connect_timeout_ms: Set(fields.connect_timeout_ms),
            read_timeout_ms: Set(fields.read_timeout_ms),
            response_timeout_ms: Set(fields.response_timeout_ms),
            download_idle_timeout_ms: Set(fields.download_idle_timeout_ms),
            download_total_timeout_ms: Set(fields.download_total_timeout_ms),
            retry_count: Set(fields.retry_count),
            retry_backoff_ms: Set(fields.retry_backoff_ms),
            max_redirects: Set(fields.max_redirects),
            max_concurrent_downloads: Set(fields.max_concurrent_downloads),
            http_proxy_url: Set(fields.http_proxy_url.clone()),
            tls_verify: Set(fields.tls_verify),
            user_agent: Set(fields.user_agent.clone()),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let model = active.insert(&self.db).await.map_err(map_db_error)?;
        Ok(ProxyRepositoryView::from_model(&model))
    }

    /// 更新代理仓库，编码不可变更。
    pub async fn update(
        &self,
        proxy_repository_id: i64,
        request: UpdateProxyRepositoryRequest,
    ) -> Result<ProxyRepositoryView, AppError> {
        let existing = self.require_proxy(proxy_repository_id).await?;
        let mut fields = request.into_fields()?;
        let protocols = fields.protocols;
        if ProxyProtocolSet::parse(&existing.protocol_types) != protocols {
            self.validate_protocol_against_bindings(proxy_repository_id, protocols)
                .await?;
        }
        fields.name = normalize_name(&fields.name)?;
        fields.http_proxy_url = support::preserve_masked_credentials(
            fields.http_proxy_url.as_deref(),
            existing.http_proxy_url.as_deref(),
        )?;

        support::apply_network_defaults(&mut fields);
        support::validate_fields(&fields)?;
        support::validate_http_proxy_url(fields.http_proxy_url.as_deref())?;
        self.apply_discovered_endpoints(&mut fields, protocols)
            .await?;
        support::validate_protocol_urls(
            protocols,
            fields.cargo_index_url.as_deref(),
            fields.cargo_crates_url.as_deref(),
            fields.rustup_dist_url.as_deref(),
            fields.rustup_update_url.as_deref(),
        )?;

        let now = Utc::now().fixed_offset();
        let mut active: proxy_repository::ActiveModel = existing.into();
        active.name = Set(fields.name.clone());
        active.protocol_types = Set(protocols.encoded());
        active.upstream_base_url = Set(fields.upstream_base_url.clone());
        active.cargo_index_url = Set(fields.cargo_index_url.clone());
        active.cargo_crates_url = Set(fields.cargo_crates_url.clone());
        active.rustup_dist_url = Set(fields.rustup_dist_url.clone());
        active.rustup_update_url = Set(fields.rustup_update_url.clone());
        active.enabled = Set(fields.enabled);
        active.connect_timeout_ms = Set(fields.connect_timeout_ms);
        active.read_timeout_ms = Set(fields.read_timeout_ms);
        active.response_timeout_ms = Set(fields.response_timeout_ms);
        active.download_idle_timeout_ms = Set(fields.download_idle_timeout_ms);
        active.download_total_timeout_ms = Set(fields.download_total_timeout_ms);
        active.retry_count = Set(fields.retry_count);
        active.retry_backoff_ms = Set(fields.retry_backoff_ms);
        active.max_redirects = Set(fields.max_redirects);
        active.max_concurrent_downloads = Set(fields.max_concurrent_downloads);
        active.http_proxy_url = Set(fields.http_proxy_url.clone());
        active.tls_verify = Set(fields.tls_verify);
        active.user_agent = Set(fields.user_agent.clone());
        active.updated_at = Set(now);
        let model = active.update(&self.db).await.map_err(map_db_error)?;
        Ok(ProxyRepositoryView::from_model(&model))
    }

    /// 删除代理仓库及其绑定，默认代理仓库受保护。
    pub async fn delete(&self, proxy_repository_id: i64) -> Result<(), AppError> {
        let existing = self.require_proxy(proxy_repository_id).await?;
        if is_default_proxy(&existing.code) {
            return Err(AppError::new(ErrorCode::DefaultProxyRepositoryDeleteDenied));
        }
        let db = self.db.clone();
        db.transaction(move |txn| {
            Box::pin(async move {
                repository_proxy_binding::Entity::delete_many()
                    .filter(
                        repository_proxy_binding::Column::ProxyRepositoryId.eq(proxy_repository_id),
                    )
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                proxy_repository::Entity::delete_by_id(proxy_repository_id)
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok::<(), AppError>(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 发现镜像地址的上游端点。
    pub async fn discover(&self, url: &str) -> Result<ProxyUpstreamDiscoveryView, AppError> {
        self.discovery.discover(url).await
    }

    /// 列出上游预设。
    pub fn presets(&self) -> Vec<ProxyUpstreamPresetView> {
        self.presets.list_views()
    }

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
                ErrorCode::ProxyRepositoryProtocolMismatch,
                "本地仓库与代理仓库的协议类型不匹配",
            ));
        }
        self.ensure_binding_unique(repository.id, proxy.id).await?;

        let now = Utc::now().fixed_offset();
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
        Ok(binding_view(&model, Some(&proxy)))
    }

    /// 更新代理绑定。
    pub async fn update_binding(
        &self,
        binding_id: i64,
        request: UpdateBindingRequest,
    ) -> Result<ProxyBindingView, AppError> {
        let existing = self.require_binding(binding_id).await?;
        let now = Utc::now().fixed_offset();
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
        Ok(())
    }

    /// 解析某仓库某端点类型下的生效端点，按绑定优先级升序。
    ///
    /// 仓库不存在或未启用时返回空列表；代理仓库缺失、禁用或协议不匹配的绑定
    /// 仍会保留占位行，但会被 `usable_endpoints` 过滤掉。
    pub async fn effective_endpoints(
        &self,
        repository_code: &str,
        kind: ProxyEndpointKind,
    ) -> Result<Vec<EffectiveProxyEndpoint>, AppError> {
        let code = normalize_code(repository_code)?;
        let Some(repository) = repository::Entity::find()
            .filter(repository::Column::Code.eq(code))
            .one(&self.db)
            .await
            .map_err(map_db_error)?
        else {
            return Ok(Vec::new());
        };
        if !repository.enabled {
            return Ok(Vec::new());
        }
        let bindings = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.eq(repository.id))
            .filter(repository_proxy_binding::Column::Enabled.eq(true))
            .order_by_asc(repository_proxy_binding::Column::Priority)
            .order_by_asc(repository_proxy_binding::Column::Id)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let proxy_ids = bindings
            .iter()
            .map(|row| row.proxy_repository_id)
            .collect::<Vec<_>>();
        let proxies = proxy_repository::Entity::find()
            .filter(proxy_repository::Column::Id.is_in(proxy_ids))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut by_id = HashMap::new();
        for proxy in proxies {
            by_id.insert(proxy.id, proxy);
        }
        let rows = bindings
            .iter()
            .map(|binding| {
                endpoint_of(
                    &repository.code,
                    kind,
                    binding,
                    by_id.get(&binding.proxy_repository_id),
                )
            })
            .collect::<Vec<_>>();
        Ok(usable_endpoints(&rows).into_iter().cloned().collect())
    }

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

    /// 根据基础地址补全缺失的端点。
    async fn apply_discovered_endpoints(
        &self,
        fields: &mut ProxyFields,
        protocols: ProxyProtocolSet,
    ) -> Result<(), AppError> {
        let Some(base) = fields.upstream_base_url.clone() else {
            return Ok(());
        };
        let normalized = discovery::normalize_base_url(&base)?;
        fields.upstream_base_url = Some(normalized.clone());

        let missing = protocols
            .protocols()
            .into_iter()
            .any(|protocol| match protocol {
                ProxyProtocolType::Cargo => {
                    is_blank(fields.cargo_index_url.as_deref())
                        || is_blank(fields.cargo_crates_url.as_deref())
                }
                ProxyProtocolType::Rustup => {
                    is_blank(fields.rustup_dist_url.as_deref())
                        || is_blank(fields.rustup_update_url.as_deref())
                }
            });
        if !missing {
            return Ok(());
        }

        let discovered = self.discovery.discover(&normalized).await?;
        for endpoint in discovered.endpoints {
            let target = match endpoint.kind {
                1 => &mut fields.cargo_index_url,
                2 => &mut fields.cargo_crates_url,
                3 => &mut fields.rustup_dist_url,
                4 => &mut fields.rustup_update_url,
                _ => continue,
            };
            if is_blank(target.as_deref()) {
                *target = Some(endpoint.url);
            }
        }
        Ok(())
    }

    /// 校验协议变更不会破坏既有绑定。
    async fn validate_protocol_against_bindings(
        &self,
        proxy_repository_id: i64,
        protocols: ProxyProtocolSet,
    ) -> Result<(), AppError> {
        let bindings = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::ProxyRepositoryId.eq(proxy_repository_id))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if bindings.is_empty() {
            return Ok(());
        }
        let ids: Vec<i64> = bindings.iter().map(|row| row.repository_id).collect();
        let repositories = repository::Entity::find()
            .filter(repository::Column::Id.is_in(ids))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let lost = repositories.iter().any(|row| {
            ProxyProtocolType::from_code(row.kind)
                .map(|protocol| !protocols.contains(protocol))
                .unwrap_or(true)
        });
        if lost {
            return Err(AppError::with_message(
                ErrorCode::ProxyRepositoryProtocolMismatch,
                "代理协议变更会使现有本地仓库绑定失效",
            ));
        }
        Ok(())
    }

    /// 批量组装绑定视图。
    async fn binding_views(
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

    /// 按 ID 读取代理仓库。
    async fn require_proxy(
        &self,
        proxy_repository_id: i64,
    ) -> Result<proxy_repository::Model, AppError> {
        proxy_repository::Entity::find_by_id(proxy_repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ProxyRepositoryNotFound, "代理仓库不存在")
            })
    }

    /// 按 ID 读取本地仓库。
    async fn require_repository(&self, repository_id: i64) -> Result<repository::Model, AppError> {
        repository::Entity::find_by_id(repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::with_message(ErrorCode::RepositoryNotFound, "本地仓库不存在"))
    }

    /// 按 ID 读取绑定。
    async fn require_binding(
        &self,
        binding_id: i64,
    ) -> Result<repository_proxy_binding::Model, AppError> {
        repository_proxy_binding::Entity::find_by_id(binding_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::RepositoryProxyBindingNotFound, "代理绑定不存在")
            })
    }

    /// 代理仓库编码唯一性校验。
    async fn ensure_code_unique(&self, code: &str) -> Result<(), AppError> {
        let found = proxy_repository::Entity::find()
            .filter(proxy_repository::Column::Code.eq(code.to_owned()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if found.is_some() {
            return Err(AppError::with_message(
                ErrorCode::ProxyRepositoryCodeExists,
                format!("代理仓库编码已存在: {code}"),
            ));
        }
        Ok(())
    }

    /// 绑定唯一性校验。
    async fn ensure_binding_unique(
        &self,
        repository_id: i64,
        proxy_repository_id: i64,
    ) -> Result<(), AppError> {
        let found = repository_proxy_binding::Entity::find()
            .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
            .filter(repository_proxy_binding::Column::ProxyRepositoryId.eq(proxy_repository_id))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if found.is_some() {
            return Err(AppError::with_message(
                ErrorCode::RepositoryProxyBindingExists,
                "代理绑定已存在",
            ));
        }
        Ok(())
    }
}

/// 组装单条绑定视图。
fn binding_view(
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

/// 构造带上下文的测试结果行。
fn context_row(
    kind: ProxyEndpointKind,
    proxy: Option<&proxy_repository::Model>,
    repository: Option<&repository::Model>,
    binding: Option<&repository_proxy_binding::Model>,
) -> ProxyEndpointTestView {
    ProxyEndpointTestView {
        endpoint_type: Some(kind.code()),
        name: kind.label().to_owned(),
        upstream_root: None,
        probe_path: None,
        probe_url: None,
        success: false,
        status_code: None,
        elapsed_millis: 0,
        message: String::new(),
        repository_id: repository.map(|row| row.id),
        repository_code: repository.map(|row| row.code.clone()),
        repository_name: repository.map(|row| row.name.clone()),
        proxy_repository_id: proxy
            .map(|row| row.id)
            .or(binding.map(|row| row.proxy_repository_id)),
        proxy_repository_code: proxy.map(|row| row.code.clone()),
        proxy_repository_name: proxy.map(|row| row.name.clone()),
        binding_id: binding.map(|row| row.id),
        priority: binding.map(|row| row.priority),
        binding_enabled: binding.map(|row| row.enabled),
        proxy_repository_enabled: proxy.map(|row| row.enabled),
    }
}

/// 把探测结果写入测试行。
fn apply_outcome(row: &mut ProxyEndpointTestView, outcome: ProbeOutcome) {
    row.probe_url = outcome.probe_url;
    row.success = outcome.success;
    row.status_code = outcome.status_code;
    row.elapsed_millis = outcome.elapsed_millis;
    row.message = outcome.message;
}

/// 端点探测的相对路径。
fn probe_relative_path(root: &str, kind: ProxyEndpointKind) -> String {
    match kind {
        ProxyEndpointKind::CargoCrates => {
            support::cargo_crate_download_path(root, PROBE_CRATE_NAME, PROBE_CRATE_VERSION)
        }
        ProxyEndpointKind::RustupDist => support::rustup_dist_path(root, kind.probe_path()),
        _ => kind.probe_path().to_owned(),
    }
}

/// 探测超时：响应超时与读取超时取较小值。
fn probe_timeout_ms(proxy: &proxy_repository::Model) -> i32 {
    let response = proxy
        .response_timeout_ms
        .filter(|value| *value > 0)
        .unwrap_or(support::DEFAULT_RESPONSE_TIMEOUT_MS);
    let read = proxy
        .read_timeout_ms
        .filter(|value| *value > 0)
        .unwrap_or(response);
    response.min(read)
}

/// 代理仓库是否支持指定仓库类型对应的协议。
fn supports_repository(proxy: &proxy_repository::Model, kind: i32) -> bool {
    ProxyProtocolType::from_code(kind)
        .map(|protocol| ProxyProtocolSet::parse(&proxy.protocol_types).contains(protocol))
        .unwrap_or(false)
}

/// 代理仓库是否支持指定端点类型对应的协议。
fn supports_endpoint(proxy: &proxy_repository::Model, kind: ProxyEndpointKind) -> bool {
    ProxyProtocolSet::parse(&proxy.protocol_types).contains(kind.protocol())
}

/// 判断是否为受保护的默认代理仓库。
fn is_default_proxy(code: &str) -> bool {
    code == DEFAULT_CARGO_PROXY_CODE || code == DEFAULT_RUSTUP_PROXY_CODE
}

/// 判断是否为受保护的默认绑定。
fn is_default_binding(repository_code: &str, proxy_code: &str) -> bool {
    (repository_code == crate::repository::model::DEFAULT_CARGO_REPOSITORY_CODE
        && proxy_code == DEFAULT_CARGO_PROXY_CODE)
        || (repository_code == crate::repository::model::DEFAULT_RUSTUP_REPOSITORY_CODE
            && proxy_code == DEFAULT_RUSTUP_PROXY_CODE)
}

/// 判断空白。
fn is_blank(value: Option<&str>) -> bool {
    value.map(str::trim).unwrap_or_default().is_empty()
}

/// 规整代理仓库名称。
fn normalize_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "代理仓库名称不能为空",
        ));
    }
    if trimmed.chars().count() > crate::repository::model::NAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!(
                "代理仓库名称长度不能超过 {}",
                crate::repository::model::NAME_MAX_LEN
            ),
        ));
    }
    Ok(trimmed.to_owned())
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
    tracing::error!(error = %error, "数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
