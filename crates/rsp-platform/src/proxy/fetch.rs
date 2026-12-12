//! 代理回源拉取：把上游内容落到本地缓存并维护元数据。
//!
//! + `ProxyFetchSupport`。差异：
//! - 没有边下边回传的 tee 通道，代理下载一律先完整落盘再返回文件响应；
//! - 后台重新验证由 `ProxyRevalidationQueue` 有界执行器承载，队列满时保留旧内容。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use futures_util::TryStreamExt;
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::storage::{LocalStorage, StoredObject};
use sea_orm::DatabaseConnection;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::AsyncRead;
use tokio_util::io::{StreamReader, SyncIoBridge};

use crate::environment::EnvironmentService;

use super::cache::{ProxyCacheMetadataService, UpstreamMetadata};
use super::concurrency::{ActiveCachePathGuard, ActiveCachePaths, ProxyDownloadConcurrencyLimiter};
use super::endpoint::{
    EffectiveProxyEndpoint, ProxyCacheEntryState, ProxyCacheNamespace, ProxyCachePolicy,
    ProxyCacheRequest, source_fingerprint, usable_endpoints,
};
use super::model::ProxyEndpointKind;
use super::revalidation::{ProxyRevalidationQueue, RevalidationAdmission};
use super::runtime;
use super::support;

/// 代理拉取结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyFetchResult {
    /// 落盘后的对象。
    pub stored: StoredObject,
    /// 本次是否真的回源。
    pub fetched_from_upstream: bool,
    /// 是否需要把缓存文件登记到领域表。
    pub domain_registration_required: bool,
}

/// 代理回源拉取服务。
#[derive(Clone)]
pub struct ProxyFetcher {
    db: DatabaseConnection,
    config: Config,
    storage: LocalStorage,
    metadata: ProxyCacheMetadataService,
    flights: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// 按上游连接参数缓存的 HTTP 客户端。
    ///
    /// 每次回源新建客户端会重新握手 TLS，实测到 index.crates.io 单次约 0.35–0.42 秒；
    /// 复用客户端后同连接池内的后续请求不再付这份握手成本。键是影响连接行为的那部分
    /// 端点字段（见 EndpointIdentity），URL 与方法不参与，因此同一上游下的不同路径
    /// 共享一个连接池。实例数被「生效端点组合数」自然限制，不会无界增长。
    clients: Arc<Mutex<HashMap<EndpointIdentity, reqwest::Client>>>,
    concurrency: Arc<ProxyDownloadConcurrencyLimiter>,
    active_paths: Arc<ActiveCachePaths>,
    revalidation: Arc<ProxyRevalidationQueue>,
}

impl std::fmt::Debug for ProxyFetcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyFetcher")
            .finish_non_exhaustive()
    }
}

impl ProxyFetcher {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let metadata = ProxyCacheMetadataService::new(
            db.clone(),
            storage.clone(),
            config.proxy.cache.last_access_update_interval_ms,
        );
        let concurrency = runtime::limiter(&config);
        let revalidation = runtime::revalidation_queue(&config);
        Self {
            db,
            config,
            storage,
            metadata,
            flights: Arc::new(Mutex::new(HashMap::new())),
            clients: Arc::new(Mutex::new(HashMap::new())),
            concurrency,
            active_paths: runtime::active_paths(),
            revalidation,
        }
    }

    /// 缓存元数据服务。
    pub fn metadata(&self) -> &ProxyCacheMetadataService {
        &self.metadata
    }

    /// 拉取一个缓存对象。
    pub async fn fetch_object(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[EffectiveProxyEndpoint],
    ) -> Result<ProxyFetchResult, AppError> {
        let policy = request.policy(&self.config.proxy.cache);
        let relative = request.cache_relative_path();
        let _active = self.mark_active(request);
        let cached = self.cached_file(&relative).await;
        let intranet = self.is_intranet().await;
        let endpoints = usable_endpoints(endpoints);

        if policy.immutable {
            if cached.is_some() {
                let entry = self.cache_entry(request).await;
                return self.cached_result(request, policy, entry.as_ref()).await;
            }
            if intranet {
                return Err(missing_in_cache(&relative));
            }
            return self
                .fetch_with_single_flight(request, &endpoints, None, policy)
                .await;
        }

        let owned = endpoints
            .iter()
            .map(|row| (*row).clone())
            .collect::<Vec<_>>();
        let fingerprint = source_fingerprint(&owned);
        let Some(_) = cached else {
            if intranet {
                return Err(missing_in_cache(&relative));
            }
            return self
                .fetch_with_single_flight(request, &endpoints, None, policy)
                .await;
        };

        let entry = self
            .metadata
            .find(
                request.namespace,
                &request.repository_code,
                &request.cache_key(),
            )
            .await
            .filter(|row| row.state != ProxyCacheEntryState::Invalid.code());
        let now = Utc::now().timestamp_millis();

        if is_fresh(entry.as_ref(), &fingerprint, policy, now) {
            if let Some(row) = entry.as_ref() {
                self.metadata.touch_access(row).await;
            }
            return self.cached_result(request, policy, entry.as_ref()).await;
        }

        if endpoints.is_empty() || intranet {
            return self.cached_result(request, policy, entry.as_ref()).await;
        }

        let can_serve_stale = entry
            .as_ref()
            .is_none_or(|row| now <= row.expires_at + policy.stale_ttl_ms as i64);
        if can_serve_stale {
            self.metadata
                .mark_state(request, ProxyCacheEntryState::Stale)
                .await;
            if policy.stale_while_revalidate {
                self.start_revalidation(request, &endpoints, entry.as_ref(), policy);
                return self.cached_result(request, policy, entry.as_ref()).await;
            }
        } else {
            self.metadata
                .mark_state(request, ProxyCacheEntryState::Revalidating)
                .await;
        }

        self.fetch_with_single_flight(request, &endpoints, entry.as_ref(), policy)
            .await
    }

    /// 登记活跃缓存路径，供清理任务跳过正在写入的文件。
    fn mark_active(&self, request: &ProxyCacheRequest) -> ActiveCachePathGuard {
        self.active_paths.insert(&request.cache_key())
    }

    /// 拉取上游文本，超过上限直接报错。
    pub async fn fetch_text(
        &self,
        endpoints: &[EffectiveProxyEndpoint],
        upstream_path: &str,
        max_bytes: usize,
    ) -> Result<String, AppError> {
        let endpoints = usable_endpoints(endpoints);
        let Some(first) = endpoints.first() else {
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamMissing,
                "代理上游未配置",
            ));
        };
        let kind = ProxyEndpointKind::from_code(first.endpoint_kind)?;
        support::ensure_capability_allowed(&self.config, kind)?;
        let mut last_error: Option<AppError> = None;
        for endpoint in endpoints {
            let attempts = endpoint.retry_attempts();
            for attempt in 1..=attempts {
                let _permit = self.concurrency.acquire(endpoint).await?;
                match self.request_text(endpoint, upstream_path, max_bytes).await {
                    Ok(text) => return Ok(text),
                    Err(error) => {
                        let retryable = is_retryable(&error);
                        last_error = Some(error);
                        if !retryable {
                            return Err(last_error
                                .unwrap_or_else(|| AppError::new(ErrorCode::ProxyUpstreamError)));
                        }
                        sleep_before_retry(endpoint, attempt, attempts).await?;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            AppError::with_message(ErrorCode::ProxyUpstreamMissing, "代理上游未配置")
        }))
    }

    async fn request_text(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        upstream_path: &str,
        max_bytes: usize,
    ) -> Result<String, AppError> {
        let root = endpoint.root().ok_or_else(|| {
            AppError::with_message(ErrorCode::ProxyUpstreamMissing, "代理上游未配置")
        })?;
        let url = support::build_upstream_uri(root, upstream_path)?;
        let client = self.client(endpoint)?;
        let response = client.get(&url).send().await.map_err(upstream_io)?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status.as_u16()));
        }
        if let Some(length) = response.content_length()
            && length > max_bytes as u64
        {
            return Err(AppError::with_message(
                ErrorCode::ProxyTextTooLarge,
                format!("上游文本响应超过大小上限: {max_bytes}"),
            ));
        }
        // 流式累加：无 Content-Length 或上游谎报长度时也能在超限瞬间中止，
        // 并省去 Bytes::to_vec() 的整份复制。三个调用方都需要完整字符串（TOML/正则解析），
        // 故峰值内存仍为最终文本本身，但不再有额外副本。
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.try_next().await.map_err(upstream_io)? {
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AppError::with_message(
                    ErrorCode::ProxyTextTooLarge,
                    format!("上游文本响应超过大小上限: {max_bytes}"),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).map_err(|error| {
            AppError::with_message(
                ErrorCode::ProxyUpstreamInvalid,
                "上游文本响应不是合法 UTF-8",
            )
            .with_source(error)
        })
    }

    /// 提交一次有界后台重新验证；队列满时直接放弃并保留旧内容。
    fn start_revalidation(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) {
        let fetcher = self.clone();
        let task_request = request.clone();
        let endpoints = endpoints
            .iter()
            .map(|row| (*row).clone())
            .collect::<Vec<_>>();
        let owned_entry = entry.cloned();
        let admission = self.revalidation.submit(flight_key(request), async move {
            let borrowed = endpoints.iter().collect::<Vec<_>>();
            if let Err(error) = fetcher
                .revalidate(&task_request, &borrowed, owned_entry.as_ref(), policy)
                .await
            {
                tracing::warn!(error = %error, "后台重新验证代理缓存失败");
                fetcher
                    .metadata
                    .mark_state(&task_request, ProxyCacheEntryState::Stale)
                    .await;
            }
        });
        match admission {
            RevalidationAdmission::Rejected => {
                tracing::warn!(
                    namespace = request.namespace.label(),
                    path = %request.cache_path.display(),
                    "代理缓存后台重新验证队列已满，保留旧内容"
                );
            }
            RevalidationAdmission::Inflight => {
                tracing::debug!(
                    namespace = request.namespace.label(),
                    path = %request.cache_path.display(),
                    "代理缓存已有在飞重新验证任务，跳过重复提交"
                );
            }
            RevalidationAdmission::Accepted => {}
        }
    }

    async fn revalidate(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        self.fetch_with_single_flight(request, endpoints, entry, policy)
            .await
    }

    async fn fetch_with_single_flight(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        if endpoints.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamMissing,
                "代理上游未配置",
            ));
        }
        let key = flight_key(request);
        let flight = self.flight_lock(&key);
        let guard = flight.lock().await;
        let result = self
            .fetch_and_cache(request, endpoints, entry, policy)
            .await;
        drop(guard);
        // 请求完成后注销在飞键：否则每个不同 cache key 都会在 flights 中留下一把
        // 永不释放的 Mutex，长时间运行时构成无界累积（尤其 ProxyFetcher 改为复用时）。
        // 必须使用进入时的 key 而非重新计算，避免请求处理期间字段变化导致误删他人的锁。
        self.release_flight(&key, &flight);
        result
    }

    fn flight_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut flights = match self.flights.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        flights
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// 注销一个在飞键；仅当仍指向同一把锁时删除，避免误删后来者。
    fn release_flight(&self, key: &str, flight: &Arc<tokio::sync::Mutex<()>>) {
        let mut flights = match self.flights.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if flights
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, flight))
        {
            flights.remove(key);
        }
    }

    async fn fetch_and_cache(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        let fingerprint = source_fingerprint(
            endpoints
                .iter()
                .map(|row| (*row).clone())
                .collect::<Vec<_>>()
                .as_slice(),
        );
        let mut last_error: Option<AppError> = None;
        for endpoint in endpoints {
            let kind = ProxyEndpointKind::from_code(endpoint.endpoint_kind)?;
            support::ensure_capability_allowed(&self.config, kind)?;
            let attempts = endpoint.retry_attempts();
            for attempt in 1..=attempts {
                let _permit = self.concurrency.acquire(endpoint).await?;
                match self
                    .attempt(request, endpoint, entry, &fingerprint, policy)
                    .await
                {
                    Ok(result) => return Ok(result),
                    Err(error) => {
                        let retryable = is_retryable(&error);
                        last_error = Some(error);
                        if !retryable {
                            return Err(last_error
                                .unwrap_or_else(|| AppError::new(ErrorCode::ProxyUpstreamError)));
                        }
                        sleep_before_retry(endpoint, attempt, attempts).await?;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            AppError::with_message(ErrorCode::ProxyUpstreamMissing, "代理上游未配置")
        }))
    }

    async fn attempt(
        &self,
        request: &ProxyCacheRequest,
        endpoint: &EffectiveProxyEndpoint,
        entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
        fingerprint: &str,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        let root = endpoint.root().ok_or_else(|| {
            AppError::with_message(ErrorCode::ProxyUpstreamMissing, "代理上游未配置")
        })?;
        let upstream_path = upstream_path_of(request, root);
        let url = support::build_upstream_uri(root, &upstream_path)?;
        let client = self.client(endpoint)?;
        let mut builder = client.get(&url);
        if let Some(headers) = conditional_headers(entry, fingerprint) {
            builder = builder.headers(headers);
        }
        let response = builder.send().await.map_err(upstream_io)?;
        let status = response.status();
        if status.as_u16() == 304
            && let Some(entry) = entry
            && self
                .cached_file(&request.cache_relative_path())
                .await
                .is_some()
        {
            let stored = self.stored_from_disk(request, Some(entry)).await?;
            let upstream = upstream_metadata(&response, fingerprint, endpoint);
            self.metadata
                .record_validated(request, &stored, Some(&upstream), policy.ttl_ms)
                .await;
            return Ok(ProxyFetchResult {
                stored,
                fetched_from_upstream: false,
                domain_registration_required: !entry.domain_registered,
            });
        }
        if !status.is_success() {
            return Err(status_error(status.as_u16()));
        }
        let response_size = response.content_length();
        let expected_size = merge_expected_size(response_size, request.expected_size)?;
        let upstream = upstream_metadata(&response, fingerprint, endpoint);
        // 流式保存：上游响应体经 StreamReader + SyncIoBridge 直接交给存储层边读边落盘，
        // 不把整包读进内存再复制一份。大小/SHA-256 校验由 save_verified 在落盘时完成。
        //
        // 超时分成两层：连接空闲由客户端 `read_timeout` 兜住，整体时长由
        // `DeadlineReader` 在每次读操作时检查，超过上限即中断并让上层重试。
        let total_timeout = endpoint.download_total_timeout();
        let stream = response.bytes_stream().map_err(std::io::Error::other);
        let reader = StreamReader::new(stream);
        let mut bridge = SyncIoBridge::new(DeadlineReader::new(reader, total_timeout));
        let relative = request.cache_relative_path();
        let storage = self.storage.clone();
        let sha256 = request.expected_sha256.clone();
        let stored = tokio::task::spawn_blocking(move || {
            storage.save_verified(&relative, &mut bridge, expected_size, sha256.as_deref())
        })
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "代理缓存存储任务失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })?
        .map_err(|error| download_error(error, total_timeout))?;
        self.metadata
            .record_ready(request, &stored, Some(&upstream), policy.ttl_ms)
            .await;
        Ok(ProxyFetchResult {
            stored,
            fetched_from_upstream: true,
            domain_registration_required: true,
        })
    }

    /// 读取缓存条目，`Invalid` 状态按无元数据处理。
    async fn cache_entry(
        &self,
        request: &ProxyCacheRequest,
    ) -> Option<rsp_infra::entity::proxy_cache_entry::Model> {
        self.metadata
            .find(
                request.namespace,
                &request.repository_code,
                &request.cache_key(),
            )
            .await
            .filter(|row| row.state != ProxyCacheEntryState::Invalid.code())
    }

    async fn cached_result(
        &self,
        request: &ProxyCacheRequest,
        _policy: ProxyCachePolicy,
        known: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
    ) -> Result<ProxyFetchResult, AppError> {
        let stored = self.stored_from_disk(request, known).await?;
        let entry = match known {
            Some(row) => Some(row.clone()),
            None => {
                self.metadata
                    .find(
                        request.namespace,
                        &request.repository_code,
                        &request.cache_key(),
                    )
                    .await
            }
        };
        let domain_registration_required = entry.is_none_or(|row| !row.domain_registered);
        Ok(ProxyFetchResult {
            stored,
            fetched_from_upstream: false,
            domain_registration_required,
        })
    }

    /// 从磁盘恢复缓存对象。
    ///
    /// 命中时优先复用 `proxy_cache_entry` 里已经登记的摘要：只要文件大小一致且修改时间
    /// 没有晚于条目记录，就说明落盘后没人重写过它，无需再把整个文件读一遍重算 SHA-256。
    /// 这一条在热缓存路径上省掉的正是「每次读取都整读一遍」的开销，2 GiB 的包约 1.3 秒。
    /// 判定不成立时回退到重算路径，行为与改造前一致。
    async fn stored_from_disk(
        &self,
        request: &ProxyCacheRequest,
        known: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
    ) -> Result<StoredObject, AppError> {
        let relative = request.cache_relative_path();
        let storage = self.storage.clone();
        let known = known.cloned();
        tokio::task::spawn_blocking(move || {
            let absolute = storage.resolve(&relative)?;
            let relative = relative.clone();
            let metadata = std::fs::metadata(&absolute).map_err(|error| {
                AppError::with_message(ErrorCode::ProxyCacheMissingIntranet, "代理缓存文件不存在")
                    .with_source(error)
            })?;
            if let Some(entry) = known.as_ref()
                && let Some(stored) = super::cache::reusable_stored(
                    entry,
                    &relative,
                    metadata.len(),
                    modified_millis(&metadata),
                )
            {
                return Ok(stored);
            }
            let sha256 = sha256_file(&absolute)?;
            StoredObject::new(relative, metadata.len(), sha256)
        })
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "代理缓存读取任务失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })?
    }

    async fn cached_file(&self, relative: &Path) -> Option<std::path::PathBuf> {
        let Ok(absolute) = self.storage.resolve(relative) else {
            return None;
        };
        match tokio::fs::metadata(&absolute).await {
            Ok(metadata) if metadata.is_file() => Some(absolute),
            _ => None,
        }
    }

    async fn is_intranet(&self) -> bool {
        let service = EnvironmentService::with_database(self.config.clone(), self.db.clone());
        let view = service.current_environment().await;
        view.offline_lock || view.environment == 1
    }

    /// 取端点对应的 HTTP 客户端，相同连接参数复用同一实例。
    ///
    /// 超时语义在这里拆成两段：`read_timeout` 由 reqwest 按「单次读操作」计时，负责
    /// 掐断长时间没有字节到达的连接；总时长上限由 [`DeadlineReader`] 在响应体落盘循环
    /// 里检查。不能沿用 `ClientBuilder::timeout`——它计时覆盖整个请求（含响应体），
    /// 用它当「响应超时」会让大文件下载在传输中途被直接掐断。
    fn client(&self, endpoint: &EffectiveProxyEndpoint) -> Result<reqwest::Client, AppError> {
        let identity = EndpointIdentity::of(endpoint);
        if let Some(client) = self.cached_client(&identity) {
            return Ok(client);
        }
        let built = self.build_client(endpoint)?;
        let mut clients = self.lock_clients();
        Ok(clients.entry(identity).or_insert(built).clone())
    }

    fn cached_client(&self, identity: &EndpointIdentity) -> Option<reqwest::Client> {
        self.lock_clients().get(identity).cloned()
    }

    fn lock_clients(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<EndpointIdentity, reqwest::Client>> {
        match self.clients.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn build_client(&self, endpoint: &EffectiveProxyEndpoint) -> Result<reqwest::Client, AppError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(endpoint.connect_timeout() as u64))
            .read_timeout(Duration::from_millis(
                endpoint.download_idle_timeout() as u64
            ))
            .redirect(reqwest::redirect::Policy::limited(
                endpoint.max_redirects() as usize
            ))
            .danger_accept_invalid_certs(!endpoint.tls_verify.unwrap_or(true));
        if let Some(agent) = endpoint.user_agent.as_deref()
            && !agent.trim().is_empty()
        {
            builder = builder.user_agent(agent.trim());
        }
        if let Some(proxy_url) = endpoint.http_proxy_url.as_deref()
            && !proxy_url.trim().is_empty()
        {
            let proxy = reqwest::Proxy::all(proxy_url.trim()).map_err(|error| {
                AppError::with_message(ErrorCode::ProxyUpstreamInvalid, "HTTP 代理地址不合法")
                    .with_source(error)
            })?;
            builder = builder.proxy(proxy);
        }
        builder.build().map_err(|error| {
            tracing::error!(error = %error, "构建代理上游 HTTP 客户端失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })
    }
}

/// 上游相对路径：优先使用显式覆盖值，其次 Cargo crate 下载模板，其余按原样拼接。
fn upstream_path_of(request: &ProxyCacheRequest, root: &str) -> String {
    if let Some(path) = request.upstream_path.as_deref() {
        return path.to_owned();
    }
    if request.namespace == ProxyCacheNamespace::CargoCrate {
        let mut parts = request.cache_path.components();
        let crate_name = parts
            .next()
            .map(|value| value.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = request
            .cache_path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let version = file
            .strip_prefix(&format!("{crate_name}-"))
            .and_then(|rest| rest.strip_suffix(".crate"))
            .unwrap_or_default()
            .to_owned();
        if !crate_name.is_empty() && !version.is_empty() {
            return support::cargo_crate_download_path(root, &crate_name, &version);
        }
    }
    request
        .cache_path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// 上游连接标识：决定 reqwest 客户端能否复用。
///
/// 只包含影响连接行为的字段。上游根地址与路径不参与——同一客户端可以访问任意 URL，
/// 而把根地址算进来会让「同一代理下换上游地址」白白多建一个连接池。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EndpointIdentity {
    endpoint_kind: i32,
    connect_timeout_ms: i32,
    read_timeout_ms: i32,
    max_redirects: i32,
    tls_verify: bool,
    user_agent: Option<String>,
    http_proxy_url: Option<String>,
}

impl EndpointIdentity {
    fn of(endpoint: &EffectiveProxyEndpoint) -> Self {
        let text = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Self {
            endpoint_kind: endpoint.endpoint_kind,
            connect_timeout_ms: endpoint.connect_timeout(),
            read_timeout_ms: endpoint.download_idle_timeout(),
            max_redirects: endpoint.max_redirects(),
            tls_verify: endpoint.tls_verify.unwrap_or(true),
            user_agent: text(endpoint.user_agent.as_deref()),
            http_proxy_url: text(endpoint.http_proxy_url.as_deref()),
        }
    }
}

/// 带整体时限的读取器：每次读之前检查是否已超过下载总时长上限。
///
/// 运行在存储层的阻塞线程里（经 SyncIoBridge），因此用 `Instant` 而非 tokio 定时器；
/// 超时通过 `TimedOut` 错误上抛，由调用方翻译成可重试的上游错误。
struct DeadlineReader<R> {
    inner: R,
    started: std::time::Instant,
    limit: Option<Duration>,
}

impl<R> DeadlineReader<R> {
    fn new(inner: R, total_timeout_ms: Option<i32>) -> Self {
        Self {
            inner,
            started: std::time::Instant::now(),
            limit: total_timeout_ms
                .filter(|value| *value > 0)
                .map(|value| Duration::from_millis(value as u64)),
        }
    }

    fn expired(&self) -> Option<std::io::Error> {
        let limit = self.limit?;
        let elapsed = self.started.elapsed();
        (elapsed >= limit).then(|| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("下载超过总时长上限: {} 毫秒", limit.as_millis()),
            )
        })
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for DeadlineReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(error) = self.expired() {
            return Poll::Ready(Err(error));
        }
        Pin::new(&mut self.inner).poll_read(cx, buffer)
    }
}

/// 把落盘阶段的读取错误翻译成对外错误码。
///
/// 超时是上游慢而不是本地故障，必须可重试；其余读取错误保持原来的内部错误语义。
fn download_error(error: AppError, total_timeout: Option<i32>) -> AppError {
    if is_timeout(&error) {
        return AppError::with_message(
            ErrorCode::ProxyUpstreamError,
            format!(
                "下载上游文件超时: {}",
                total_timeout
                    .filter(|value| *value > 0)
                    .map(|value| format!("{value} 毫秒"))
                    .unwrap_or_else(|| "未知上限".to_owned())
            ),
        )
        .with_source(error);
    }
    error
}

/// 错误链上是否出现了超时类 IO 错误。
fn is_timeout(error: &AppError) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(source) = current {
        if let Some(io) = source.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::TimedOut
        {
            return true;
        }
        current = source.source();
    }
    false
}

fn flight_key(request: &ProxyCacheRequest) -> String {
    format!(
        "{}|{}|{}",
        request.namespace.code(),
        request.repository_code,
        request.cache_key()
    )
}

fn conditional_headers(
    entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
    fingerprint: &str,
) -> Option<reqwest::header::HeaderMap> {
    let entry = entry?;
    if entry.source_fingerprint.as_deref() != Some(fingerprint) {
        return None;
    }
    let mut headers = reqwest::header::HeaderMap::new();
    let mut any = false;
    if let Some(etag) = entry.upstream_etag.as_deref()
        && !etag.trim().is_empty()
        && let Ok(value) = reqwest::header::HeaderValue::from_str(etag.trim())
    {
        headers.insert(reqwest::header::IF_NONE_MATCH, value);
        any = true;
    }
    if let Some(modified) = entry.upstream_last_modified.as_deref()
        && !modified.trim().is_empty()
        && let Ok(value) = reqwest::header::HeaderValue::from_str(modified.trim())
    {
        headers.insert(reqwest::header::IF_MODIFIED_SINCE, value);
        any = true;
    }
    any.then_some(headers)
}

fn upstream_metadata(
    response: &reqwest::Response,
    fingerprint: &str,
    endpoint: &EffectiveProxyEndpoint,
) -> UpstreamMetadata {
    let header = |name: reqwest::header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_owned())
    };
    UpstreamMetadata {
        etag: header(reqwest::header::ETAG),
        last_modified: header(reqwest::header::LAST_MODIFIED),
        source_fingerprint: Some(fingerprint.to_owned()),
        proxy_repository_id: endpoint.proxy_repository_id,
        proxy_code: endpoint.proxy_code.clone(),
        upstream_root: endpoint.root().map(|value| value.to_owned()),
    }
}

fn is_fresh(
    entry: Option<&rsp_infra::entity::proxy_cache_entry::Model>,
    fingerprint: &str,
    policy: ProxyCachePolicy,
    now: i64,
) -> bool {
    let Some(entry) = entry else {
        return false;
    };
    entry.verified
        && entry.state == ProxyCacheEntryState::Ready.code()
        && entry.expires_at > now
        && (!policy.source_bound || entry.source_fingerprint.as_deref() == Some(fingerprint))
}

fn merge_expected_size(
    response_size: Option<u64>,
    expected_size: Option<u64>,
) -> Result<Option<u64>, AppError> {
    if let (Some(response), Some(expected)) = (response_size, expected_size)
        && response != expected
    {
        return Err(AppError::with_message(
            ErrorCode::StorageSizeMismatch,
            "上游 Content-Length 与 manifest 期望大小不一致",
        ));
    }
    Ok(response_size.or(expected_size))
}

fn status_error(status: u16) -> AppError {
    if status == 404 {
        return AppError::with_message(ErrorCode::ProxyUpstreamNotFound, "上游文件不存在");
    }
    AppError::with_message(
        ErrorCode::ProxyUpstreamError,
        format!("上游拉取失败，状态码: {status}"),
    )
}

fn upstream_io(error: reqwest::Error) -> AppError {
    AppError::with_message(ErrorCode::ProxyUpstreamError, "代理上游请求失败").with_source(error)
}

fn missing_in_cache(relative: &Path) -> AppError {
    AppError::with_message(
        ErrorCode::ProxyCacheMissingIntranet,
        format!(
            "内网环境缺少缓存文件，请导入离线包: {}",
            super::endpoint::to_slash(relative)
        ),
    )
}

fn is_retryable(error: &AppError) -> bool {
    match error.code() {
        ErrorCode::ProxyUpstreamError => error
            .message()
            .rsplit_once(": ")
            .and_then(|(_, status)| status.trim().parse::<u16>().ok())
            .is_some_and(|status| status == 408 || status == 429 || status >= 500),
        ErrorCode::ProxyUpstreamNotFound | ErrorCode::ProxyUpstreamInvalid => false,
        _ => true,
    }
}

async fn sleep_before_retry(
    endpoint: &EffectiveProxyEndpoint,
    attempt: i32,
    attempts: i32,
) -> Result<(), AppError> {
    if attempt >= attempts {
        return Ok(());
    }
    let backoff = endpoint.retry_backoff();
    if backoff <= 0 {
        return Ok(());
    }
    tokio::time::sleep(Duration::from_millis(backoff as u64)).await;
    Ok(())
}

/// 取文件修改时间（毫秒），取不到时返回 0，让复用判定必然失败。
fn modified_millis(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

fn sha256_file(path: &Path) -> Result<String, AppError> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(|error| {
        tracing::error!(path = %path.display(), error = %error, "打开待校验文件失败");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            tracing::error!(path = %path.display(), error = %error, "读取待校验文件失败");
            AppError::new(ErrorCode::InternalError).with_source(error)
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_size_mismatch_is_rejected() {
        let error = merge_expected_size(Some(10), Some(20)).expect_err("must reject");
        assert_eq!(error.code(), ErrorCode::StorageSizeMismatch);
        assert_eq!(merge_expected_size(Some(10), None).unwrap(), Some(10));
        assert_eq!(merge_expected_size(None, Some(20)).unwrap(), Some(20));
    }

    #[test]
    fn status_mapping_distinguishes_not_found() {
        assert_eq!(status_error(404).code(), ErrorCode::ProxyUpstreamNotFound);
        assert_eq!(status_error(500).code(), ErrorCode::ProxyUpstreamError);
    }

    #[test]
    fn retryable_statuses_are_detected() {
        assert!(is_retryable(&status_error(503)));
        assert!(is_retryable(&status_error(429)));
        assert!(!is_retryable(&status_error(400)));
        assert!(!is_retryable(&status_error(404)));
    }

    #[test]
    fn flights_are_released_after_use() {
        let flights = Arc::new(Mutex::new(HashMap::new()));
        let shared: Arc<tokio::sync::Mutex<()>> = Arc::new(tokio::sync::Mutex::new(()));
        {
            let mut map = flights.lock().expect("flights lock poisoned");
            map.insert("key-a".to_owned(), Arc::clone(&shared));
            map.insert("key-b".to_owned(), Arc::new(tokio::sync::Mutex::new(())));
        }
        type FlightMap = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;
        fn release_flight(flights: &FlightMap, key: &str, flight: &Arc<tokio::sync::Mutex<()>>) {
            let mut map = flights.lock().expect("flights lock poisoned");
            if let Some(stored) = map.get(key)
                && Arc::ptr_eq(stored, flight)
            {
                map.remove(key);
            }
        }
        release_flight(&flights, "key-a", &shared);
        assert!(
            !flights
                .lock()
                .expect("flights lock poisoned")
                .contains_key("key-a")
        );
        // 不同锁不得误删：key-b 指向的是另一把锁。
        release_flight(&flights, "key-b", &shared);
        assert!(
            flights
                .lock()
                .expect("flights lock poisoned")
                .contains_key("key-b")
        );
    }
}
