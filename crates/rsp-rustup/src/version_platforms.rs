//! rustup 版本化平台目录：按目标版本读取该版本真实可用的主机平台、目标平台与组件。
//!
//! 解析顺序固定为：已有快照 → 本地 manifest 缓存 → 按代理拉取上游 manifest。
//! 上游 manifest 按「manifest 路径 + 代理签名」缓存，TTL 取 `[`proxy.cache`].rustup_manifest_ttl_ms`。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::entity::{rustup_channel_pointer, rustup_package_file, rustup_snapshot};
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::ProxyHealthRegistry;
use rsp_platform::proxy::http_client::client_with_total_timeout;
use rsp_platform::proxy::support::{build_upstream_uri, rustup_dist_path};
use rsp_platform::proxy::{ProxyEndpointKind, ProxyService};
use rsp_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::sea_query::ExprTrait;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::channel_service::POINTER_STATUS_PROMOTED;
use crate::manifest::{RustupManifest, parse_manifest};
use crate::path::{
    DIST_CACHE_ROOT, ManifestIdentity, dist_cache_path, manifest_path_for, normalize_identity,
    parse_identity,
};
use crate::snapshot_sync::SNAPSHOT_MODE_FULL;
use crate::sync_task::{ProxySnapshot, describe_error};
use crate::version::{is_rolling_channel, normalize_version};

/// manifest 只来自快照时的平台目录来源标识。
pub const PLATFORMS_SOURCE_SNAPSHOT: &str = "snapshot";
/// manifest 来自本地 dist 缓存时的平台目录来源标识。
pub const PLATFORMS_SOURCE_MANIFEST_CACHE: &str = "manifest-cache";
/// manifest 来自上游拉取时的平台目录来源标识。
pub const PLATFORMS_SOURCE_UPSTREAM: &str = "upstream";

/// 主机平台必须具备的基础组件（真实 manifest 中 `pkg.rust` 本身也只出现在主机平台）。
const HOST_BASE_PACKAGES: [&str; 4] = ["cargo", "rust", "rust-std", "rustc"];

/// 版本化平台目录中的单个平台。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupVersionPlatformView {
    /// 平台三元组。
    pub triple: String,
    /// 该版本是否提供该平台。
    pub available: bool,
    /// 该平台可用的包名列表（按字母序）。
    pub components: Vec<String>,
}

/// 指定 rustup 版本的平台目录。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RustupVersionPlatformsView {
    /// 规整后的请求版本或 channel。
    pub version: String,
    /// 解析出的精确 Rust 工具链版本。
    pub resolved_version: String,
    /// 平台目录来源：snapshot / manifest-cache / upstream。
    pub source: String,
    /// 可作为主机平台的三元组（具备基础组件或包含 rust 包）。
    pub host_platforms: Vec<RustupVersionPlatformView>,
    /// 可作为目标平台的三元组。
    pub target_platforms: Vec<RustupVersionPlatformView>,
    /// 解析过程中的非致命提示（例如某个代理失败后改用下一个）。
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct CachedManifest {
    manifest: RustupManifest,
    expires_at: Instant,
}

/// 版本化平台目录的上游 manifest 缓存，进程内可按应用实例共享。
#[derive(Debug, Default)]
pub struct RustupVersionPlatformsCache {
    entries: Mutex<HashMap<String, CachedManifest>>,
}

impl RustupVersionPlatformsCache {
    /// 构造空缓存。
    pub fn new() -> Self {
        Self::default()
    }

    fn get(&self, key: &str) -> Option<RustupManifest> {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        match guard.get(key) {
            Some(entry) if entry.expires_at > now => Some(entry.manifest.clone()),
            Some(_) => {
                guard.remove(key);
                None
            }
            None => None,
        }
    }

    fn insert(&self, key: String, manifest: RustupManifest, ttl: Duration) {
        if ttl.is_zero() {
            return;
        }
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        if guard.len() >= 256 {
            guard.retain(|_, entry| entry.expires_at > now);
            if guard.len() >= 256 {
                guard.clear();
            }
        }
        guard.insert(
            key,
            CachedManifest {
                manifest,
                expires_at: now + ttl,
            },
        );
    }
}

/// 版本化平台目录服务。
pub struct RustupVersionPlatformsService {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    health: Arc<ProxyHealthRegistry>,
    cache: Arc<RustupVersionPlatformsCache>,
}

impl RustupVersionPlatformsService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            config,
            storage,
            health,
            cache: Arc::new(RustupVersionPlatformsCache::new()),
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 注入共享的 manifest 缓存。
    pub fn with_cache(mut self, cache: Arc<RustupVersionPlatformsCache>) -> Self {
        self.cache = cache;
        self
    }

    /// 获取指定版本的平台目录；自动模式下解析当前生效的 rustup 代理。
    pub async fn platforms(
        &self,
        raw_version: &str,
    ) -> Result<RustupVersionPlatformsView, AppError> {
        let requested = normalize_version(raw_version)?;
        let effective = self.resolve_channel_version(&requested).await?;
        if let Some(mut view) = self.snapshot_platforms(&effective).await? {
            view.version = requested;
            return Ok(view);
        }
        if let Some(mut view) = self.local_manifest_platforms(&effective).await? {
            view.version = requested;
            return Ok(view);
        }
        let proxies = self.auto_proxies().await?;
        let mut view = self.upstream_platforms(&effective, &proxies).await?;
        view.version = requested;
        Ok(view)
    }

    /// 用指定代理获取平台目录（供同步任务校验复用任务已解析的代理）。
    pub(crate) async fn platforms_with_proxies(
        &self,
        raw_version: &str,
        proxies: &[ProxySnapshot],
    ) -> Result<RustupVersionPlatformsView, AppError> {
        let requested = normalize_version(raw_version)?;
        let effective = self.resolve_channel_version(&requested).await?;
        if let Some(mut view) = self.snapshot_platforms(&effective).await? {
            view.version = requested;
            return Ok(view);
        }
        if let Some(mut view) = self.local_manifest_platforms(&effective).await? {
            view.version = requested;
            return Ok(view);
        }
        let mut view = self.upstream_platforms(&effective, proxies).await?;
        view.version = requested;
        Ok(view)
    }

    /// 滚动 channel 优先解析为已提升指针指向的精确版本；无指针时保留 channel 原值。
    async fn resolve_channel_version(&self, requested: &str) -> Result<String, AppError> {
        if !is_rolling_channel(requested) {
            return Ok(requested.to_owned());
        }
        let pointer = rustup_channel_pointer::Entity::find()
            .filter(rustup_channel_pointer::Column::Channel.eq(requested))
            .filter(rustup_channel_pointer::Column::Status.eq(POINTER_STATUS_PROMOTED))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(pointer
            .map(|pointer| pointer.version)
            .map(|version| normalize_version(&version).unwrap_or(version))
            .filter(|version| !version.trim().is_empty())
            .unwrap_or_else(|| requested.to_owned()))
    }

    /// 校验同步范围（主机平台、目标平台、组件）在指定版本中可用。
    pub(crate) async fn validate_scope(
        &self,
        raw_version: &str,
        hosts: &[String],
        targets: &[String],
        components: &[String],
        proxies: &[ProxySnapshot],
        sync_mode: i32,
    ) -> Result<(), AppError> {
        if sync_mode == SNAPSHOT_MODE_FULL {
            return Ok(());
        }
        validate_scope_shape(hosts, targets, components)?;
        let view = self.platforms_with_proxies(raw_version, proxies).await?;
        validate_scope_against_view(&view, hosts, targets, components)
    }

    async fn snapshot_platforms(
        &self,
        requested: &str,
    ) -> Result<Option<RustupVersionPlatformsView>, AppError> {
        let version_key = normalize_identity(requested);
        let snapshot = rustup_snapshot::Entity::find()
            .filter(
                rustup_snapshot::Column::VersionKey
                    .eq(version_key)
                    .or(rustup_snapshot::Column::Version.eq(requested.to_owned())),
            )
            .order_by_desc(rustup_snapshot::Column::Id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        let Some(snapshot) = snapshot else {
            return Ok(None);
        };
        let files = rustup_package_file::Entity::find()
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot.id))
            .filter(rustup_package_file::Column::Available.eq(true))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if files.is_empty() {
            return Ok(None);
        }
        let resolved =
            normalize_version(&snapshot.version).unwrap_or_else(|_| requested.to_owned());
        Ok(Some(platforms_from_snapshot_files(
            requested, &resolved, &files,
        )))
    }

    async fn local_manifest_platforms(
        &self,
        requested: &str,
    ) -> Result<Option<RustupVersionPlatformsView>, AppError> {
        let identity = parse_identity(requested)
            .unwrap_or_else(|| ManifestIdentity::Version(requested.to_owned()));
        let manifest_path = manifest_path_for(&identity);
        let relative = format!("{DIST_CACHE_ROOT}/{}", dist_cache_path(&manifest_path));
        let path = self.storage.resolve(std::path::Path::new(&relative))?;
        let text = tokio::task::spawn_blocking(move || match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(AppError::new(ErrorCode::InternalError).with_source(error)),
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let Some(text) = text else {
            return Ok(None);
        };
        let Ok(manifest) = parse_manifest(&text, Some(requested)) else {
            tracing::debug!(
                version = requested,
                "本地 rustup manifest 解析失败，回退上游拉取"
            );
            return Ok(None);
        };
        let resolved = normalize_version(&manifest.version)?;
        Ok(Some(platforms_from_manifest(
            requested,
            &resolved,
            PLATFORMS_SOURCE_MANIFEST_CACHE,
            &manifest,
            Vec::new(),
        )))
    }

    async fn auto_proxies(&self) -> Result<Vec<ProxySnapshot>, AppError> {
        let service = ProxyService::new(self.db.clone(), self.config.clone())?
            .with_health(Arc::clone(&self.health));
        let endpoints = service
            .effective_endpoints(
                DEFAULT_RUSTUP_REPOSITORY_CODE,
                ProxyEndpointKind::RustupDist,
            )
            .await?;
        let proxies: Vec<ProxySnapshot> = endpoints
            .iter()
            .filter_map(ProxySnapshot::from_endpoint)
            .collect();
        if proxies.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "没有可用的 rustup 代理",
            ));
        }
        Ok(proxies)
    }

    async fn upstream_platforms(
        &self,
        requested: &str,
        proxies: &[ProxySnapshot],
    ) -> Result<RustupVersionPlatformsView, AppError> {
        if proxies.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "没有可用的 rustup 代理",
            ));
        }
        let identity = parse_identity(requested)
            .unwrap_or_else(|| ManifestIdentity::Version(requested.to_owned()));
        let manifest_path = manifest_path_for(&identity);
        let cache_key = format!(
            "{manifest_path}|{}",
            proxies
                .iter()
                .map(|proxy| format!(
                    "{}|{}|{}",
                    proxy.proxy_repository_id.unwrap_or(0),
                    proxy.proxy_code.as_deref().unwrap_or(""),
                    proxy.rustup_dist_url
                ))
                .collect::<Vec<_>>()
                .join(";")
        );
        let (manifest, warnings) = if let Some(manifest) = self.cache.get(&cache_key) {
            (manifest, Vec::new())
        } else {
            let mut warnings = Vec::new();
            let mut found: Option<RustupManifest> = None;
            let mut last_error: Option<AppError> = None;
            let max_text_bytes =
                usize::try_from(self.config.proxy.cache.max_text_bytes).unwrap_or(usize::MAX);
            for proxy in proxies {
                let endpoint = proxy.to_endpoint();
                match fetch_manifest_text(&endpoint, &manifest_path, max_text_bytes, requested)
                    .await
                {
                    Ok(manifest) => {
                        found = Some(manifest);
                        break;
                    }
                    Err(error) => {
                        let label = proxy
                            .proxy_code
                            .clone()
                            .or_else(|| proxy.proxy_repository_id.map(|id| id.to_string()))
                            .unwrap_or_else(|| proxy.rustup_dist_url.clone());
                        warnings.push(format!(
                            "代理 {label} 拉取 rustup manifest 失败: {}",
                            describe_error(&error)
                        ));
                        last_error = Some(error);
                    }
                }
            }
            let manifest = match found {
                Some(manifest) => manifest,
                None => {
                    return Err(last_error.unwrap_or_else(|| {
                        AppError::with_message(
                            ErrorCode::ProxyUpstreamError,
                            "拉取 rustup manifest 失败",
                        )
                    }));
                }
            };
            let ttl = Duration::from_millis(self.config.proxy.cache.rustup_manifest_ttl_ms);
            self.cache.insert(cache_key, manifest.clone(), ttl);
            (manifest, warnings)
        };
        let resolved = normalize_version(&manifest.version)?;
        Ok(platforms_from_manifest(
            requested,
            &resolved,
            PLATFORMS_SOURCE_UPSTREAM,
            &manifest,
            warnings,
        ))
    }
}

async fn fetch_manifest_text(
    endpoint: &rsp_platform::proxy::EffectiveProxyEndpoint,
    manifest_path: &str,
    max_text_bytes: usize,
    requested: &str,
) -> Result<RustupManifest, AppError> {
    let root = endpoint.root().ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "代理未配置 rustup dist 根地址",
        )
    })?;
    let upstream_path = rustup_dist_path(root, manifest_path);
    let url = build_upstream_uri(root, &upstream_path)?;
    let client = client_with_total_timeout(endpoint, Some(endpoint.response_timeout()))?;
    let response = client.get(&url).send().await.map_err(|error| {
        AppError::with_message(ErrorCode::ProxyUpstreamError, "代理上游请求失败").with_source(error)
    })?;
    let status = response.status();
    if !status.is_success() {
        let code = if status == reqwest::StatusCode::NOT_FOUND {
            ErrorCode::ArtifactFileNotFound
        } else {
            ErrorCode::ProxyUpstreamError
        };
        return Err(AppError::with_message(
            code,
            format!("上游拉取失败，状态码: {}", status.as_u16()),
        ));
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.try_next().await.map_err(|error| {
        AppError::with_message(ErrorCode::ProxyUpstreamError, "代理上游请求失败").with_source(error)
    })? {
        if bytes.len().saturating_add(chunk.len()) > max_text_bytes {
            return Err(AppError::with_message(
                ErrorCode::ProxyTextTooLarge,
                format!("上游文本响应超过大小上限: {max_text_bytes}"),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(bytes).map_err(|error| {
        AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "上游文本响应不是合法 UTF-8",
        )
        .with_source(error)
    })?;
    parse_manifest(&text, Some(requested))
}

/// 从快照包文件构造平台目录，供快照补拉预检/补拉直接复用当前快照数据。
pub(crate) fn platforms_from_snapshot_files(
    requested: &str,
    resolved: &str,
    files: &[rustup_package_file::Model],
) -> RustupVersionPlatformsView {
    let entries = files
        .iter()
        .filter(|file| file.available)
        .map(|file| {
            (
                file.package_name.clone(),
                file.target_triple.clone().unwrap_or_default(),
                file.host_triple.clone().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    build_platform_view(
        requested,
        resolved,
        PLATFORMS_SOURCE_SNAPSHOT,
        entries.into_iter(),
        Vec::new(),
    )
}

fn platforms_from_manifest(
    requested: &str,
    resolved: &str,
    source: &str,
    manifest: &RustupManifest,
    warnings: Vec<String>,
) -> RustupVersionPlatformsView {
    let entries = manifest
        .files
        .iter()
        .filter(|file| file.available)
        .map(|file| {
            (
                file.package_name.clone(),
                file.target_triple.clone(),
                file.host_triple.clone(),
            )
        })
        .collect::<Vec<_>>();
    build_platform_view(requested, resolved, source, entries.into_iter(), warnings)
}

fn build_platform_view(
    requested: &str,
    resolved: &str,
    source: &str,
    files: impl Iterator<Item = (String, String, String)>,
    warnings: Vec<String>,
) -> RustupVersionPlatformsView {
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (package, target, host) in files {
        let package = package.trim().to_ascii_lowercase();
        if package.is_empty() {
            continue;
        }
        let triple = if !target.trim().is_empty() {
            target.trim()
        } else {
            host.trim()
        }
        .to_ascii_lowercase();
        if triple.is_empty() || triple == "*" {
            continue;
        }
        grouped.entry(triple).or_default().insert(package);
    }
    let mut host_platforms = Vec::new();
    let mut target_platforms = Vec::new();
    for (triple, packages) in &grouped {
        let components: Vec<String> = packages.iter().cloned().collect();
        let is_host = HOST_BASE_PACKAGES
            .iter()
            .all(|required| packages.contains(*required))
            || packages.contains("rust");
        if is_host {
            host_platforms.push(RustupVersionPlatformView {
                triple: triple.clone(),
                available: true,
                components: components.clone(),
            });
        }
        target_platforms.push(RustupVersionPlatformView {
            triple: triple.clone(),
            available: true,
            components,
        });
    }
    RustupVersionPlatformsView {
        version: requested.to_owned(),
        resolved_version: resolved.to_owned(),
        source: source.to_owned(),
        host_platforms,
        target_platforms,
        warnings,
    }
}

fn validate_scope_shape(
    hosts: &[String],
    targets: &[String],
    components: &[String],
) -> Result<(), AppError> {
    let non_empty = |values: &[String]| values.iter().any(|value| !value.trim().is_empty());
    if !non_empty(hosts) && !non_empty(targets) && !non_empty(components) {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "同步范围不能为空：请至少选择一个主机平台、目标平台或组件",
        ));
    }
    Ok(())
}

/// 按版本化平台目录校验范围；主机/目标含 `*` 通配时跳过对应维度的平台校验。
pub(crate) fn validate_scope_against_view(
    view: &RustupVersionPlatformsView,
    hosts: &[String],
    targets: &[String],
    components: &[String],
) -> Result<(), AppError> {
    let host_values = clean_values(hosts);
    let target_values = clean_values(targets);
    let component_values = clean_values(components);
    let hosts_wildcard = host_values.iter().any(|value| value == "*");
    let targets_wildcard = target_values.iter().any(|value| value == "*");
    let available_hosts: BTreeSet<&str> = view
        .host_platforms
        .iter()
        .map(|platform| platform.triple.as_str())
        .collect();
    let available_targets: BTreeSet<&str> = view
        .target_platforms
        .iter()
        .map(|platform| platform.triple.as_str())
        .collect();
    if !hosts_wildcard {
        for host in &host_values {
            if !available_hosts.contains(host.as_str()) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("目标版本 {} 不支持主机平台: {host}", view.resolved_version),
                ));
            }
        }
    }
    if !targets_wildcard {
        for target in &target_values {
            if !available_targets.contains(target.as_str()) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!(
                        "目标版本 {} 不支持目标平台: {target}",
                        view.resolved_version
                    ),
                ));
            }
        }
    }
    if !component_values.is_empty() {
        let mut available_packages: BTreeSet<&str> = BTreeSet::new();
        for platform in &view.target_platforms {
            for package in &platform.components {
                available_packages.insert(package.as_str());
            }
        }
        for component in &component_values {
            let matched = available_packages.iter().any(|package| {
                *package == component
                    || package
                        .strip_suffix("-preview")
                        .is_some_and(|base| base == component)
            });
            if !matched {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("目标版本 {} 不包含组件: {component}", view.resolved_version),
                ));
            }
        }
    }
    Ok(())
}

fn clean_values(values: &[String]) -> Vec<String> {
    let mut cleaned = Vec::new();
    for value in values {
        let normalized = value.trim().to_ascii_lowercase();
        if !normalized.is_empty() && !cleaned.contains(&normalized) {
            cleaned.push(normalized);
        }
    }
    cleaned
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::with_message(ErrorCode::InternalError, "查询数据库失败").with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::RustupManifestFile;

    fn manifest_file(package: &str, triple: &str, available: bool) -> RustupManifestFile {
        RustupManifestFile {
            package_name: package.to_owned(),
            component_kind: "package".to_owned(),
            host_triple: triple.to_owned(),
            target_triple: triple.to_owned(),
            file_name: format!("{package}-{triple}.tar.xz"),
            upstream_url: format!("https://example.invalid/dist/{package}-{triple}.tar.xz"),
            sha256: None,
            size_bytes: 1,
            available,
        }
    }

    #[test]
    fn platforms_split_hosts_and_targets() {
        let manifest = RustupManifest {
            version: "1.79.0".to_owned(),
            release_date: None,
            files: vec![
                manifest_file("rust", "x86_64-unknown-linux-gnu", true),
                manifest_file("rustc", "x86_64-unknown-linux-gnu", true),
                manifest_file("cargo", "x86_64-unknown-linux-gnu", true),
                manifest_file("rust-std", "x86_64-unknown-linux-gnu", true),
                manifest_file("rust-std", "wasm32-unknown-unknown", true),
                manifest_file("rust-src", "x86_64-unknown-linux-gnu", true),
                manifest_file("rust", "unavailable-triple", false),
            ],
            matrix_entries: Vec::new(),
        };
        let view = platforms_from_manifest(
            "stable",
            "1.79.0",
            PLATFORMS_SOURCE_MANIFEST_CACHE,
            &manifest,
            Vec::new(),
        );
        assert_eq!(
            view.host_platforms
                .iter()
                .map(|p| p.triple.as_str())
                .collect::<Vec<_>>(),
            vec!["x86_64-unknown-linux-gnu"]
        );
        assert_eq!(view.target_platforms.len(), 2);
        assert!(
            validate_scope_against_view(
                &view,
                &["x86_64-unknown-linux-gnu".to_owned()],
                &["wasm32-unknown-unknown".to_owned()],
                &["rust-src".to_owned()],
            )
            .is_ok()
        );
        let error =
            validate_scope_against_view(&view, &["aarch64-unknown-linux-gnu".to_owned()], &[], &[])
                .expect_err("不存在的平台应被拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        assert!(error.message().contains("不支持主机平台"));
    }

    #[test]
    fn wildcard_platform_skips_platform_check_but_components_still_checked() {
        let manifest = RustupManifest {
            version: "1.79.0".to_owned(),
            release_date: None,
            files: vec![manifest_file("rust", "x86_64-unknown-linux-gnu", true)],
            matrix_entries: Vec::new(),
        };
        let view = platforms_from_manifest(
            "1.79.0",
            "1.79.0",
            PLATFORMS_SOURCE_SNAPSHOT,
            &manifest,
            Vec::new(),
        );
        assert!(
            validate_scope_against_view(&view, &["*".to_owned()], &["*".to_owned()], &[]).is_ok()
        );
        let error =
            validate_scope_against_view(&view, &["*".to_owned()], &[], &["clippy".to_owned()])
                .expect_err("组件仍需校验");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        assert!(error.message().contains("不包含组件"));
    }
}
