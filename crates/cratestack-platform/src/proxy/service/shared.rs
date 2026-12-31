//! 代理服务共用的辅助：名称与空白规整、默认项判定、错误映射与探测参数。

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::proxy_repository;
use sea_orm::{DbErr, TransactionError};

use super::super::model::{ProxyEndpointKind, ProxyEndpointTestView, ProxyProtocolSet};
use super::super::probe::ProbeOutcome;
use super::super::support;
use super::{DEFAULT_CARGO_PROXY_CODE, DEFAULT_RUSTUP_PROXY_CODE};

/// Cargo crates 端点探测用的 crate 名。
pub(super) const PROBE_CRATE_NAME: &str = "cfg-if";
/// Cargo crates 端点探测用的 crate 版本。
pub(super) const PROBE_CRATE_VERSION: &str = "1.0.0";

/// 构造带上下文的测试结果行。
pub(super) fn context_row(
    kind: ProxyEndpointKind,
    proxy: Option<&proxy_repository::Model>,
    repository: Option<&cratestack_infra::entity::repository::Model>,
    binding: Option<&cratestack_infra::entity::repository_proxy_binding::Model>,
) -> ProxyEndpointTestView {
    ProxyEndpointTestView {
        endpoint_type: Some(kind.code()),
        name: kind.label().to_owned(),
        upstream_root: None,
        probe_path: None,
        probe_url: None,
        success: false,
        status_code: None,
        elapsed_millis: 0,
        message: String::new(),
        repository_id: repository.map(|row| row.id),
        repository_code: repository.map(|row| row.code.clone()),
        repository_name: repository.map(|row| row.name.clone()),
        proxy_repository_id: proxy
            .map(|row| row.id)
            .or(binding.map(|row| row.proxy_repository_id)),
        proxy_repository_code: proxy.map(|row| row.code.clone()),
        proxy_repository_name: proxy.map(|row| row.name.clone()),
        binding_id: binding.map(|row| row.id),
        priority: binding.map(|row| row.priority),
        binding_enabled: binding.map(|row| row.enabled),
        proxy_repository_enabled: proxy.map(|row| row.enabled),
    }
}

/// 把探测结果写入测试行。
pub(super) fn apply_outcome(row: &mut ProxyEndpointTestView, outcome: ProbeOutcome) {
    row.probe_url = outcome.probe_url;
    row.success = outcome.success;
    row.status_code = outcome.status_code;
    row.elapsed_millis = outcome.elapsed_millis;
    row.message = outcome.message;
}

/// 端点探测的相对路径。
pub(super) fn probe_relative_path(root: &str, kind: ProxyEndpointKind) -> String {
    match kind {
        ProxyEndpointKind::CargoCrates => {
            support::cargo_crate_download_path(root, PROBE_CRATE_NAME, PROBE_CRATE_VERSION)
        }
        ProxyEndpointKind::RustupDist => support::rustup_dist_path(root, kind.probe_path()),
        _ => kind.probe_path().to_owned(),
    }
}

/// 探测超时：响应超时与读取超时取较小值。
pub(super) fn probe_timeout_ms(proxy: &proxy_repository::Model) -> i32 {
    let response = proxy
        .response_timeout_ms
        .filter(|value| *value > 0)
        .unwrap_or(support::DEFAULT_RESPONSE_TIMEOUT_MS);
    let read = proxy
        .read_timeout_ms
        .filter(|value| *value > 0)
        .unwrap_or(response);
    response.min(read)
}

/// 代理仓库是否支持指定端点类型对应的协议。
pub(super) fn supports_endpoint(proxy: &proxy_repository::Model, kind: ProxyEndpointKind) -> bool {
    ProxyProtocolSet::parse(&proxy.protocol_types).contains(kind.protocol())
}

/// 判断是否为受保护的默认代理仓库。
pub(super) fn is_default_proxy(code: &str) -> bool {
    code == DEFAULT_CARGO_PROXY_CODE || code == DEFAULT_RUSTUP_PROXY_CODE
}

/// 判断空白。
pub(super) fn is_blank(value: Option<&str>) -> bool {
    value.map(str::trim).unwrap_or_default().is_empty()
}

/// 规整代理仓库名称。
pub(super) fn normalize_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "代理仓库名称不能为空",
        ));
    }
    if trimmed.chars().count() > crate::repository::model::NAME_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            format!(
                "代理仓库名称长度不能超过 {}",
                crate::repository::model::NAME_MAX_LEN
            ),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 将事务错误拆解为业务错误或数据库错误。
pub(super) fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

/// 将数据库错误映射为统一内部错误，保留诊断信息用于日志。
pub(super) fn map_db_error(error: DbErr) -> AppError {
    if cratestack_infra::db::error::is_unique_violation(&error) {
        tracing::warn!(error = %error, "代理仓库数据库唯一约束冲突");
        return AppError::with_message(ErrorCode::ResourceDuplicate, "代理仓库配置已存在");
    }
    tracing::error!(error = %error, "数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
