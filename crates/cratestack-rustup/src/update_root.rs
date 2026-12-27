//! rustup update-root 预缓存。
//!
//! 快照同步开启 `includeRustup` 时，
//! 除 dist 目录外还要预先缓存 rustup 自更新所需的 `release-stable.toml`、
//! `archive/<version>/<triple>/rustup-init` 与 `dist/<triple>/rustup-init` 及其 sha256 侧车。
//! 两类文件都必须写入代理缓存元数据与制品表，否则会被代理缓存清理按孤儿回收。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use cratestack_common::{
    AppError, ErrorCode, normalize_platform_slash_path, validate_path_segment,
};
use cratestack_config::Config;
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_platform::proxy::{
    EffectiveProxyEndpoint, ProxyCacheNamespace, ProxyCacheRequest, ProxyEndpointKind,
    ProxyFetcher, ProxyHealthRegistry, ProxyRuntime, ProxyService,
};
use cratestack_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use futures_util::stream::StreamExt;
use sea_orm::DatabaseConnection;

use crate::path::UPDATE_CACHE_ROOT;
use crate::proxy::{RUSTUP_MEDIA_TYPE, RUSTUP_REPOSITORY_CODE};
use crate::registry::RustupArtifactRegistryService;

/// rustup 发布清单文件名。
pub const RELEASE_MANIFEST_FILE_NAME: &str = "release-stable.toml";
/// 判断 windows 目标三元组的关键字。
pub const WINDOWS_TRIPLE_MARKER: &str = "windows";
/// 非 windows 平台的 rustup 引导文件名。
pub const RUSTUP_INIT_FILE_NAME: &str = "rustup-init";
/// windows 平台的 rustup 引导文件名。
pub const RUSTUP_INIT_WINDOWS_FILE_NAME: &str = "rustup-init.exe";
/// 自更新归档目录前缀。
pub const ARCHIVE_PREFIX: &str = "archive/";
/// 首次引导 dist 目录前缀。
pub const BOOTSTRAP_PREFIX: &str = "dist/";
/// sha256 侧车后缀。
pub const SHA256_SUFFIX: &str = ".sha256";
/// 同时预缓存 rustup-init 的平台数量上限。
const UPDATE_ROOT_TRIPLE_CONCURRENCY: usize = 8;

/// rustup update-root 预缓存服务。
#[derive(Debug, Clone)]
pub struct RustupUpdateRootSyncService {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    fetcher: ProxyFetcher,
    registry: RustupArtifactRegistryService,
    health: Arc<ProxyHealthRegistry>,
    runtime: Arc<ProxyRuntime>,
}

impl RustupUpdateRootSyncService {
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

    /// 预缓存 rustup update-root 资源，返回解析出的 rustup 版本。
    ///
    /// `dist_endpoints` 是本次快照同步使用的 dist 端点；update 端点会按其中出现的
    /// 代理仓库过滤，保证与 dist 通道使用同一批上游。为空表示不过滤。
    /// `discovered` 是本次 dist manifest 中出现的平台；无论来自显式指定还是清单，
    /// 最终都只保留官方提供 `rustup-init` 的平台。
    pub async fn sync(
        &self,
        host_triples: &[String],
        discovered_triples: &[String],
        dist_endpoints: &[EffectiveProxyEndpoint],
    ) -> Result<String, AppError> {
        let endpoints = self.resolve_update_endpoints(dist_endpoints).await?;
        let release = self
            .fetcher
            .fetch_text(
                &endpoints,
                RELEASE_MANIFEST_FILE_NAME,
                usize::try_from(self.config.proxy.cache.max_text_bytes).unwrap_or(usize::MAX),
            )
            .await
            .map_err(|error| {
                AppError::with_message(
                    ErrorCode::CargoExportDownloadFailed,
                    "rustup update-root 同步失败",
                )
                .with_source(error)
            })?;
        let rustup_version = parse_rustup_version(&release)?;
        self.cache_release_manifest(&release).await;
        let requested = normalize_host_triples(host_triples)?;
        // 未指定平台表示「不限平台」：dist 过滤在这种情况保留全部文件，
        // update-root 也必须覆盖全部具备 rustup-init 的平台，否则预缓存空转。
        // 平台集合以内置白名单为种子，并并入本次 manifest 里出现的新平台，
        // 这样官网新增平台时无需改代码也能被预缓存覆盖。
        let triples = crate::platform::merge_rustup_init_triples(&requested, discovered_triples);
        if requested.is_empty() {
            tracing::info!(
                discovered = discovered_triples.len(),
                planned = triples.len(),
                "同步任务未指定平台，按内置白名单与本次 manifest 平台预缓存 rustup-init"
            );
        }
        let mut skipped = Vec::new();
        // 平台之间互不依赖，有界并发避免串行等待；单个平台内四个文件仍串行缓存。
        let mut tasks = futures_util::stream::iter(triples.iter().cloned())
            .map(|triple| {
                let endpoints = &endpoints;
                let rustup_version = &rustup_version;
                async move {
                    let result = self
                        .cache_rustup_init(endpoints, rustup_version, &triple)
                        .await;
                    (triple, result)
                }
            })
            .buffer_unordered(UPDATE_ROOT_TRIPLE_CONCURRENCY);
        while let Some((triple, result)) = tasks.next().await {
            if let Err(error) = result {
                // 只有部分 target triple 有对应的 rustup-init（裸机、wasm、iOS 等都没有），
                // 上游 404 时跳过该平台而不是让整次同步失败。
                if error.code() != ErrorCode::ArtifactFileNotFound {
                    return Err(error);
                }
                tracing::warn!(
                    triple = %triple,
                    "上游未提供该平台的 rustup-init，跳过 update-root 预缓存"
                );
                skipped.push(triple);
            }
        }
        if !skipped.is_empty() {
            tracing::warn!(
                skipped = skipped.join(","),
                total = triples.len(),
                "部分平台缺少 rustup-init，已跳过"
            );
        }
        drop(tasks);
        Ok(rustup_version)
    }

    /// 预缓存单个平台的 rustup-init 与其 sha256 侧车。
    async fn cache_rustup_init(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        rustup_version: &str,
        triple: &str,
    ) -> Result<(), AppError> {
        let file_name = rustup_init_file_name(triple);
        let archive_path = format!("{ARCHIVE_PREFIX}{rustup_version}/{triple}/{file_name}");
        let bootstrap_path = format!("{BOOTSTRAP_PREFIX}{triple}/{file_name}");
        for path in [&archive_path, &bootstrap_path] {
            self.cache_update_file(endpoints, path).await?;
            self.cache_update_file(endpoints, &format!("{path}{SHA256_SUFFIX}"))
                .await?;
        }
        Ok(())
    }

    /// 按 dist 端点使用的代理仓库过滤 update 端点。
    async fn resolve_update_endpoints(
        &self,
        dist_endpoints: &[EffectiveProxyEndpoint],
    ) -> Result<Vec<EffectiveProxyEndpoint>, AppError> {
        let service = ProxyService::with_runtime(
            self.db.clone(),
            self.config.clone(),
            Arc::clone(&self.runtime),
        )?
        .with_health(Arc::clone(&self.health));
        let endpoints = service
            .effective_endpoints(
                DEFAULT_RUSTUP_REPOSITORY_CODE,
                ProxyEndpointKind::RustupUpdate,
            )
            .await?;
        if dist_endpoints.is_empty() {
            return Ok(endpoints);
        }
        let mut selected = HashSet::new();
        for endpoint in dist_endpoints {
            if let Some(id) = endpoint.proxy_repository_id {
                selected.insert(id);
            }
        }
        if selected.is_empty() {
            return Ok(endpoints);
        }
        let filtered = endpoints
            .into_iter()
            .filter(|row| {
                row.proxy_repository_id
                    .is_some_and(|id| selected.contains(&id))
            })
            .collect::<Vec<_>>();
        if filtered.is_empty() {
            return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
        }
        Ok(filtered)
    }

    /// 落盘发布清单并登记缓存元数据与制品。
    async fn cache_release_manifest(&self, text: &str) {
        let payload = text.as_bytes().to_vec();
        let storage = self.storage.clone();
        let target = PathBuf::from(format!("{UPDATE_CACHE_ROOT}/{RELEASE_MANIFEST_FILE_NAME}"));
        let stored = match tokio::task::spawn_blocking(move || {
            let mut reader = std::io::Cursor::new(payload);
            storage.save(&target, &mut reader)
        })
        .await
        {
            Ok(Ok(stored)) => stored,
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "rustup update-root 发布清单落盘失败");
                return;
            }
            Err(error) => {
                tracing::warn!(error = %error, "rustup update-root 发布清单落盘任务失败");
                return;
            }
        };
        self.record_and_register(RELEASE_MANIFEST_FILE_NAME, &stored)
            .await;
    }

    /// 缓存 update-root 的单文件。
    async fn cache_update_file(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        path: &str,
    ) -> Result<(), AppError> {
        let request = build_request(path)?;
        let result = self.fetcher.fetch_object(&request, endpoints).await?;
        if result.domain_registration_required {
            self.register(path, &result.stored).await;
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
        Ok(())
    }

    /// 为手工落盘的发布清单补写缓存元数据与制品登记。
    async fn record_and_register(&self, path: &str, stored: &StoredObject) {
        let Ok(request) = build_request(path) else {
            return;
        };
        self.fetcher
            .metadata()
            .record_digest(&request, stored)
            .await;
        self.register(path, stored).await;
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

    /// 登记制品；失败只告警，留给后续同步重试。
    async fn register(&self, path: &str, stored: &StoredObject) {
        let cache_path = normalize_platform_slash_path(path);
        if let Err(error) = self
            .registry
            .register_proxy_cached(&cache_path, stored)
            .await
        {
            tracing::warn!(
                path,
                error = %error,
                "rustup update-root 文件已缓存，但制品登记失败，将在后续同步重试"
            );
        }
    }
}

fn build_request(path: &str) -> Result<ProxyCacheRequest, AppError> {
    let cache_path = normalize_platform_slash_path(path);
    ProxyCacheRequest::new(
        ProxyCacheNamespace::RustupUpdate,
        RUSTUP_REPOSITORY_CODE,
        UPDATE_CACHE_ROOT,
        cache_path.as_str(),
        Some(RUSTUP_MEDIA_TYPE),
    )
    .map(|request| request.with_upstream_path(path))
}

/// 从 `release-stable.toml` 解析 rustup 版本。
pub fn parse_rustup_version(text: &str) -> Result<String, AppError> {
    let value = toml::from_str::<toml::Value>(text).map_err(|error| {
        AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "rustup release-stable.toml 解析失败",
        )
        .with_source(error)
    })?;
    let version = value
        .get("version")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| is_safe_path_segment(value));
    match version {
        Some(version) => Ok(version.to_owned()),
        None => Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "rustup release-stable.toml 缺少合法 version",
        )),
    }
}

/// 规范化 host triple 列表：去空白、转小写、去重保序。
pub fn normalize_host_triples(host_triples: &[String]) -> Result<Vec<String>, AppError> {
    let mut result: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in host_triples {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 快照范围会把 rust-src 等平台无关文件收敛成通配符 `*`。
        // update-root 只需要有 rustup-init 的平台，通配符表示「不限平台」，
        // 交给空 requested 的回退逻辑按内置白名单与 manifest 平台展开。
        if trimmed == "*" {
            continue;
        }
        let normalized = trimmed.to_ascii_lowercase();
        if !is_safe_path_segment(&normalized) {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("rustup host triple 不合法: {trimmed}"),
            ));
        }
        if seen.insert(normalized.clone()) {
            result.push(normalized);
        }
    }
    Ok(result)
}

/// 按目标三元组推导 rustup 引导文件名。
pub fn rustup_init_file_name(triple: &str) -> &'static str {
    if triple.contains(WINDOWS_TRIPLE_MARKER) {
        RUSTUP_INIT_WINDOWS_FILE_NAME
    } else {
        RUSTUP_INIT_FILE_NAME
    }
}

/// 单段路径安全字符：字母、数字与 `. _ + -`。
fn is_safe_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-'))
        && validate_path_segment(value).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rustup_version() {
        let text = "schema-version = \"1\"\nversion = \"1.28.1\"\n";
        assert_eq!(parse_rustup_version(text).unwrap(), "1.28.1");
    }

    #[test]
    fn rejects_invalid_version() {
        let text = "version = \"../evil\"\n";
        assert_eq!(
            parse_rustup_version(text).unwrap_err().code(),
            ErrorCode::ProxyUpstreamInvalid
        );
        assert_eq!(
            parse_rustup_version("not toml").unwrap_err().code(),
            ErrorCode::ProxyUpstreamInvalid
        );
    }

    #[test]
    fn normalizes_host_triples() {
        let triples = normalize_host_triples(&[
            " X86_64-unknown-linux-gnu ".to_owned(),
            "x86_64-unknown-linux-gnu".to_owned(),
            "  ".to_owned(),
            "aarch64-apple-darwin".to_owned(),
        ])
        .unwrap();
        assert_eq!(
            triples,
            vec![
                "x86_64-unknown-linux-gnu".to_owned(),
                "aarch64-apple-darwin".to_owned(),
            ]
        );
    }

    #[test]
    fn rejects_unsafe_triple() {
        let error = normalize_host_triples(&["../etc/passwd".to_owned()]).unwrap_err();
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn ignores_wildcard_host_triple() {
        let triples = normalize_host_triples(&["*".to_owned()]).unwrap();
        assert!(triples.is_empty());
        let triples =
            normalize_host_triples(&["*".to_owned(), "x86_64-unknown-linux-gnu".to_owned()])
                .unwrap();
        assert_eq!(triples, vec!["x86_64-unknown-linux-gnu".to_owned()]);
    }

    #[test]
    fn picks_windows_init_file_name() {
        assert_eq!(
            rustup_init_file_name("x86_64-pc-windows-msvc"),
            "rustup-init.exe"
        );
        assert_eq!(
            rustup_init_file_name("aarch64-unknown-linux-gnu"),
            "rustup-init"
        );
    }
}
