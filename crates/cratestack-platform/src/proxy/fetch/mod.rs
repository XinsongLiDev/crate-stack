//! 代理回源拉取：把上游内容落到本地缓存并维护元数据。
//!
//! + `ProxyFetchSupport`。差异：
//! - 没有边下边回传的 tee 通道，代理下载一律先完整落盘再返回文件响应；
//! - 后台重新验证由 `ProxyRevalidationQueue` 有界执行器承载，队列满时保留旧内容。

mod client;
mod flight;
mod persist;
mod response;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::Config;
use cratestack_infra::storage::{LocalStorage, StoredObject};
use futures_util::TryStreamExt;
use sea_orm::DatabaseConnection;

use crate::environment::EnvironmentService;

use super::cache::ProxyCacheMetadataService;
use super::concurrency::{
    ActiveCachePathGuard, ActiveCachePaths, ProxyDownloadConcurrencyLimiter, endpoint_key,
};
use super::endpoint::{
    EffectiveProxyEndpoint, ProxyCacheEntryState, ProxyCachePolicy, ProxyCacheRequest,
    source_fingerprint, usable_endpoints,
};
use super::health::ProxyHealthRegistry;
use super::model::ProxyEndpointKind;
use super::revalidation::{ProxyRevalidationQueue, RevalidationAdmission};
use super::runtime;
use super::support;
use super::throughput::is_slow_source_error;
use flight::{FlightError, FlightJoin, FlightOutcome, FlightRegistry, flight_key};
use persist::{modified_millis, save_response_body, sha256_file};
use response::{
    conditional_headers, is_fresh, merge_expected_size, missing_in_cache, status_error,
    upstream_io, upstream_metadata, upstream_path_of,
};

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
    flights: Arc<FlightRegistry>,
    concurrency: Arc<ProxyDownloadConcurrencyLimiter>,
    active_paths: Arc<ActiveCachePaths>,
    revalidation: Arc<ProxyRevalidationQueue>,
    health: Arc<ProxyHealthRegistry>,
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
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            config,
            storage,
            metadata,
            flights: Arc::new(FlightRegistry::default()),
            concurrency,
            active_paths: runtime::active_paths(),
            revalidation,
            health,
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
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
        let now = cratestack_common::time::now().timestamp_millis();

        if is_fresh(entry.as_ref(), &fingerprint, policy, now) {
            if let Some(row) = entry.as_ref() {
                self.metadata.touch_access(row).await;
            }
            return self.cached_result(request, policy, entry.as_ref()).await;
        }

        if endpoints.is_empty() || intranet {
            return self.cached_result(request, policy, entry.as_ref()).await;
        }

        let can_serve_stale = entry.as_ref().is_none_or(|row| {
            let stale_ttl = i64::try_from(policy.stale_ttl_ms).unwrap_or(i64::MAX);
            now <= row.expires_at.saturating_add(stale_ttl)
        });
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
                ErrorCode::CargoRepositoryZipMissingEntry,
                "代理上游未配置",
            ));
        };
        let kind = ProxyEndpointKind::from_code(first.endpoint_kind)?;
        support::ensure_capability_allowed(&self.config, kind)?;
        let mut owned = endpoints
            .iter()
            .map(|row| (*row).clone())
            .collect::<Vec<_>>();
        self.health.sort_endpoints(&mut owned);
        let mut last_error: Option<AppError> = None;
        let mut attempted = false;
        let mut skipped_not_found = false;
        let mut skipped_by_health = false;
        // 轮次制：每轮每个端点最多请求一次，失败立即换源；全部端点都失败后才进入下一轮。
        // 同一端点最多尝试 retry_attempts() 次（retry_count=1 即 2 轮），404 端点不再重试。
        let max_rounds = owned
            .iter()
            .map(|endpoint| endpoint.retry_attempts())
            .max()
            .unwrap_or(1)
            .max(1);
        let mut not_found_keys: Vec<String> = Vec::new();
        for round in 1..=max_rounds {
            let mut round_attempted = false;
            for endpoint in &owned {
                if round > endpoint.retry_attempts() {
                    continue;
                }
                let key = endpoint_key(endpoint);
                if not_found_keys.iter().any(|item| item == &key) {
                    continue;
                }
                if self.health.is_not_found(&key, upstream_path) {
                    skipped_not_found = true;
                    continue;
                }
                let Some(_admission) = self.health.admit(&key) else {
                    skipped_by_health = true;
                    continue;
                };
                attempted = true;
                round_attempted = true;
                let _permit = self.concurrency.acquire(endpoint).await?;
                let started = Instant::now();
                match self.request_text(endpoint, upstream_path, max_bytes).await {
                    Ok(text) => {
                        let elapsed = started.elapsed();
                        let bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
                        self.health.record_success_metrics(&key, elapsed, bytes);
                        self.health.clear_not_found(&key, upstream_path);
                        tracing::debug!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = elapsed_millis_u64(elapsed),
                            bytes,
                            "代理文本回源成功"
                        );
                        return Ok(text);
                    }
                    Err(error) => {
                        let elapsed = started.elapsed();
                        let slow_source = is_slow_source_error(&error);
                        self.health.record_failure_with_slow_source(
                            &key,
                            error.code(),
                            slow_source,
                        );
                        let not_found = error.code() == ErrorCode::ArtifactFileNotFound;
                        if not_found {
                            // 资源在该端点不存在，重复请求同一路径只会得到同样的 404；
                            // 记录短时负缓存并直接切换到下一个端点，仍不把 404 计入熔断。
                            self.health.record_not_found(&key, upstream_path);
                            not_found_keys.push(key.clone());
                        }
                        tracing::warn!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = elapsed_millis_u64(elapsed),
                            code = error.code().as_code(),
                            slow_source,
                            "代理文本回源失败，切换下一个端点"
                        );
                        last_error = Some(error);
                    }
                }
            }
            if !round_attempted {
                break;
            }
            if round < max_rounds {
                let backoff = owned
                    .iter()
                    .filter(|endpoint| {
                        endpoint.retry_attempts() > round
                            && !not_found_keys
                                .iter()
                                .any(|key| key == &endpoint_key(endpoint))
                    })
                    .map(|endpoint| endpoint.retry_backoff().max(0))
                    .min()
                    .unwrap_or(0);
                if backoff > 0 {
                    let backoff_ms = u64::try_from(backoff).unwrap_or(0);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
        if !attempted && last_error.is_none() {
            if skipped_not_found && !skipped_by_health {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "所有代理端点均缓存该路径不存在",
                ));
            }
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamError,
                "所有代理端点均处于熔断状态",
            ));
        }
        Err(last_error.unwrap_or_else(|| {
            AppError::with_message(ErrorCode::CargoRepositoryZipMissingEntry, "代理上游未配置")
        }))
    }

    async fn request_text(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        upstream_path: &str,
        max_bytes: usize,
    ) -> Result<String, AppError> {
        let root = endpoint.root().ok_or_else(|| {
            AppError::with_message(ErrorCode::CargoRepositoryZipMissingEntry, "代理上游未配置")
        })?;
        let url = support::build_upstream_uri(root, upstream_path)?;
        let client = self.client(endpoint)?;
        let response = client.get(&url).send().await.map_err(upstream_io)?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status.as_u16()));
        }
        let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
        if let Some(length) = response.content_length()
            && length > max_bytes_u64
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
        entry: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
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
        entry: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        self.fetch_with_single_flight(request, endpoints, entry, policy)
            .await
    }

    async fn fetch_with_single_flight(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        if endpoints.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "代理上游未配置",
            ));
        }
        // 单飞只合并「正在进行的回源」本身，不把网络与落盘串行化：
        // 登记/查表在 std::sync::Mutex 的短临界区内完成，回源全程在锁外进行。
        // 同 key 的后来者等待领头者发布的最终结果（成功或失败），而不是等待一把
        // 覆盖整段 IO 的互斥锁。
        let key = flight_key(request);
        loop {
            match self.flights.join(&key) {
                FlightJoin::Leader(leader) => {
                    let result = self
                        .fetch_and_cache(request, endpoints, entry, policy)
                        .await;
                    // 发布结果后注销登记：等待者拿到同一份结果，后来者不会重复回源。
                    leader.finish(&result);
                    return result;
                }
                FlightJoin::Waiter(waiter) => match waiter.wait().await {
                    FlightOutcome::Done(result) => {
                        return result.map_err(FlightError::into_error);
                    }
                    // 领头者被取消（或 panic 触发 Drop 守卫）时登记已清理并广播
                    // Abandoned，等待者重新加入并自己成为领头者，避免永久悬挂。
                    FlightOutcome::Abandoned => continue,
                },
            }
        }
    }

    async fn fetch_and_cache(
        &self,
        request: &ProxyCacheRequest,
        endpoints: &[&EffectiveProxyEndpoint],
        entry: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        let fingerprint = source_fingerprint(
            endpoints
                .iter()
                .map(|row| (*row).clone())
                .collect::<Vec<_>>()
                .as_slice(),
        );
        let mut owned = endpoints
            .iter()
            .map(|row| (*row).clone())
            .collect::<Vec<_>>();
        self.health.sort_endpoints(&mut owned);
        let mut last_error: Option<AppError> = None;
        let mut attempted = false;
        let mut skipped_not_found = false;
        let mut skipped_by_health = false;
        // 轮次制：每轮每个端点最多请求一次，失败立即换源；全部端点都失败后才进入下一轮。
        // 同一端点最多尝试 retry_attempts() 次（retry_count=1 即 2 轮），404 端点不再重试。
        let max_rounds = owned
            .iter()
            .map(|endpoint| endpoint.retry_attempts())
            .max()
            .unwrap_or(1)
            .max(1);
        let mut not_found_keys: Vec<String> = Vec::new();
        for round in 1..=max_rounds {
            let mut round_attempted = false;
            for endpoint in &owned {
                if round > endpoint.retry_attempts() {
                    continue;
                }
                let key = endpoint_key(endpoint);
                if not_found_keys.iter().any(|item| item == &key) {
                    continue;
                }
                let kind = ProxyEndpointKind::from_code(endpoint.endpoint_kind)?;
                support::ensure_capability_allowed(&self.config, kind)?;
                let upstream_path = endpoint.root().map(|root| upstream_path_of(request, root));
                if let Some(path) = upstream_path.as_deref()
                    && self.health.is_not_found(&key, path)
                {
                    skipped_not_found = true;
                    continue;
                }
                let Some(_admission) = self.health.admit(&key) else {
                    skipped_by_health = true;
                    continue;
                };
                attempted = true;
                round_attempted = true;
                let _permit = self.concurrency.acquire(endpoint).await?;
                let started = Instant::now();
                match self
                    .attempt(request, endpoint, entry, &fingerprint, policy)
                    .await
                {
                    Ok(result) => {
                        let elapsed = started.elapsed();
                        let bytes = result.stored.size;
                        self.health.record_success_metrics(&key, elapsed, bytes);
                        if let Some(path) = upstream_path.as_deref() {
                            self.health.clear_not_found(&key, path);
                        }
                        tracing::debug!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = elapsed_millis_u64(elapsed),
                            bytes,
                            "代理缓存回源成功"
                        );
                        return Ok(result);
                    }
                    Err(error) => {
                        let elapsed = started.elapsed();
                        let slow_source = is_slow_source_error(&error);
                        self.health.record_failure_with_slow_source(
                            &key,
                            error.code(),
                            slow_source,
                        );
                        let not_found = error.code() == ErrorCode::ArtifactFileNotFound;
                        if not_found {
                            // 资源在该端点不存在，记录短时负缓存后直接切换到下一个端点，
                            // 仍不把 404 计入熔断。
                            if let Some(path) = upstream_path.as_deref() {
                                self.health.record_not_found(&key, path);
                            }
                            not_found_keys.push(key.clone());
                        }
                        tracing::warn!(
                            proxy = ?endpoint.proxy_code,
                            round,
                            elapsed_ms = elapsed_millis_u64(elapsed),
                            code = error.code().as_code(),
                            slow_source,
                            "代理缓存回源失败，切换下一个端点"
                        );
                        last_error = Some(error);
                    }
                }
            }
            if !round_attempted {
                break;
            }
            if round < max_rounds {
                let backoff = owned
                    .iter()
                    .filter(|endpoint| {
                        endpoint.retry_attempts() > round
                            && !not_found_keys
                                .iter()
                                .any(|key| key == &endpoint_key(endpoint))
                    })
                    .map(|endpoint| endpoint.retry_backoff().max(0))
                    .min()
                    .unwrap_or(0);
                if backoff > 0 {
                    let backoff_ms = u64::try_from(backoff).unwrap_or(0);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }
        if !attempted && last_error.is_none() {
            if skipped_not_found && !skipped_by_health {
                return Err(AppError::with_message(
                    ErrorCode::ArtifactFileNotFound,
                    "所有代理端点均缓存该路径不存在",
                ));
            }
            return Err(AppError::with_message(
                ErrorCode::ProxyUpstreamError,
                "所有代理端点均处于熔断状态",
            ));
        }
        Err(last_error.unwrap_or_else(|| {
            AppError::with_message(ErrorCode::CargoRepositoryZipMissingEntry, "代理上游未配置")
        }))
    }

    async fn attempt(
        &self,
        request: &ProxyCacheRequest,
        endpoint: &EffectiveProxyEndpoint,
        entry: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
        fingerprint: &str,
        policy: ProxyCachePolicy,
    ) -> Result<ProxyFetchResult, AppError> {
        let root = endpoint.root().ok_or_else(|| {
            AppError::with_message(ErrorCode::CargoRepositoryZipMissingEntry, "代理上游未配置")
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
        let relative = request.cache_relative_path();
        let stored = save_response_body(
            response,
            &relative,
            expected_size,
            request.expected_sha256.as_deref(),
            total_timeout,
            self.health.slow_source_policy(),
            self.storage.clone(),
        )
        .await?;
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
    ) -> Option<cratestack_infra::entity::proxy_cache_entry::Model> {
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
        known: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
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
        known: Option<&cratestack_infra::entity::proxy_cache_entry::Model>,
    ) -> Result<StoredObject, AppError> {
        let relative = request.cache_relative_path();
        let storage = self.storage.clone();
        let known = known.cloned();
        tokio::task::spawn_blocking(move || {
            let absolute = storage.resolve(&relative)?;
            let relative = relative.clone();
            let metadata = std::fs::metadata(&absolute).map_err(|error| {
                AppError::with_message(ErrorCode::ArtifactFileNotFound, "代理缓存文件不存在")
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
}

fn elapsed_millis_u64(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}
