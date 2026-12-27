//! 仓库域模型：枚举、请求与响应 DTO、字段规整函数。
//!
//! 字段名与语义逐字，协议见
//! `docs/protocols/api.md` 与 `docs/protocols/enums.md`。

use cratestack_common::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::proxy::model::{ProxyProtocolSet, ProxyProtocolType};

/// 默认失败切换策略。
pub const DEFAULT_FAILOVER_POLICY: &str = "FIRST_SUCCESS";
/// Cargo 默认仓库编码。
pub const DEFAULT_CARGO_REPOSITORY_CODE: &str = "hosted";
/// rustup 默认仓库编码。
pub const DEFAULT_RUSTUP_REPOSITORY_CODE: &str = "rustup";

/// 仓库编码最大长度。
pub const CODE_MAX_LEN: usize = 128;
/// 仓库名称最大长度。
pub const NAME_MAX_LEN: usize = 256;
/// 仓库说明最大长度。
pub const DESCRIPTION_MAX_LEN: usize = 4096;
/// 失败切换策略最大长度。
pub const FAILOVER_POLICY_MAX_LEN: usize = 64;

/// 代理地址脱敏占位符。
pub const PROXY_URL_MASK: &str = "********";

/// 仓库类型，稳定 `int code`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RepositoryKind {
    /// Cargo crates 仓库。
    Cargo = 1,
    /// rustup 工具链仓库。
    Rustup = 2,
}

impl RepositoryKind {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 由协议值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::Cargo),
            2 => Ok(Self::Rustup),
            other => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知仓库类型 code: {other}"),
            )),
        }
    }

    /// 该仓库类型对应的代理协议。
    pub const fn protocol(self) -> ProxyProtocolType {
        match self {
            Self::Cargo => ProxyProtocolType::Cargo,
            Self::Rustup => ProxyProtocolType::Rustup,
        }
    }

    /// 由路径段解析，只接受 `cargo` 与 `rustup` 两个协议名。
    pub fn parse_path(raw: &str) -> Result<Self, AppError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cargo" => Ok(Self::Cargo),
            "rustup" => Ok(Self::Rustup),
            other => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知仓库类型: {other}"),
            )),
        }
    }
}

/// 创建仓库请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRepositoryRequest {
    /// 仓库编码。
    pub code: String,
    /// 仓库名称。
    pub name: String,
    /// 仓库类型 code。
    pub kind: i32,
    /// 仓库说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 是否启用。
    pub enabled: bool,
}

/// 代理聚合成员请求。
///
/// 顺序由数组下标决定：第 1 个成员的优先级为 0，依次递增。请求体不接受
/// `priority`，传了会因 `deny_unknown_fields` 被 JSON 提取器拒绝（422）。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProxyMemberRequest {
    /// 代理仓库 ID。
    pub proxy_repository_id: i64,
    /// 失败切换策略，缺省为 `FIRST_SUCCESS`。
    #[serde(default)]
    pub failover_policy: Option<String>,
    /// 是否启用。
    pub enabled: bool,
}

/// 仓库配置请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepositoryConfigRequest {
    /// 仓库编码。
    pub code: String,
    /// 仓库名称。
    pub name: String,
    /// 仓库类型 code。
    pub kind: i32,
    /// 仓库说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 代理聚合成员，缺省视为空列表。
    #[serde(default)]
    pub proxy_members: Vec<ProxyMemberRequest>,
}

/// 仓库响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RepositoryView {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub kind: i32,
    pub description: Option<String>,
    pub enabled: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// 代理仓库响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyRepositoryView {
    pub id: i64,
    pub code: String,
    pub name: String,
    /// 代理支持的协议类型 code 列表。
    pub protocol_types: Vec<i32>,
    pub upstream_base_url: Option<String>,
    pub cargo_index_url: Option<String>,
    pub cargo_crates_url: Option<String>,
    pub rustup_dist_url: Option<String>,
    pub rustup_update_url: Option<String>,
    pub enabled: bool,
    pub connect_timeout_ms: Option<i32>,
    pub read_timeout_ms: Option<i32>,
    pub response_timeout_ms: Option<i32>,
    pub download_idle_timeout_ms: Option<i32>,
    pub download_total_timeout_ms: Option<i32>,
    pub retry_count: Option<i32>,
    pub retry_backoff_ms: Option<i32>,
    pub max_redirects: Option<i32>,
    pub max_concurrent_downloads: Option<i32>,
    pub http_proxy_url: Option<String>,
    pub tls_verify: Option<bool>,
    pub user_agent: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// 仓库代理绑定响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyBindingView {
    pub id: i64,
    pub repository_id: i64,
    pub proxy_repository_id: i64,
    pub priority: i32,
    pub failover_policy: String,
    pub enabled: bool,
    pub proxy_repository: Option<ProxyRepositoryView>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// 仓库配置响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RepositoryConfigView {
    pub repository: RepositoryView,
    pub proxy_members: Vec<ProxyBindingView>,
    pub available_proxy_repositories: Vec<ProxyRepositoryView>,
}

impl RepositoryView {
    /// 由实体模型转换。
    pub fn from_model(model: &cratestack_infra::entity::repository::Model) -> Self {
        Self {
            id: model.id,
            code: model.code.clone(),
            name: model.name.clone(),
            kind: model.kind,
            description: model.description.clone(),
            enabled: model.enabled,
            created_at: model.created_at.with_timezone(&chrono::Utc),
            updated_at: model.updated_at.with_timezone(&chrono::Utc),
        }
    }
}

impl ProxyRepositoryView {
    /// 由实体模型转换，`httpProxyUrl` 脱敏。
    pub fn from_model(model: &cratestack_infra::entity::proxy_repository::Model) -> Self {
        Self {
            id: model.id,
            code: model.code.clone(),
            name: model.name.clone(),
            protocol_types: ProxyProtocolSet::parse(&model.protocol_types).codes(),
            upstream_base_url: model.upstream_base_url.clone(),
            cargo_index_url: model.cargo_index_url.clone(),
            cargo_crates_url: model.cargo_crates_url.clone(),
            rustup_dist_url: model.rustup_dist_url.clone(),
            rustup_update_url: model.rustup_update_url.clone(),
            enabled: model.enabled,
            connect_timeout_ms: model.connect_timeout_ms,
            read_timeout_ms: model.read_timeout_ms,
            response_timeout_ms: model.response_timeout_ms,
            download_idle_timeout_ms: model.download_idle_timeout_ms,
            download_total_timeout_ms: model.download_total_timeout_ms,
            retry_count: model.retry_count,
            retry_backoff_ms: model.retry_backoff_ms,
            max_redirects: model.max_redirects,
            max_concurrent_downloads: model.max_concurrent_downloads,
            http_proxy_url: mask_proxy_url(model.http_proxy_url.as_deref()),
            tls_verify: model.tls_verify,
            user_agent: model.user_agent.clone(),
            created_at: model.created_at.with_timezone(&chrono::Utc),
            updated_at: model.updated_at.with_timezone(&chrono::Utc),
        }
    }
}

/// 规整仓库编码：去空白、转小写、校验字符集。
pub fn normalize_code(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "编码不能为空",
        ));
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.len() > CODE_MAX_LEN {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("编码长度不能超过 {CODE_MAX_LEN}"),
        ));
    }
    let valid = lowered
        .bytes()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'));
    if !valid {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "编码只能包含字母、数字、下划线和连字符",
        ));
    }
    Ok(lowered)
}

/// 规整可选文本：空白转 `None`，否则去首尾空白。
pub fn normalize_optional(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 规整失败切换策略，缺省为 `FIRST_SUCCESS` 并转大写。
pub fn normalize_failover_policy(raw: Option<&str>) -> String {
    match normalize_optional(raw) {
        Some(value) => value.to_uppercase(),
        None => DEFAULT_FAILOVER_POLICY.to_owned(),
    }
}

/// 对代理地址中的用户凭据脱敏。
///
/// 解析失败返回 `[invalid proxy URL]`。
pub fn mask_proxy_url(raw: Option<&str>) -> Option<String> {
    let value = raw?;
    if value.trim().is_empty() {
        return Some(value.to_owned());
    }
    let mut parsed = match Url::parse(value.trim()) {
        Ok(parsed) => parsed,
        Err(_) => return Some("[invalid proxy URL]".to_owned()),
    };
    if parsed.username().is_empty() && parsed.password().is_none() {
        return Some(value.to_owned());
    }
    if parsed.set_username(PROXY_URL_MASK).is_err()
        || parsed.set_password(Some(PROXY_URL_MASK)).is_err()
    {
        return Some("[invalid proxy URL]".to_owned());
    }
    let rendered = parsed.to_string();
    if parsed.path() == "/" && parsed.query().is_none() && parsed.fragment().is_none() {
        Some(rendered.trim_end_matches('/').to_owned())
    } else {
        Some(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_code_lowercases_and_trims() {
        assert_eq!(normalize_code("  Hosted ").unwrap_or_default(), "hosted");
    }

    #[test]
    fn normalize_code_rejects_blank() {
        let error = normalize_code("   ");
        assert!(error.is_err());
    }

    #[test]
    fn normalize_code_rejects_invalid_chars() {
        assert!(normalize_code("bad code").is_err());
        assert!(normalize_code("中文").is_err());
    }

    #[test]
    fn failover_policy_defaults_and_uppercases() {
        assert_eq!(normalize_failover_policy(None), DEFAULT_FAILOVER_POLICY);
        assert_eq!(
            normalize_failover_policy(Some(" ")),
            DEFAULT_FAILOVER_POLICY
        );
        assert_eq!(
            normalize_failover_policy(Some(" first_success ")),
            "FIRST_SUCCESS"
        );
    }

    #[test]
    fn mask_hides_credentials() {
        assert_eq!(
            mask_proxy_url(Some("http://user:pass@proxy.local:3128")).as_deref(),
            Some("http://********:********@proxy.local:3128")
        );
        assert_eq!(
            mask_proxy_url(Some("http://proxy.local:3128")).as_deref(),
            Some("http://proxy.local:3128")
        );
        assert_eq!(mask_proxy_url(None), None);
        assert_eq!(
            mask_proxy_url(Some("http://u:p@proxy.local:3128/base?x=1#frag")).as_deref(),
            Some("http://********:********@proxy.local:3128/base?x=1#frag")
        );
        assert_eq!(
            mask_proxy_url(Some("not a url")).as_deref(),
            Some("[invalid proxy URL]")
        );
    }

    #[test]
    fn kind_round_trips() {
        assert_eq!(
            RepositoryKind::from_code(1).map(RepositoryKind::code).ok(),
            Some(1)
        );
        assert_eq!(
            RepositoryKind::from_code(2).map(RepositoryKind::code).ok(),
            Some(2)
        );
        assert!(RepositoryKind::from_code(9).is_err());
    }
}
