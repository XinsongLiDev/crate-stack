//! 代理仓库域服务：代理仓库 CRUD、绑定维护与端点连通性测试。
//!
//! 业务规则逐条，错误码见
//! docs/protocols/errors.md。
//!
//! 子模块按函数族拆分：本文件保留服务构造、代理仓库 CRUD、发现与预设入口，
//! 绑定维护在 `binding.rs`，端点连通性测试在 `test.rs`，公共校验与辅助函数在 `support.rs`。

mod binding;
mod shared;
mod test;

use std::collections::HashMap;
use std::sync::Arc;

use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_config::Config;
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};

use super::discovery::{self, UpstreamDiscovery};
use super::endpoint::{EffectiveProxyEndpoint, endpoint_of, usable_endpoints};
use super::health::ProxyHealthRegistry;
use super::model::{
    CreateProxyRepositoryRequest, ProxyEndpointKind, ProxyFields, ProxyProtocolSet,
    ProxyProtocolType, ProxyUpstreamDiscoveryView, ProxyUpstreamPresetView,
    UpdateProxyRepositoryRequest,
};
use super::preset::ProxyPresetRegistry;
use super::probe::UpstreamProber;
use super::runtime::ProxyRuntime;
use super::support;
use crate::repository::model::{ProxyRepositoryView, normalize_code};
use shared::{is_blank, map_db_error, map_txn_error, normalize_name};

/// 默认 Cargo 代理仓库编码。
///
/// 取内置预设顺序的第一条（国内低延迟镜像优先），见
/// `crate::proxy::preset::PRESETS`；它只作为播种时的首选，之后由用户在
/// 仓库成员顺序里调整。
pub const DEFAULT_CARGO_PROXY_CODE: &str = "rsproxy";
/// 默认 rustup 代理仓库编码。
pub const DEFAULT_RUSTUP_PROXY_CODE: &str = "rsproxy";

/// 代理仓库域服务。
#[derive(Debug, Clone)]
pub struct ProxyService {
    db: DatabaseConnection,
    config: Config,
    discovery: UpstreamDiscovery,
    prober: UpstreamProber,
    runtime: Arc<ProxyRuntime>,
    health: Arc<ProxyHealthRegistry>,
}

impl ProxyService {
    /// 由数据库连接与运行配置构造，使用独立的默认运行期状态。
    pub fn new(db: DatabaseConnection, config: Config) -> Result<Self, AppError> {
        let runtime = ProxyRuntime::from_config(&config);
        Self::with_runtime(db, config, runtime)
    }

    /// 使用显式预设构造（保留给独立测试与兼容调用）。
    pub fn with_presets(
        db: DatabaseConnection,
        config: Config,
        presets: Arc<ProxyPresetRegistry>,
    ) -> Result<Self, AppError> {
        let runtime = ProxyRuntime::with_presets(&config, presets);
        Self::with_runtime(db, config, runtime)
    }

    /// 使用共享代理运行期状态构造服务。
    pub fn with_runtime(
        db: DatabaseConnection,
        config: Config,
        runtime: Arc<ProxyRuntime>,
    ) -> Result<Self, AppError> {
        let presets = runtime.presets();
        let probe_client = runtime.probe_client()?;
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Ok(Self {
            db,
            config,
            discovery: UpstreamDiscovery::with_presets(Arc::clone(&presets))?,
            prober: UpstreamProber::with_client(probe_client),
            runtime,
            health,
        })
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 分页列出代理仓库，按 ID 升序。
    pub async fn list(
        &self,
        page: u64,
        size: u64,
    ) -> Result<PageResult<ProxyRepositoryView>, AppError> {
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

        let now = cratestack_common::time::now().fixed_offset();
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
        self.runtime.invalidate_endpoint_plans();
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

        let now = cratestack_common::time::now().fixed_offset();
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
        self.runtime.invalidate_endpoint_plans();
        Ok(ProxyRepositoryView::from_model(&model))
    }

    /// 删除代理仓库及其绑定，默认代理仓库受保护。
    pub async fn delete(&self, proxy_repository_id: i64) -> Result<(), AppError> {
        let existing = self.require_proxy(proxy_repository_id).await?;
        if shared::is_default_proxy(&existing.code) {
            return Err(AppError::new(ErrorCode::DefaultProxyBindingDeleteDenied));
        }
        transaction_write(&self.db, move |txn| {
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
        .map_err(map_txn_error)?;
        self.runtime.invalidate_endpoint_plans();
        Ok(())
    }

    /// 发现镜像地址的上游端点。
    pub async fn discover(&self, url: &str) -> Result<ProxyUpstreamDiscoveryView, AppError> {
        self.discovery.discover(url).await
    }

    /// 列出上游预设。
    pub fn presets(&self) -> Vec<ProxyUpstreamPresetView> {
        self.runtime.presets().list_views()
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
        let cache_key = format!("{code}:{}", kind.code());
        let plans = self.runtime.endpoint_plans();
        let generation = plans.generation();
        let mut endpoints = match plans.get(&cache_key) {
            Some(cached) => cached,
            None => {
                let computed = self.load_effective_endpoints(&code, kind).await?;
                plans.store_if_generation(&cache_key, generation, &computed);
                computed
            }
        };
        self.health.sort_endpoints(&mut endpoints);
        Ok(endpoints)
    }

    /// 从数据库解析并过滤生效端点（未排序的绑定优先级结果）。
    async fn load_effective_endpoints(
        &self,
        code: &str,
        kind: ProxyEndpointKind,
    ) -> Result<Vec<EffectiveProxyEndpoint>, AppError> {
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
        let endpoints = usable_endpoints(&rows)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        Ok(endpoints)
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
                ErrorCode::CargoRepositoryExportFileCorrupted,
                "代理协议变更会使现有本地仓库绑定失效",
            ));
        }
        Ok(())
    }

    /// 按 ID 读取代理仓库。
    pub(super) async fn require_proxy(
        &self,
        proxy_repository_id: i64,
    ) -> Result<proxy_repository::Model, AppError> {
        proxy_repository::Entity::find_by_id(proxy_repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "代理仓库不存在")
            })
    }

    /// 按 ID 读取本地仓库。
    pub(super) async fn require_repository(
        &self,
        repository_id: i64,
    ) -> Result<repository::Model, AppError> {
        repository::Entity::find_by_id(repository_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "本地仓库不存在")
            })
    }

    /// 按 ID 读取绑定。
    pub(super) async fn require_binding(
        &self,
        binding_id: i64,
    ) -> Result<repository_proxy_binding::Model, AppError> {
        repository_proxy_binding::Entity::find_by_id(binding_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "代理绑定不存在")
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
                ErrorCode::ArtifactDuplicate,
                format!("代理仓库编码已存在: {code}"),
            ));
        }
        Ok(())
    }

    /// 绑定唯一性校验。
    pub(super) async fn ensure_binding_unique(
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
                ErrorCode::ArtifactDuplicate,
                "代理绑定已存在",
            ));
        }
        Ok(())
    }
}
