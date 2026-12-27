//! 代理索引读取与代理 crate 下载。
//!
//! `CargoRegistryServiceImpl.proxyDownload`
//! 与 `CargoProxyCrateRegistrationService`：
//! - 索引：命中代理缓存则返回上游索引文本，超过 `cargo.merge.proxy_index_max_bytes` 视为缺失；
//! - 下载：回源落盘后返回本地文件，并异步登记 `crate_version`（source=4）与 artifact。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use cratestack_infra::db::error::is_unique_violation;
use cratestack_infra::entity::{artifact, crate_version};
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_platform::proxy::{
    ProxyCacheNamespace, ProxyCacheRequest, ProxyEndpointKind, ProxyFetcher, ProxyHealthRegistry,
    ProxyRuntime, ProxyService,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};

use crate::index::CargoIndexPath;
use crate::manifest;
use crate::registry::normalize_registry_code;
use crate::service::{ProxyIndexProvider, UpstreamIndex};
use crate::version::{self, uniqueness_key};

/// Cargo 索引媒体类型。
pub const CARGO_INDEX_MEDIA_TYPE: &str = "text/plain; charset=utf-8";
/// crate 文件媒体类型。
pub const CRATE_MEDIA_TYPE: &str = "application/gzip";
/// artifact 类型：Cargo crate。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// artifact 来源：代理缓存。
pub const ARTIFACT_SOURCE_PROXY_CACHE: i32 = 3;
/// crate_version 来源：代理缓存。
pub const CRATE_VERSION_SOURCE_PROXY_CACHE: i32 = 4;

/// 后台领域登记完成后失效 Cargo 相关缓存的回调。
pub trait CargoCacheInvalidator: Send + Sync + std::fmt::Debug {
    /// 代理 crate 登记成功后调用，`registry`/`crate_name` 为本次登记目标。
    fn invalidate_cargo(&self, registry: &str, crate_name: &str);
}

/// 后台登记的最大尝试次数。
const BACKGROUND_REGISTRATION_MAX_ATTEMPTS: u32 = 3;
/// 后台登记重试的退避基数（毫秒），按尝试次数线性增长。
const BACKGROUND_REGISTRATION_BACKOFF_MS: u64 = 200;

/// 代理索引行中做校验和解析所需的最小字段集。
#[derive(serde::Deserialize)]
struct CachedIndexChecksum<'a> {
    vers: &'a str,
    cksum: &'a str,
}

/// 允许降级为「上游无内容」的错误码。
fn is_degradable(error: &AppError) -> bool {
    matches!(
        error.code(),
        ErrorCode::ArtifactFileNotFound
            | ErrorCode::CargoRepositoryZipMissingEntry
            | ErrorCode::DefaultProxyBindingDeleteDenied
    )
}

/// 基于代理缓存的 sparse index 提供者。
#[derive(Debug, Clone)]
pub struct CargoProxyIndexProvider {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    runtime: Arc<ProxyRuntime>,
    health: Arc<ProxyHealthRegistry>,
}

impl CargoProxyIndexProvider {
    /// 构造提供者。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let runtime = ProxyRuntime::from_config(&config);
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            config,
            storage,
            runtime,
            health,
        }
    }

    /// 使用共享代理运行期状态。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.runtime = runtime;
        self
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 读取上游索引正文，上游缺失时降级为 `None`。
    pub async fn read_index(
        &self,
        registry_code: &str,
        index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        self.load_index(registry_code, index_path, true).await
    }

    /// 读取代理索引正文，上游缺失时保留错误码。
    pub async fn fetch_index(
        &self,
        registry_code: &str,
        index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        self.load_index(registry_code, index_path, false).await
    }

    async fn load_index(
        &self,
        registry_code: &str,
        index_path: &str,
        degrade: bool,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let crate_name = CargoIndexPath::crate_name_from_path(index_path)?;
        let normalized_path = CargoIndexPath::to_index_path(&crate_name)?;
        let service = ProxyService::with_runtime(
            self.db.clone(),
            self.config.clone(),
            Arc::clone(&self.runtime),
        )?
        .with_health(Arc::clone(&self.health));
        let endpoints = service
            .effective_endpoints(&registry, ProxyEndpointKind::CargoIndex)
            .await?;
        if endpoints.is_empty() {
            return Ok(None);
        }
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::CargoIndex,
            &registry,
            Path::new("cargo")
                .join("proxy-cache")
                .join(&registry)
                .join("index"),
            &normalized_path,
            Some(CARGO_INDEX_MEDIA_TYPE),
        )?;
        let fetcher = ProxyFetcher::with_runtime(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
            Arc::clone(&self.runtime),
        )
        .with_health(Arc::clone(&self.health));
        let relative = request.cache_relative_path();
        if let Err(error) = fetcher.fetch_object(&request, &endpoints).await {
            if degrade && is_degradable(&error) {
                tracing::warn!(
                    registry = %registry,
                    index_path = %normalized_path,
                    code = error.code().as_code(),
                    "代理索引不可用，降级为本地索引"
                );
                return Ok(None);
            }
            return Err(error);
        }
        self.read_cached_index(&relative).await
    }

    async fn read_cached_index(&self, relative: &Path) -> Result<Option<UpstreamIndex>, AppError> {
        let path = self.storage.resolve(relative)?;
        let metadata = match tokio::fs::metadata(&path).await {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => return Ok(None),
        };
        let limit = self.config.cargo.merge.proxy_index_max_bytes;
        if metadata.len() > limit {
            tracing::warn!(
                path = %path.display(),
                size = metadata.len(),
                limit,
                "代理索引超过大小上限，按缺失处理"
            );
            return Ok(None);
        }
        let body = match tokio::fs::read_to_string(&path).await {
            Ok(body) => body,
            Err(error) => {
                tracing::warn!(error = %error, path = %path.display(), "代理索引读取失败");
                return Ok(None);
            }
        };
        if body.trim().is_empty() {
            return Ok(None);
        }
        let last_modified = metadata
            .modified()
            .ok()
            .map(DateTime::<Utc>::from)
            .map(|value| value.with_timezone(&Utc));
        Ok(Some(UpstreamIndex {
            body,
            last_modified,
        }))
    }
}

impl ProxyIndexProvider for CargoProxyIndexProvider {
    async fn read(
        &self,
        registry: &str,
        index_path: &str,
    ) -> Result<Option<UpstreamIndex>, AppError> {
        self.read_index(registry, index_path).await
    }

    fn spawn_read(
        &self,
        registry: &str,
        index_path: &str,
    ) -> Option<tokio::sync::oneshot::Receiver<Result<Option<UpstreamIndex>, AppError>>> {
        let provider = self.clone();
        let registry = registry.to_owned();
        let index_path = index_path.to_owned();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result = provider.read_index(&registry, &index_path).await;
            let _ = sender.send(result);
        });
        Some(receiver)
    }
}

/// 代理 crate 下载与登记服务。
#[derive(Debug, Clone)]
pub struct CargoProxyCrateService {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    runtime: Arc<ProxyRuntime>,
    health: Arc<ProxyHealthRegistry>,
    invalidator: Option<Arc<dyn CargoCacheInvalidator>>,
}

impl CargoProxyCrateService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let runtime = ProxyRuntime::from_config(&config);
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            config,
            storage,
            runtime,
            health,
            invalidator: None,
        }
    }

    /// 使用共享代理运行期状态。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.runtime = runtime;
        self
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 注入后台领域登记成功后的缓存失效回调。
    pub fn with_cache_invalidator(mut self, invalidator: Arc<dyn CargoCacheInvalidator>) -> Self {
        self.invalidator = Some(invalidator);
        self
    }

    /// 代理缓存中 crate 文件的相对路径。
    pub fn cache_relative_path(registry: &str, crate_name: &str, crate_version: &str) -> PathBuf {
        Path::new("cargo")
            .join("proxy-cache")
            .join(registry)
            .join("crates")
            .join(crate_name)
            .join(format!("{crate_name}-{crate_version}.crate"))
    }

    /// 回源下载 crate 文件，首次登记领域表的任务放到后台执行。
    pub async fn download(
        &self,
        registry_code: &str,
        crate_name: &str,
        crate_version: &str,
    ) -> Result<ProxyCrateFile, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let name = CargoIndexPath::parse_crate_name(crate_name)?;
        let version = version::validate(crate_version)?;
        let service = ProxyService::with_runtime(
            self.db.clone(),
            self.config.clone(),
            Arc::clone(&self.runtime),
        )?
        .with_health(Arc::clone(&self.health));
        let endpoints = service
            .effective_endpoints(&registry, ProxyEndpointKind::CargoCrates)
            .await?;
        if endpoints.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
                "crate 版本不存在",
            ));
        }
        let checksum = self.resolve_crate_checksum(&registry, &name, version).await;
        let cache_path = Path::new(&name).join(format!("{name}-{version}.crate"));
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::CargoCrate,
            &registry,
            Path::new("cargo")
                .join("proxy-cache")
                .join(&registry)
                .join("crates"),
            &cache_path,
            Some(CRATE_MEDIA_TYPE),
        )?
        .with_expectations(None, checksum.as_deref());
        let fetcher = ProxyFetcher::with_runtime(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
            Arc::clone(&self.runtime),
        )
        .with_health(Arc::clone(&self.health));
        let result = fetcher.fetch_object(&request, &endpoints).await?;
        let relative = request.cache_relative_path();
        if result.domain_registration_required {
            self.schedule_domain_registration(
                &registry,
                &name,
                version,
                relative.clone(),
                result.stored.clone(),
                request.cache_key(),
                fetcher.metadata().clone(),
            );
        }
        let path = self.storage.resolve(&relative)?;
        Ok(ProxyCrateFile {
            path,
            file_name: format!("{name}-{version}.crate"),
            sha256: result.stored.sha256,
            registered: false,
        })
    }

    /// 调度后台领域登记：同一 crate 版本去重，失败有限重试，成功后标记元数据并失效缓存。
    #[allow(clippy::too_many_arguments)]
    fn schedule_domain_registration(
        &self,
        registry: &str,
        crate_name: &str,
        crate_version: &str,
        relative: PathBuf,
        stored: StoredObject,
        cache_key: String,
        metadata: cratestack_platform::proxy::ProxyCacheMetadataService,
    ) {
        let key = format!("{registry}:{crate_name}:{crate_version}");
        let Some(guard) = self.runtime.pending_registrations().try_begin(&key) else {
            tracing::debug!(key = %key, "代理 crate 领域登记任务已在后台执行，跳过重复调度");
            return;
        };
        let service = self.clone();
        let registry = registry.to_owned();
        let crate_name = crate_name.to_owned();
        let crate_version = crate_version.to_owned();
        tokio::spawn(async move {
            let _guard = guard;
            for attempt in 1..=BACKGROUND_REGISTRATION_MAX_ATTEMPTS {
                match service
                    .register_cached_crate(
                        &registry,
                        &crate_name,
                        &crate_version,
                        &relative,
                        &stored,
                    )
                    .await
                {
                    Ok(()) => {
                        metadata
                            .mark_domain_registered(
                                ProxyCacheNamespace::CargoCrate,
                                &registry,
                                &cache_key,
                                true,
                            )
                            .await;
                        if let Some(invalidator) = service.invalidator.as_ref() {
                            invalidator.invalidate_cargo(&registry, &crate_name);
                        }
                        tracing::debug!(
                            registry = %registry,
                            crate_name = %crate_name,
                            attempt,
                            "代理 crate 后台领域登记完成"
                        );
                        return;
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            registry = %registry,
                            crate_name = %crate_name,
                            attempt,
                            max_attempts = BACKGROUND_REGISTRATION_MAX_ATTEMPTS,
                            "代理缓存文件已下载，但后台登记领域表失败"
                        );
                        if attempt < BACKGROUND_REGISTRATION_MAX_ATTEMPTS {
                            tokio::time::sleep(std::time::Duration::from_millis(
                                BACKGROUND_REGISTRATION_BACKOFF_MS * u64::from(attempt),
                            ))
                            .await;
                        }
                    }
                }
            }
        });
    }

    /// 从本地代理索引缓存中解析该版本的 cksum。
    pub async fn resolve_crate_checksum(
        &self,
        registry: &str,
        crate_name: &str,
        crate_version: &str,
    ) -> Option<String> {
        let index_path = CargoIndexPath::to_index_path(crate_name).ok()?;
        let index_path = Path::new("cargo")
            .join("proxy-cache")
            .join(registry)
            .join("index")
            .join(index_path);
        let path = self.storage.resolve(&index_path).ok()?;
        let body = tokio::fs::read_to_string(&path).await.ok()?;
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(row) = serde_json::from_str::<CachedIndexChecksum>(trimmed) else {
                continue;
            };
            if row.vers == crate_version {
                return Some(row.cksum.to_owned());
            }
        }
        None
    }

    async fn register_cached_crate(
        &self,
        registry: &str,
        crate_name: &str,
        crate_version: &str,
        relative: &Path,
        stored: &StoredObject,
    ) -> Result<(), AppError> {
        if crate_version::Entity::find()
            .filter(crate_version::Column::RegistryCode.eq(registry))
            .filter(crate_version::Column::CrateName.eq(crate_name))
            .filter(crate_version::Column::CrateVersion.eq(crate_version))
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .is_some()
        {
            return Ok(());
        }
        let crate_path = self.storage.resolve(relative)?;
        let metadata = tokio::task::spawn_blocking(move || manifest::read_metadata(&crate_path))
            .await
            .map_err(|error| {
                tracing::error!(error = %error, "读取 crate 元数据任务失败");
                AppError::new(ErrorCode::InternalError).with_source(error)
            })??;
        let now = cratestack_common::time::now().fixed_offset();
        let file_name = format!("{crate_name}-{crate_version}.crate");
        let storage_path = to_storage_path(relative);
        let semver_key = uniqueness_key(crate_version)?;
        let active = crate_version::ActiveModel {
            registry_code: Set(registry.to_owned()),
            crate_name: Set(crate_name.to_owned()),
            crate_display_name: Set(Some(metadata.name.clone())),
            crate_version: Set(crate_version.to_owned()),
            semver_key: Set(Some(semver_key)),
            dependencies_json: Set(metadata.dependencies_json.clone()),
            features_json: Set(metadata.features_json.clone()),
            features2_json: Set(metadata.features2_json.clone()),
            links: Set(metadata.links.clone()),
            rust_version: Set(metadata.rust_version.clone()),
            description: Set(metadata.description.clone()),
            license: Set(metadata.license.clone()),
            license_file: Set(metadata.license_file.clone()),
            readme: Set(metadata.readme.clone()),
            documentation: Set(metadata.documentation.clone()),
            homepage: Set(metadata.homepage.clone()),
            repository: Set(metadata.repository.clone()),
            keywords_json: Set(metadata.keywords_json.clone()),
            categories_json: Set(metadata.categories_json.clone()),
            publisher: Set(None),
            downloads: Set(0),
            last_downloaded_at: Set(None),
            published_at: Set(Some(now)),
            yanked: Set(false),
            size_bytes: Set(
                i64::try_from(stored.size).map_err(|_| AppError::new(ErrorCode::InternalError))?
            ),
            sha256: Set(stored.sha256.clone()),
            file_name: Set(file_name.clone()),
            storage_path: Set(storage_path.clone()),
            source: Set(CRATE_VERSION_SOURCE_PROXY_CACHE),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        if let Err(error) = crate_version::Entity::insert(active).exec(&self.db).await {
            if is_unique_violation(&error) {
                return Ok(());
            }
            return Err(map_db_error(error));
        }
        let existing_artifact = artifact::Entity::find()
            .filter(artifact::Column::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
            .filter(artifact::Column::Sha256.eq(stored.sha256.clone()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if existing_artifact.is_none() {
            let active = artifact::ActiveModel {
                kind: Set(ARTIFACT_KIND_CARGO_CRATE),
                source: Set(ARTIFACT_SOURCE_PROXY_CACHE),
                package_name: Set(Some(crate_name.to_owned())),
                package_version: Set(Some(crate_version.to_owned())),
                file_name: Set(file_name),
                storage_path: Set(storage_path),
                size_bytes: Set(i64::try_from(stored.size)
                    .map_err(|_| AppError::new(ErrorCode::InternalError))?),
                sha256: Set(stored.sha256.clone()),
                content_type: Set(Some(CRATE_MEDIA_TYPE.to_owned())),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            };
            if let Err(error) = artifact::Entity::insert(active).exec(&self.db).await
                && !is_unique_violation(&error)
            {
                return Err(map_db_error(error));
            }
        }
        Ok(())
    }
}

/// 代理下载得到的 crate 文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyCrateFile {
    /// 文件绝对路径。
    pub path: PathBuf,
    /// 文件名。
    pub file_name: String,
    /// 文件 SHA-256。
    pub sha256: String,
    /// 本次下载是否同步新登记了领域记录；后台登记模式下恒为 false。
    pub registered: bool,
}

/// 存储相对路径正斜杠化。
pub fn to_storage_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "代理 crate 登记失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
