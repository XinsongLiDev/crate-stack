//! 上游请求与响应判定的纯函数：路径映射、条件请求头、元数据、新鲜度与重试分类。

use std::path::Path;
use std::time::Duration;

use rsp_common::{AppError, ErrorCode};

use super::super::cache::UpstreamMetadata;
use super::super::endpoint::{
    EffectiveProxyEndpoint, ProxyCacheEntryState, ProxyCacheNamespace, ProxyCachePolicy,
    ProxyCacheRequest,
};
use super::super::support;

/// 上游相对路径：优先使用显式覆盖值，其次 Cargo crate 下载模板，其余按原样拼接。
pub(super) fn upstream_path_of(request: &ProxyCacheRequest, root: &str) -> String {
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

pub(super) fn conditional_headers(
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

pub(super) fn upstream_metadata(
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

pub(super) fn is_fresh(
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

pub(super) fn merge_expected_size(
    response_size: Option<u64>,
    expected_size: Option<u64>,
) -> Result<Option<u64>, AppError> {
    if let (Some(response), Some(expected)) = (response_size, expected_size)
        && response != expected
    {
        return Err(AppError::with_message(
            ErrorCode::ProxyUpstreamInvalid,
            "上游 Content-Length 与 manifest 期望大小不一致",
        ));
    }
    Ok(response_size.or(expected_size))
}

pub(super) fn status_error(status: u16) -> AppError {
    if status == 404 {
        return AppError::with_message(ErrorCode::ArtifactFileNotFound, "上游文件不存在");
    }
    AppError::with_message(
        ErrorCode::ProxyUpstreamError,
        format!("上游拉取失败，状态码: {status}"),
    )
}

pub(super) fn upstream_io(error: reqwest::Error) -> AppError {
    AppError::with_message(ErrorCode::ProxyUpstreamError, "代理上游请求失败").with_source(error)
}

pub(super) fn missing_in_cache(relative: &Path) -> AppError {
    AppError::with_message(
        ErrorCode::ArtifactFileNotFound,
        format!(
            "内网环境缺少缓存文件，请导入离线包: {}",
            super::super::endpoint::to_slash(relative)
        ),
    )
}

pub(super) fn is_retryable(error: &AppError) -> bool {
    match error.code() {
        ErrorCode::ProxyUpstreamError => error
            .message()
            .rsplit_once(": ")
            .and_then(|(_, status)| status.trim().parse::<u16>().ok())
            .is_some_and(|status| status == 408 || status == 429 || status >= 500),
        ErrorCode::ArtifactFileNotFound | ErrorCode::ProxyUpstreamInvalid => false,
        _ => true,
    }
}

pub(super) async fn sleep_before_retry(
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
