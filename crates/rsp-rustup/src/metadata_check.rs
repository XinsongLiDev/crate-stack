//! rustup 元数据预检：在真正建任务前，逐个代理验证 manifest 是否可用。
//!
//! 预检只读上游、不写缓存、不改快照，返回每个代理的成败、耗时与解析结果，
//! 供前端在建任务前提示「哪些代理当前不可用」。

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Utc};
use futures_util::TryStreamExt;
use futures_util::future::join_all;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::support::{build_upstream_uri, rustup_dist_path};
use rsp_platform::proxy::{
    EffectiveProxyEndpoint, ProxyEndpointKind, ProxyHealthRegistry, ProxyProtocolSet,
    ProxyProtocolType, ProxyService,
};
use rsp_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::manifest::parse_manifest;
use crate::path::{ManifestIdentity, manifest_path_for, parse_identity};
use crate::sync_task::{
    PROXY_SELECTION_AUTO, ProxySnapshot, describe_error, resolve_proxy_selection_mode,
};
use crate::version::normalize_version;

/// 预检请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckRequest {
    /// channel 名称，与 version 二选一。
    pub channel: Option<String>,
    /// 目标版本。
    pub version: Option<String>,
    /// 代理选择模式 code，缺省按自动处理。
    pub proxy_selection_mode: Option<i32>,
    /// 指定代理仓库 ID。
    #[serde(default)]
    pub proxy_repository_ids: Vec<i64>,
}

/// 单个代理的预检结果。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckItemView {
    /// 代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 代理仓库编码。
    pub proxy_code: Option<String>,
    /// 上游 dist 根地址。
    pub upstream_root: Option<String>,
    /// 实际请求的 manifest 地址。
    pub manifest_url: Option<String>,
    /// 是否成功。
    pub success: bool,
    /// HTTP 状态码，未拿到响应时为空。
    pub status_code: Option<u16>,
    /// 耗时毫秒。
    pub elapsed_millis: i64,
    /// manifest 声明的版本。
    pub version: Option<String>,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 文件条目数。
    pub file_count: i64,
    /// 矩阵条目数。
    pub matrix_entry_count: i64,
    /// 失败原因；成功时为空。
    pub message: Option<String>,
}

/// 预检汇总。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckView {
    /// 归一化后的请求版本。
    pub requested_version: String,
    /// 请求的 manifest 相对路径。
    pub manifest_path: String,
    /// 代理选择模式 code。
    pub proxy_selection_mode: i32,
    /// 是否至少有一个代理可用。
    pub any_success: bool,
    /// 逐个代理的结果，顺序即实际拉取顺序。
    pub items: Vec<RustupMetadataCheckItemView>,
    /// 服务端时间。
    pub server_time: DateTime<FixedOffset>,
}

/// 预检服务。
#[derive(Debug, Clone)]
pub struct RustupMetadataCheckService {
    db: DatabaseConnection,
    config: Config,
    max_text_bytes: usize,
    health: Arc<ProxyHealthRegistry>,
}

impl RustupMetadataCheckService {
    /// 构造服务。
    ///
    /// 预检只读上游，不需要落盘，因此 `storage` 只为与其它 rustup 服务的构造签名
    /// 保持一致而保留；一旦确认无调用方依赖，应连同调用点一起删除。
    pub fn new(db: DatabaseConnection, config: Config, _storage: LocalStorage) -> Self {
        let max_text_bytes = config.proxy.cache.max_text_bytes as usize;
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            config,
            max_text_bytes,
            health,
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 执行一次预检。
    pub async fn check(
        &self,
        request: &RustupMetadataCheckRequest,
    ) -> Result<RustupMetadataCheckView, AppError> {
        let mode = resolve_proxy_selection_mode(request.proxy_selection_mode)?;
        let raw = first_present(request.version.as_deref(), request.channel.as_deref())
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "Rust 版本不能为空")
            })?;
        let requested_version = normalize_version(raw)?;
        let identity = parse_identity(&requested_version)
            .unwrap_or_else(|| ManifestIdentity::Version(requested_version.clone()));
        let manifest_path = manifest_path_for(&identity);
        let requested_label = identity.as_str();
        let requested_label_ref = requested_label.as_str();
        let proxies = self.proxies(mode, &request.proxy_repository_ids).await?;
        // 各代理之间没有依赖，并发探测，避免候选代理逐个超时把耗时累加超过请求预算。
        // `join_all` 保持输入顺序，因此 items 仍与实际拉取顺序一致。
        let manifest_path_ref = manifest_path.as_str();
        let items = join_all(proxies.iter().map(|snapshot| {
            let endpoint = snapshot.to_endpoint();
            async move {
                self.check_one(&endpoint, manifest_path_ref, requested_label_ref)
                    .await
            }
        }))
        .await;
        let any_success = items.iter().any(|item| item.success);
        Ok(RustupMetadataCheckView {
            requested_version,
            manifest_path,
            proxy_selection_mode: mode,
            any_success,
            items,
            server_time: Utc::now().fixed_offset(),
        })
    }

    async fn check_one(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        manifest_path: &str,
        requested_label: &str,
    ) -> RustupMetadataCheckItemView {
        let started = Instant::now();
        let mut item = RustupMetadataCheckItemView {
            proxy_repository_id: endpoint.proxy_repository_id,
            proxy_code: endpoint.proxy_code.clone(),
            upstream_root: endpoint.root().map(str::to_owned),
            manifest_url: None,
            success: false,
            status_code: None,
            elapsed_millis: 0,
            version: None,
            release_date: None,
            file_count: 0,
            matrix_entry_count: 0,
            message: None,
        };
        let Some(root) = endpoint.root() else {
            item.elapsed_millis = elapsed_millis(started);
            item.message = Some("代理未配置 rustup dist 根地址".to_owned());
            return item;
        };
        let upstream_path = rustup_dist_path(root, manifest_path);
        item.manifest_url = build_upstream_uri(root, &upstream_path).ok();
        let text = match self.fetch_manifest_text(endpoint, &upstream_path).await {
            Ok(text) => text,
            Err(failure) => {
                item.elapsed_millis = elapsed_millis(started);
                item.status_code = failure.status.map(|status| status.as_u16());
                item.message = Some(describe_error(&failure.error));
                return item;
            }
        };
        match parse_manifest(&text, Some(requested_label)) {
            Ok(manifest) => {
                item.success = true;
                item.version = Some(manifest.version);
                item.release_date = manifest.release_date;
                item.file_count = i64::try_from(manifest.files.len()).unwrap_or(i64::MAX);
                item.matrix_entry_count =
                    i64::try_from(manifest.matrix_entries.len()).unwrap_or(i64::MAX);
            }
            Err(error) => {
                item.message = Some(describe_error(&error));
            }
        }
        item.elapsed_millis = elapsed_millis(started);
        item
    }

    /// 用结构化状态码拉取一次 manifest 文本。
    ///
    /// 预检需要把上游状态码原样回给前端（404、403、503 的运维含义完全不同），
    /// 因此不能沿用外层把状态码塞进错误文案的做法：这里直接读
    /// `reqwest::Response::status()`，把 `StatusCode` 挂在失败结构上，
    /// 文案仍走统一的 `AppError` → `describe_error`。
    async fn fetch_manifest_text(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        upstream_path: &str,
    ) -> Result<String, MetadataFetchFailure> {
        let root = endpoint.root().ok_or_else(|| {
            MetadataFetchFailure::new(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "代理未配置 rustup dist 根地址",
            )
        })?;
        let url =
            build_upstream_uri(root, upstream_path).map_err(MetadataFetchFailure::from_error)?;
        let client = metadata_client(endpoint)?;
        let response = client.get(&url).send().await.map_err(|error| {
            MetadataFetchFailure::new(ErrorCode::ProxyUpstreamError, "代理上游请求失败")
                .with_source(error)
        })?;
        let status = response.status();
        if !status.is_success() {
            return Err(MetadataFetchFailure::status(status));
        }
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.try_next().await.map_err(|error| {
            MetadataFetchFailure::new(ErrorCode::ProxyUpstreamError, "代理上游请求失败")
                .with_source(error)
        })? {
            if bytes.len().saturating_add(chunk.len()) > self.max_text_bytes {
                return Err(MetadataFetchFailure::new(
                    ErrorCode::ProxyTextTooLarge,
                    format!("上游文本响应超过大小上限: {}", self.max_text_bytes),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).map_err(|error| {
            MetadataFetchFailure::new(
                ErrorCode::ProxyUpstreamInvalid,
                "上游文本响应不是合法 UTF-8",
            )
            .with_source(error)
        })
    }

    async fn proxies(
        &self,
        mode: i32,
        proxy_repository_ids: &[i64],
    ) -> Result<Vec<ProxySnapshot>, AppError> {
        if mode == PROXY_SELECTION_AUTO {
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
                return Err(AppError::new(ErrorCode::CargoRepositoryZipMissingEntry));
            }
            return Ok(proxies);
        }
        let mut ids: Vec<i64> = Vec::new();
        for id in proxy_repository_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        if ids.is_empty() {
            return Err(AppError::new(ErrorCode::CargoExportRegistryLimitExceeded));
        }
        let rows = rsp_infra::entity::proxy_repository::Entity::find()
            .filter(rsp_infra::entity::proxy_repository::Column::Id.is_in(ids.clone()))
            .all(&self.db)
            .await
            .map_err(|error| {
                AppError::with_message(ErrorCode::InternalError, "查询代理仓库失败")
                    .with_source(error)
            })?;
        let mut proxies = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(row) = rows.iter().find(|row| row.id == id) else {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("代理仓库不存在: {id}"),
                ));
            };
            if !row.enabled {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("代理仓库已停用: {}", row.code),
                ));
            }
            if !ProxyProtocolSet::parse(&row.protocol_types).contains(ProxyProtocolType::Rustup) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("代理仓库未启用 rustup 协议: {}", row.code),
                ));
            }
            let Some(dist_url) = row
                .rustup_dist_url
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    format!("代理仓库缺少 rustup dist 地址: {}", row.code),
                ));
            };
            proxies.push(ProxySnapshot {
                proxy_repository_id: Some(row.id),
                proxy_code: Some(row.code.clone()),
                priority: 0,
                rustup_dist_url: dist_url.to_owned(),
                connect_timeout_ms: row.connect_timeout_ms,
                read_timeout_ms: row.read_timeout_ms,
                response_timeout_ms: row.response_timeout_ms,
                download_idle_timeout_ms: row.download_idle_timeout_ms,
                download_total_timeout_ms: row.download_total_timeout_ms,
                retry_count: row.retry_count,
                retry_backoff_ms: row.retry_backoff_ms,
                max_redirects: row.max_redirects,
                max_concurrent_downloads: row.max_concurrent_downloads,
                http_proxy_url: row.http_proxy_url.clone(),
                tls_verify: row.tls_verify,
                user_agent: row.user_agent.clone(),
            });
        }
        Ok(proxies)
    }
}

fn elapsed_millis(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

fn first_present<'a>(left: Option<&'a str>, right: Option<&'a str>) -> Option<&'a str> {
    match left.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => Some(value),
        None => right.map(str::trim).filter(|value| !value.is_empty()),
    }
}

/// 一次预检拉取的失败结果：结构化状态码 + 对外文案。
///
/// 不用 `AppError` 承载状态码：它的字段是私有的，且把状态码编码进文案再解析回来
/// 正是这里要消除的脆弱做法。`status` 只在本模块内部流动，序列化时降级成 u16。
struct MetadataFetchFailure {
    status: Option<reqwest::StatusCode>,
    error: AppError,
}

impl MetadataFetchFailure {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            status: None,
            error: AppError::with_message(code, message),
        }
    }

    fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.error = self.error.with_source(source);
        self
    }

    /// 由上游响应状态构造：404 单独映射为「上游文件不存在」，其余按上游错误处理。
    fn status(status: reqwest::StatusCode) -> Self {
        let code = if status == reqwest::StatusCode::NOT_FOUND {
            ErrorCode::ArtifactFileNotFound
        } else {
            ErrorCode::ProxyUpstreamError
        };
        Self {
            status: Some(status),
            error: AppError::with_message(
                code,
                format!("上游拉取失败，状态码: {}", status.as_u16()),
            ),
        }
    }

    fn from_error(error: AppError) -> Self {
        Self {
            status: None,
            error,
        }
    }
}

/// 构造预检用的 HTTP 客户端。
///
/// 连接超时与读取空闲超时沿用端点配置，另用端点的 `response_timeout_ms`
/// （与 `read_timeout_ms` 取较小值，默认 30000）约束单次探测的总时长，
/// 避免响应缓慢但不断流的端点拖住整个预检；仍需要拿到未经转换的
/// `reqwest::Response`：平台层客户端把非 2xx 直接映射成错误文案，无法还原结构化状态码。
fn metadata_client(
    endpoint: &EffectiveProxyEndpoint,
) -> Result<reqwest::Client, MetadataFetchFailure> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(endpoint.connect_timeout() as u64))
        .read_timeout(Duration::from_millis(
            endpoint.download_idle_timeout() as u64
        ))
        .timeout(Duration::from_millis(endpoint.response_timeout() as u64))
        .redirect(reqwest::redirect::Policy::limited(
            endpoint.max_redirects() as usize
        ))
        .danger_accept_invalid_certs(!endpoint.tls_verify.unwrap_or(true));
    let agent = endpoint
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(rsp_platform::proxy::support::DEFAULT_USER_AGENT);
    builder = builder.user_agent(agent);
    if let Some(proxy) = endpoint
        .http_proxy_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let proxy = reqwest::Proxy::all(proxy).map_err(|error| {
            MetadataFetchFailure::new(ErrorCode::CargoExportFileNameInvalid, "HTTP 代理地址不合法")
                .with_source(error)
        })?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|error| {
        MetadataFetchFailure::new(ErrorCode::InternalError, "构建 HTTP 客户端失败")
            .with_source(error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_found_status_keeps_structured_code() {
        let failure = MetadataFetchFailure::status(reqwest::StatusCode::NOT_FOUND);
        assert_eq!(failure.status, Some(reqwest::StatusCode::NOT_FOUND));
        assert_eq!(failure.status.map(|s| s.as_u16()), Some(404));
        assert_eq!(failure.error.code(), ErrorCode::ArtifactFileNotFound);
        assert_eq!(
            failure.error.message(),
            "上游拉取失败，状态码: 404",
            "文案保留可读状态码，但判定不再依赖解析它"
        );
    }

    #[test]
    fn server_error_status_maps_to_upstream_error() {
        let failure = MetadataFetchFailure::status(reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(failure.status.map(|s| s.as_u16()), Some(503));
        assert_eq!(failure.error.code(), ErrorCode::ProxyUpstreamError);
    }

    #[test]
    fn failures_without_response_carry_no_status() {
        let failure =
            MetadataFetchFailure::new(ErrorCode::CargoRepositoryZipMissingEntry, "代理未配置");
        assert!(failure.status.is_none());
        assert_eq!(
            failure.error.code(),
            ErrorCode::CargoRepositoryZipMissingEntry
        );
    }

    #[test]
    fn clock_and_label_helpers_are_stable() {
        assert!(elapsed_millis(Instant::now()) >= 0);
        assert_eq!(first_present(Some("  "), Some("beta")), Some("beta"));
        assert_eq!(first_present(None, None), None);
        assert_eq!(first_present(Some("1.99.0"), Some("beta")), Some("1.99.0"));
    }
}
