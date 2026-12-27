//! 代理回源流程：文本请求、后台重新验证、单飞回源与落盘。

use std::time::{Duration, Instant};

use cratestack_common::{AppError, ErrorCode};
use futures_util::TryStreamExt;

use super::super::concurrency::endpoint_key;
use super::super::endpoint::{
    EffectiveProxyEndpoint, ProxyCacheEntryState, ProxyCachePolicy, ProxyCacheRequest,
    source_fingerprint,
};
use super::super::model::ProxyEndpointKind;
use super::super::revalidation::RevalidationAdmission;
use super::super::support;
use super::super::throughput::is_slow_source_error;
use super::flight::{FlightError, FlightJoin, FlightOutcome, flight_key};
use super::persist::save_response_body;
use super::response::{
    conditional_headers, merge_expected_size, status_error, upstream_io, upstream_metadata,
    upstream_path_of,
};
use super::{ProxyFetchResult, ProxyFetcher, elapsed_millis_u64};

impl ProxyFetcher {
    pub(super) async fn request_text(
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
    pub(super) fn start_revalidation(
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
        let admission = self
            .runtime
            .revalidation_queue()
            .submit(flight_key(request), async move {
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

    pub(super) async fn fetch_with_single_flight(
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
        let flights = self.runtime.flights();
        loop {
            match flights.join(&key) {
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
                let _permit = self.runtime.limiter().acquire(endpoint).await?;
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
}
