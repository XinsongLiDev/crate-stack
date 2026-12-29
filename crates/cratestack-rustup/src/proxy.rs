//! rustup dist / update 代理。
//!
//! dist 通道命中本地提升的 channel manifest
//! 时直接返回，否则回源并把下载地址重写为当前服务地址；update 通道按 rustup 自更新
//! 目录回源并登记制品。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cratestack_common::{
    AppError, ErrorCode, normalize_platform_slash_path, normalize_relative_slash_path,
};
use cratestack_config::Config;
use cratestack_infra::storage::LocalStorage;
use cratestack_platform::proxy::{
    EffectiveProxyEndpoint, ProxyCacheNamespace, ProxyCacheRequest, ProxyEndpointKind,
    ProxyFetcher, ProxyHealthRegistry, ProxyRuntime, ProxyService,
};
use cratestack_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::client_manifest::{ensure_checksum_async, materialize_async, resolve_dist_server};
use crate::manifest::{RustupExpectedFile, RustupManifestIntegrityResolver};
use crate::path::{
    ManifestIdentity, dist_cache_path, dist_upstream_path, identity_from_path, manifest_file_name,
    manifest_path_for, normalize_proxy_path,
};
use crate::registry::RustupArtifactRegistryService;
use crate::snapshot_sync::import_cached_snapshots;
use crate::version::normalize_version;

/// rustup 仓库编码。
pub const RUSTUP_REPOSITORY_CODE: &str = "rustup";
/// rustup 文件内容类型。
pub const RUSTUP_MEDIA_TYPE: &str = "application/octet-stream";
/// 代理响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupProxyResponse {
    /// 磁盘绝对路径（已按存储根解析）。
    pub path: PathBuf,
    /// 建议文件名。
    pub file_name: String,
    /// 内容类型。
    pub content_type: String,
    /// ETag。
    pub etag: Option<String>,
    /// 本次拉取是否新登记了制品记录（需调用方失效检索缓存）。
    pub registered: bool,
}

/// rustup 代理服务。
#[derive(Debug, Clone)]
pub struct RustupProxyService {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    fetcher: ProxyFetcher,
    registry: RustupArtifactRegistryService,
    client_base_url: Option<String>,
    integrity_resolver: Option<Arc<RustupManifestIntegrityResolver>>,
    health: Arc<ProxyHealthRegistry>,
    runtime: Arc<ProxyRuntime>,
}

impl RustupProxyService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        let runtime = ProxyRuntime::from_config(&config);
        let fetcher = ProxyFetcher::with_runtime(
            db.clone(),
            config.clone(),
            storage.clone(),
            Arc::clone(&runtime),
        )
        .with_health(Arc::clone(&health));
        let registry = RustupArtifactRegistryService::new(db.clone(), storage.clone());
        Self {
            db,
            config,
            storage,
            fetcher,
            registry,
            client_base_url: None,
            integrity_resolver: None,
            health,
            runtime,
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.fetcher = self.fetcher.with_health(Arc::clone(&health));
        self.health = health;
        self
    }

    /// 注入共享的代理运行期状态。
    pub fn with_runtime(mut self, runtime: Arc<ProxyRuntime>) -> Self {
        self.fetcher = ProxyFetcher::with_runtime(
            self.db.clone(),
            self.config.clone(),
            self.storage.clone(),
            Arc::clone(&runtime),
        )
        .with_health(Arc::clone(&self.health));
        self.runtime = runtime;
        self
    }

    /// 注入由请求头推断出的对外基地址，供客户端 manifest 重写使用。
    pub fn with_client_base_url(mut self, base_url: Option<String>) -> Self {
        self.client_base_url = base_url;
        self
    }

    /// dist 通道：返回 manifest 或工具链文件。
    pub async fn dist(&self, path: &str) -> Result<RustupProxyResponse, AppError> {
        let normalized = normalize_proxy_path(path)?;
        let identity = identity_from_path(&normalized);
        if let Some(identity) = identity.as_ref() {
            // 官方客户端下载 channel manifest 时先取 `.sha256` 再校验正文，
            // 因此校验请求必须返回校验文件本身，不能回吐 manifest 正文。
            let checksum = normalized.to_ascii_lowercase().ends_with(".sha256");
            if let Some(response) = self.local_manifest_response(identity, checksum).await? {
                return Ok(response);
            }
            return self
                .rewritten_manifest_response(&normalized, identity)
                .await
                .map_err(|error| describe_manifest_miss(error, identity, &normalized));
        }
        let cache_path = dist_cache_path(&normalized);
        let resolver = self.integrity_resolver();
        let endpoints = self.endpoints(ProxyEndpointKind::RustupDist).await?;
        let mut expected = resolver.resolve_async(normalized.clone()).await?;
        if expected.as_ref().is_none_or(|value| value.sha256.is_none()) {
            // 目标文件已在本地缓存时让 fetch_object 的不可变缓存分支直接复用磁盘内容：
            // 该分支不会用摘要重新校验本地文件，跳过侧车回源才不会在冷启动/离线时
            // 为一次纯本地命中多等一轮 connectTimeout。
            if self.local_cache_file_exists(&cache_path).await {
                tracing::debug!(
                    path = %normalized,
                    "rustup dist 文件已缓存且索引无摘要，跳过上游 .sha256 侧车"
                );
            } else {
                // 冷启动时本地还没有任何 manifest，完整性索引为空。官方 dist 目录为每个
                // 文件同时提供 `{file}.sha256` 侧车，直接读它即可在首次下载时就校验摘要，
                // 不必等某个 manifest 先被缓存下来；先查本地已缓存的侧车，再回源。
                let sidecar = match self.local_sidecar_expectation(&cache_path).await {
                    Some(sidecar) => Some(sidecar),
                    None => self.sidecar_expectation(&endpoints, &normalized).await,
                };
                if let Some(sidecar) = sidecar {
                    resolver.remember(&normalized, sidecar.clone());
                    expected = Some(sidecar);
                }
            }
        }
        let mut request = ProxyCacheRequest::new(
            ProxyCacheNamespace::RustupDist,
            RUSTUP_REPOSITORY_CODE,
            crate::path::DIST_CACHE_ROOT,
            cache_path.as_str(),
            Some(RUSTUP_MEDIA_TYPE),
        )?;
        if let Some(expected) = expected {
            // 官方 manifest 普遍缺省 size 字段，解析结果为 0 表示「未知」，
            // 不能当作真实期望值传给存储校验，否则一律判为大小不一致。
            let expected_size = (expected.size_bytes > 0).then_some(expected.size_bytes);
            request = request.with_expectations(expected_size, expected.sha256.as_deref());
        }
        let upstream = dist_upstream_path(
            self.upstream_root(ProxyEndpointKind::RustupDist),
            &normalized,
        );
        request = request.with_upstream_path(upstream);
        let result = self.fetcher.fetch_object(&request, &endpoints).await?;
        tracing::debug!(
            path = %normalized,
            cache_hit = !result.fetched_from_upstream,
            "rustup dist 代理缓存状态"
        );
        let registered = result.domain_registration_required;
        if registered {
            self.registry
                .register_proxy_cached(&cache_path, &result.stored)
                .await?;
            self.fetcher
                .metadata()
                .mark_domain_registered(
                    request.namespace,
                    &request.repository_code,
                    &request.cache_key(),
                    true,
                )
                .await;
        }
        Ok(RustupProxyResponse {
            path: self.storage.resolve(&result.stored.relative_path)?,
            file_name: file_name_of(&cache_path),
            content_type: RUSTUP_MEDIA_TYPE.to_owned(),
            etag: Some(format!("\"{}\"", result.stored.sha256)),
            registered,
        })
    }

    /// update 通道：rustup 自更新文件。
    pub async fn update(&self, path: &str) -> Result<RustupProxyResponse, AppError> {
        let normalized = normalize_proxy_path(path)?;
        let cache_path = normalize_platform_slash_path(&normalized);
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::RustupUpdate,
            RUSTUP_REPOSITORY_CODE,
            crate::path::UPDATE_CACHE_ROOT,
            cache_path.as_str(),
            Some(RUSTUP_MEDIA_TYPE),
        )?
        .with_upstream_path(normalized.as_str());
        let endpoints = self.endpoints(ProxyEndpointKind::RustupUpdate).await?;
        let result = self
            .fetcher
            .fetch_object(&request, &endpoints)
            .await
            .map_err(|error| enrich_intranet_miss(error, &normalized))?;
        tracing::debug!(
            path = %normalized,
            cache_hit = !result.fetched_from_upstream,
            "rustup update 代理缓存状态"
        );
        let registered = result.domain_registration_required;
        if registered {
            self.registry
                .register_proxy_cached(&cache_path, &result.stored)
                .await?;
            self.fetcher
                .metadata()
                .mark_domain_registered(
                    request.namespace,
                    &request.repository_code,
                    &request.cache_key(),
                    true,
                )
                .await;
        }
        Ok(RustupProxyResponse {
            path: self.storage.resolve(&result.stored.relative_path)?,
            file_name: file_name_of(&cache_path),
            content_type: RUSTUP_MEDIA_TYPE.to_owned(),
            etag: Some(format!("\"{}\"", result.stored.sha256)),
            registered,
        })
    }

    /// 生成本地提升的 channel manifest（若存在）。
    async fn local_manifest_response(
        &self,
        identity: &ManifestIdentity,
        checksum: bool,
    ) -> Result<Option<RustupProxyResponse>, AppError> {
        let Some(pointer) = self.find_promoted_pointer(identity).await? else {
            return Ok(None);
        };
        let Some(manifest_path) = pointer.manifest_path.as_deref() else {
            return Ok(None);
        };
        if manifest_path.trim().is_empty() {
            return Ok(None);
        }
        let normalized = normalize_relative_slash_path(manifest_path).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportJsonInvalid,
                "无法生成本地 rustup channel manifest",
            )
            .with_source(error)
        })?;
        let absolute = self
            .storage
            .resolve(Path::new(&normalized))
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    "无法生成本地 rustup channel manifest",
                )
                .with_source(error)
            })?;
        let target_directory = absolute
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| absolute.clone());
        let dist_server = self.dist_server()?;
        let file_name = manifest_file_name(identity);
        let mut target =
            materialize_async(absolute, target_directory, file_name.clone(), dist_server).await?;
        if checksum {
            target = ensure_checksum_async(target).await?;
        }
        Ok(Some(RustupProxyResponse {
            path: target,
            file_name: if checksum {
                format!("{file_name}.sha256")
            } else {
                file_name
            },
            content_type: RUSTUP_MEDIA_TYPE.to_owned(),
            etag: None,
            registered: false,
        }))
    }

    /// 回源拉取上游 manifest 并重写下载地址。
    async fn rewritten_manifest_response(
        &self,
        request_path: &str,
        identity: &ManifestIdentity,
    ) -> Result<RustupProxyResponse, AppError> {
        let checksum = request_path.to_ascii_lowercase().ends_with(".sha256");
        let manifest_path = if checksum {
            request_path
                .strip_suffix(".sha256")
                .or_else(|| request_path.strip_suffix(".SHA256"))
                .unwrap_or(request_path)
                .to_owned()
        } else {
            request_path.to_owned()
        };
        let cache_path = dist_cache_path(&manifest_path);
        let endpoints = self.endpoints(ProxyEndpointKind::RustupDist).await?;
        let upstream = dist_upstream_path(
            self.upstream_root(ProxyEndpointKind::RustupDist),
            &manifest_path,
        );
        let request = ProxyCacheRequest::new(
            ProxyCacheNamespace::RustupManifest,
            RUSTUP_REPOSITORY_CODE,
            crate::path::DIST_CACHE_ROOT,
            cache_path.as_str(),
            Some(RUSTUP_MEDIA_TYPE),
        )?
        .with_upstream_path(upstream);
        let result = self.fetcher.fetch_object(&request, &endpoints).await?;
        let imported = import_cached_snapshots(&self.db, &self.storage).await?;
        let registered = result.domain_registration_required || imported > 0;
        if result.domain_registration_required {
            // 与 dist/update 下载路径一致：manifest 本身也属于代理缓存制品，
            // 需登记 artifact 并尝试关联到快照包文件，再标记领域已登记。
            self.registry
                .register_proxy_cached(&cache_path, &result.stored)
                .await?;
            self.fetcher
                .metadata()
                .mark_domain_registered(
                    request.namespace,
                    &request.repository_code,
                    &request.cache_key(),
                    true,
                )
                .await;
        }
        let source_file = self.storage.resolve(&result.stored.relative_path)?;
        let target_directory = source_file
            .parent()
            .map(|parent| parent.join(crate::path::CLIENT_MANIFEST_DIRECTORY))
            .unwrap_or_else(|| source_file.clone());
        let dist_server = self.dist_server()?;
        let file_name = manifest_file_name(identity);
        let mut target = materialize_async(
            source_file,
            target_directory,
            file_name.clone(),
            dist_server,
        )
        .await?;
        if checksum {
            target = ensure_checksum_async(target).await?;
        }
        Ok(RustupProxyResponse {
            path: target,
            file_name: if checksum {
                format!("{file_name}.sha256")
            } else {
                file_name
            },
            content_type: RUSTUP_MEDIA_TYPE.to_owned(),
            etag: None,
            registered,
        })
    }

    async fn find_promoted_pointer(
        &self,
        identity: &ManifestIdentity,
    ) -> Result<Option<cratestack_infra::entity::rustup_channel_pointer::Model>, AppError> {
        use cratestack_infra::entity::rustup_channel_pointer;
        let channel = match identity {
            ManifestIdentity::Channel(channel) => Some(channel.clone()),
            _ => None,
        };
        let Some(channel) = channel else {
            return Ok(None);
        };
        let row = rustup_channel_pointer::Entity::find()
            .filter(rustup_channel_pointer::Column::Channel.eq(channel))
            .filter(rustup_channel_pointer::Column::Status.eq(PROMOTED_STATUS))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(row)
    }

    /// 目标缓存文件是否已完整落盘（仅判断存在性，不读取内容）。
    async fn local_cache_file_exists(&self, cache_path: &str) -> bool {
        let relative = Path::new(crate::path::DIST_CACHE_ROOT).join(cache_path);
        let Ok(absolute) = self.storage.resolve(&relative) else {
            return false;
        };
        matches!(tokio::fs::metadata(&absolute).await, Ok(metadata) if metadata.is_file())
    }

    /// 读取本地已缓存的 `{file}.sha256` 侧车（同步任务与先前代理请求都会落盘）。
    async fn local_sidecar_expectation(&self, cache_path: &str) -> Option<RustupExpectedFile> {
        let sidecar = dist_cache_path(&format!("{cache_path}.sha256"));
        let relative = Path::new(crate::path::DIST_CACHE_ROOT).join(sidecar);
        let absolute = self.storage.resolve(&relative).ok()?;
        let text = tokio::fs::read_to_string(&absolute).await.ok()?;
        crate::digest::parse_checksum_text(&text).map(|sha256| RustupExpectedFile {
            size_bytes: 0,
            sha256: Some(sha256),
        })
    }

    /// 回源读取官方 `{file}.sha256` 侧车，得到该文件应有的摘要。
    ///
    /// 侧车缺失（404）或内容不是 64 位十六进制时返回 `None`：官方并非对每个路径都
    /// 提供侧车，取不到只意味着「无法校验」，不能因此让下载失败。
    async fn sidecar_expectation(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        normalized: &str,
    ) -> Option<RustupExpectedFile> {
        let upstream = format!(
            "{}.sha256",
            dist_upstream_path(
                self.upstream_root(ProxyEndpointKind::RustupDist),
                normalized
            )
        );
        // 侧车只有一行摘要，文本上限取配置值但至少要能装下 64 位十六进制。
        let max_bytes = usize::try_from(self.config.proxy.cache.max_text_bytes)
            .unwrap_or(usize::MAX)
            .max(1024);
        match self
            .fetcher
            .fetch_text(endpoints, &upstream, max_bytes)
            .await
        {
            Ok(text) => {
                crate::digest::parse_checksum_text(&text).map(|sha256| RustupExpectedFile {
                    size_bytes: 0,
                    sha256: Some(sha256),
                })
            }
            Err(error) if error.code() == ErrorCode::ArtifactFileNotFound => None,
            Err(error) => {
                tracing::debug!(
                    path = %normalized,
                    error = %error,
                    "读取上游 .sha256 侧车失败，跳过完整性校验"
                );
                None
            }
        }
    }

    /// 注入进程内共享的完整性索引；未注入时按存储根自建一份。
    pub fn with_integrity_resolver(
        mut self,
        resolver: Arc<RustupManifestIntegrityResolver>,
    ) -> Self {
        self.integrity_resolver = Some(resolver);
        self
    }

    fn integrity_resolver(&self) -> Arc<RustupManifestIntegrityResolver> {
        match self.integrity_resolver.as_ref() {
            Some(resolver) => Arc::clone(resolver),
            None => Arc::new(RustupManifestIntegrityResolver::new(
                self.storage
                    .root()
                    .join(crate::path::DIST_CACHE_ROOT)
                    .join("dist"),
            )),
        }
    }

    async fn endpoints(
        &self,
        kind: ProxyEndpointKind,
    ) -> Result<Vec<EffectiveProxyEndpoint>, AppError> {
        let service = ProxyService::with_runtime(
            self.db.clone(),
            self.config.clone(),
            Arc::clone(&self.runtime),
        )?
        .with_health(Arc::clone(&self.health));
        let repository_code = normalize_proxy_repository_code(&self.config);
        service.effective_endpoints(&repository_code, kind).await
    }

    fn upstream_root(&self, kind: ProxyEndpointKind) -> &str {
        match kind {
            ProxyEndpointKind::RustupUpdate => self
                .config
                .proxy
                .rustup
                .update_root
                .as_deref()
                .unwrap_or("https://static.rust-lang.org/rustup"),
            _ => self
                .config
                .proxy
                .rustup
                .dist_server
                .as_deref()
                .unwrap_or("https://static.rust-lang.org"),
        }
    }

    fn dist_server(&self) -> Result<String, AppError> {
        let public_base_url = self
            .config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .or(self.client_base_url.as_deref());
        resolve_dist_server(
            self.config.proxy.rustup.client_dist_server.as_deref(),
            public_base_url,
            self.config.server.port,
        )
    }
}

/// 已提升的 channel 指针状态。
const PROMOTED_STATUS: i32 = 4;

fn normalize_proxy_repository_code(_config: &Config) -> String {
    DEFAULT_RUSTUP_REPOSITORY_CODE.to_owned()
}

fn file_name_of(path: &str) -> String {
    path.rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or("rustup-file")
        .to_owned()
}

fn describe_manifest_miss(error: AppError, identity: &ManifestIdentity, path: &str) -> AppError {
    if error.code() != ErrorCode::ArtifactFileNotFound {
        return error;
    }
    if let Some(channel) = identity.rolling_channel() {
        return AppError::with_message(
            ErrorCode::ArtifactFileNotFound,
            format!(
                "内网 rustup channel {channel} 未提升且没有缓存: {path}，请先同步对应快照并提升 channel 指针，或导入包含该 manifest 的离线包"
            ),
        );
    }
    AppError::with_message(
        ErrorCode::ArtifactFileNotFound,
        format!(
            "rustup manifest 未在本地提升且没有缓存: {path}，请先同步并提升对应快照，或导入包含该 manifest 的离线包"
        ),
    )
}

fn enrich_intranet_miss(error: AppError, path: &str) -> AppError {
    if error.code() != ErrorCode::ArtifactFileNotFound {
        return error;
    }
    AppError::with_message(
        ErrorCode::ArtifactFileNotFound,
        format!(
            "rustup 自更新文件未预缓存: {path}，请先执行 update-root 同步预缓存，或导入包含该文件的离线包"
        ),
    )
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 代理查询失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 版本 manifest 路径。
pub fn version_manifest_path(version: &str) -> Result<String, AppError> {
    let version = normalize_version(version)?;
    Ok(manifest_path_for(&ManifestIdentity::Version(version)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_uses_last_segment() {
        assert_eq!(file_name_of("dist/2024-01-01/rustc.tar.gz"), "rustc.tar.gz");
    }

    #[test]
    fn manifest_path_uses_channel() {
        assert_eq!(
            version_manifest_path("1.79.0").unwrap(),
            "channel-rust-1.79.0.toml"
        );
    }
}
