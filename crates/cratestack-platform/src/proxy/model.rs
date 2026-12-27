//! 代理仓库域模型：枚举、请求与响应 DTO。
//!
//! 字段名与语义逐字对齐 docs/protocols/api.md 与 docs/protocols/enums.md。

use cratestack_common::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

use crate::repository::model::normalize_optional;

/// 代理协议类型，稳定 int code。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum ProxyProtocolType {
    /// Cargo 协议。
    Cargo = 1,
    /// rustup 协议。
    Rustup = 2,
}

impl ProxyProtocolType {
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
                format!("未知代理协议类型 code: {other}"),
            )),
        }
    }
}

/// 代理仓库支持的协议集合。
///
/// 一个镜像常同时提供 Cargo 与 rustup 协议，数据库以逗号分隔的 code 文本保存，
/// 这里负责解析、校验与编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProxyProtocolSet {
    cargo: bool,
    rustup: bool,
}

impl ProxyProtocolSet {
    /// 由逗号分隔的协议 code 解析，未知片段忽略。
    ///
    /// 该函数只用于读取数据库列：写入侧一律走 [`ProxyProtocolSet::from_codes`]，
    /// 因此非法片段只可能来自手工改库，读路径忽略它而不是让整页列表报错。
    pub fn parse(raw: &str) -> Self {
        let mut set = Self::default();
        for part in raw.split(',') {
            match part.trim() {
                "1" => set.cargo = true,
                "2" => set.rustup = true,
                _ => {}
            }
        }
        set
    }

    /// 由协议 code 列表构造，空列表或未知 code 报错。
    pub fn from_codes(codes: &[i32]) -> Result<Self, AppError> {
        if codes.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                "代理协议类型不能为空",
            ));
        }
        let mut set = Self::default();
        for code in codes {
            let protocol = ProxyProtocolType::from_code(*code)?;
            if set.contains(protocol) {
                return Err(AppError::with_message(
                    ErrorCode::ValidationFailed,
                    "代理协议类型不能重复",
                ));
            }
            match protocol {
                ProxyProtocolType::Cargo => set.cargo = true,
                ProxyProtocolType::Rustup => set.rustup = true,
            }
        }
        Ok(set)
    }

    /// 是否包含指定协议。
    pub const fn contains(self, protocol: ProxyProtocolType) -> bool {
        match protocol {
            ProxyProtocolType::Cargo => self.cargo,
            ProxyProtocolType::Rustup => self.rustup,
        }
    }

    /// 是否为空集合。
    pub const fn is_empty(self) -> bool {
        !self.cargo && !self.rustup
    }

    /// 协议 code 列表，升序。
    pub fn codes(self) -> Vec<i32> {
        let mut codes = Vec::with_capacity(2);
        if self.cargo {
            codes.push(ProxyProtocolType::Cargo.code());
        }
        if self.rustup {
            codes.push(ProxyProtocolType::Rustup.code());
        }
        codes
    }

    /// 协议列表，升序。
    pub fn protocols(self) -> Vec<ProxyProtocolType> {
        let mut protocols = Vec::with_capacity(2);
        if self.cargo {
            protocols.push(ProxyProtocolType::Cargo);
        }
        if self.rustup {
            protocols.push(ProxyProtocolType::Rustup);
        }
        protocols
    }

    /// 主协议 code，取最小值，空集合返回 None。
    pub fn primary(self) -> Option<i32> {
        self.codes().into_iter().next()
    }

    /// 编码为逗号分隔文本。
    pub fn encoded(self) -> String {
        self.codes()
            .into_iter()
            .map(|code| code.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// 代理端点类型，稳定 int code。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum ProxyEndpointKind {
    /// Cargo sparse index。
    CargoIndex = 1,
    /// Cargo crate 下载。
    CargoCrates = 2,
    /// rustup dist。
    RustupDist = 3,
    /// rustup update。
    RustupUpdate = 4,
}

impl ProxyEndpointKind {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 端点中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::CargoIndex => "Cargo Sparse Index",
            Self::CargoCrates => "Cargo Crates",
            Self::RustupDist => "rustup dist",
            Self::RustupUpdate => "rustup update",
        }
    }

    /// 探测相对路径。
    pub const fn probe_path(self) -> &'static str {
        match self {
            Self::CargoIndex => "config.json",
            Self::CargoCrates => "cfg-if/cfg-if-1.0.0.crate",
            Self::RustupDist => "dist/channel-rust-stable.toml",
            Self::RustupUpdate => "release-stable.toml",
        }
    }

    /// 由端点类型值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::CargoIndex),
            2 => Ok(Self::CargoCrates),
            3 => Ok(Self::RustupDist),
            4 => Ok(Self::RustupUpdate),
            other => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知代理端点类型 code: {other}"),
            )),
        }
    }

    /// 该端点归属的代理协议。
    pub const fn protocol(self) -> ProxyProtocolType {
        match self {
            Self::CargoIndex | Self::CargoCrates => ProxyProtocolType::Cargo,
            Self::RustupDist | Self::RustupUpdate => ProxyProtocolType::Rustup,
        }
    }
}

/// 代理上游发现来源，稳定 int code。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum ProxyDiscoverySource {
    /// 命中内置预设。
    Preset = 1,
    /// 读取 Cargo index 的 config.json 推导。
    CargoConfig = 2,
    /// 按通用路径约定推断。
    Convention = 3,
}

/// 代理上游发现置信度，稳定 int code。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum ProxyDiscoveryConfidence {
    /// 高。
    High = 1,
    /// 中。
    Medium = 2,
    /// 低。
    Low = 3,
}

/// 创建代理仓库请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateProxyRepositoryRequest {
    /// 代理仓库编码。
    pub code: String,
    /// 代理仓库名称。
    pub name: String,
    /// 代理支持的协议类型 code 列表，至少一项。
    pub protocol_types: Vec<i32>,
    /// 镜像基础地址。
    #[serde(default)]
    pub upstream_base_url: Option<String>,
    /// Cargo sparse index 上游根地址。
    #[serde(default)]
    pub cargo_index_url: Option<String>,
    /// Cargo crate 文件上游根地址。
    #[serde(default)]
    pub cargo_crates_url: Option<String>,
    /// rustup dist 上游根地址。
    #[serde(default)]
    pub rustup_dist_url: Option<String>,
    /// rustup update 上游根地址。
    #[serde(default)]
    pub rustup_update_url: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 连接超时毫秒。
    #[serde(default)]
    pub connect_timeout_ms: Option<i32>,
    /// 读取超时毫秒。
    #[serde(default)]
    pub read_timeout_ms: Option<i32>,
    /// 响应超时毫秒。
    #[serde(default)]
    pub response_timeout_ms: Option<i32>,
    /// 下载空闲超时毫秒。
    #[serde(default)]
    pub download_idle_timeout_ms: Option<i32>,
    /// 下载总超时毫秒。
    #[serde(default)]
    pub download_total_timeout_ms: Option<i32>,
    /// 失败重试次数。
    #[serde(default)]
    pub retry_count: Option<i32>,
    /// 重试退避毫秒。
    #[serde(default)]
    pub retry_backoff_ms: Option<i32>,
    /// 最大重定向次数。
    #[serde(default)]
    pub max_redirects: Option<i32>,
    /// 最大并发下载数。
    #[serde(default)]
    pub max_concurrent_downloads: Option<i32>,
    /// HTTP 代理地址。
    #[serde(default)]
    pub http_proxy_url: Option<String>,
    /// 是否校验证书。
    #[serde(default)]
    pub tls_verify: Option<bool>,
    /// 自定义 User-Agent。
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// 更新代理仓库请求，编码不可变更。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateProxyRepositoryRequest {
    /// 代理仓库名称。
    pub name: String,
    /// 代理支持的协议类型 code 列表，至少一项。
    pub protocol_types: Vec<i32>,
    /// 镜像基础地址。
    #[serde(default)]
    pub upstream_base_url: Option<String>,
    /// Cargo sparse index 上游根地址。
    #[serde(default)]
    pub cargo_index_url: Option<String>,
    /// Cargo crate 文件上游根地址。
    #[serde(default)]
    pub cargo_crates_url: Option<String>,
    /// rustup dist 上游根地址。
    #[serde(default)]
    pub rustup_dist_url: Option<String>,
    /// rustup update 上游根地址。
    #[serde(default)]
    pub rustup_update_url: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 连接超时毫秒。
    #[serde(default)]
    pub connect_timeout_ms: Option<i32>,
    /// 读取超时毫秒。
    #[serde(default)]
    pub read_timeout_ms: Option<i32>,
    /// 响应超时毫秒。
    #[serde(default)]
    pub response_timeout_ms: Option<i32>,
    /// 下载空闲超时毫秒。
    #[serde(default)]
    pub download_idle_timeout_ms: Option<i32>,
    /// 下载总超时毫秒。
    #[serde(default)]
    pub download_total_timeout_ms: Option<i32>,
    /// 失败重试次数。
    #[serde(default)]
    pub retry_count: Option<i32>,
    /// 重试退避毫秒。
    #[serde(default)]
    pub retry_backoff_ms: Option<i32>,
    /// 最大重定向次数。
    #[serde(default)]
    pub max_redirects: Option<i32>,
    /// 最大并发下载数。
    #[serde(default)]
    pub max_concurrent_downloads: Option<i32>,
    /// HTTP 代理地址。
    #[serde(default)]
    pub http_proxy_url: Option<String>,
    /// 是否校验证书。
    #[serde(default)]
    pub tls_verify: Option<bool>,
    /// 自定义 User-Agent。
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// 规整后的代理仓库字段，创建与更新共用。
#[derive(Debug, Clone, Default)]
pub struct ProxyFields {
    /// 编码，仅创建时有值。
    pub code: Option<String>,
    /// 名称。
    pub name: String,
    /// 代理支持的协议集合。
    pub protocols: ProxyProtocolSet,
    /// 镜像基础地址。
    pub upstream_base_url: Option<String>,
    /// Cargo sparse index 上游根地址。
    pub cargo_index_url: Option<String>,
    /// Cargo crate 文件上游根地址。
    pub cargo_crates_url: Option<String>,
    /// rustup dist 上游根地址。
    pub rustup_dist_url: Option<String>,
    /// rustup update 上游根地址。
    pub rustup_update_url: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 连接超时毫秒。
    pub connect_timeout_ms: Option<i32>,
    /// 读取超时毫秒。
    pub read_timeout_ms: Option<i32>,
    /// 响应超时毫秒。
    pub response_timeout_ms: Option<i32>,
    /// 下载空闲超时毫秒。
    pub download_idle_timeout_ms: Option<i32>,
    /// 下载总超时毫秒。
    pub download_total_timeout_ms: Option<i32>,
    /// 失败重试次数。
    pub retry_count: Option<i32>,
    /// 重试退避毫秒。
    pub retry_backoff_ms: Option<i32>,
    /// 最大重定向次数。
    pub max_redirects: Option<i32>,
    /// 最大并发下载数。
    pub max_concurrent_downloads: Option<i32>,
    /// HTTP 代理地址。
    pub http_proxy_url: Option<String>,
    /// 是否校验证书。
    pub tls_verify: Option<bool>,
    /// 自定义 User-Agent。
    pub user_agent: Option<String>,
}

impl CreateProxyRepositoryRequest {
    /// 转为共用字段结构，协议列表缺失或非法时报错。
    pub fn into_fields(self) -> Result<ProxyFields, AppError> {
        let protocols = ProxyProtocolSet::from_codes(&self.protocol_types)?;
        Ok(ProxyFields {
            code: Some(self.code),
            name: self.name,
            protocols,
            upstream_base_url: self.upstream_base_url,
            cargo_index_url: self.cargo_index_url,
            cargo_crates_url: self.cargo_crates_url,
            rustup_dist_url: self.rustup_dist_url,
            rustup_update_url: self.rustup_update_url,
            enabled: self.enabled,
            connect_timeout_ms: self.connect_timeout_ms,
            read_timeout_ms: self.read_timeout_ms,
            response_timeout_ms: self.response_timeout_ms,
            download_idle_timeout_ms: self.download_idle_timeout_ms,
            download_total_timeout_ms: self.download_total_timeout_ms,
            retry_count: self.retry_count,
            retry_backoff_ms: self.retry_backoff_ms,
            max_redirects: self.max_redirects,
            max_concurrent_downloads: self.max_concurrent_downloads,
            http_proxy_url: self.http_proxy_url,
            tls_verify: self.tls_verify,
            user_agent: self.user_agent,
        })
    }
}

impl UpdateProxyRepositoryRequest {
    /// 转为共用字段结构，协议列表缺失或非法时报错。
    pub fn into_fields(self) -> Result<ProxyFields, AppError> {
        let protocols = ProxyProtocolSet::from_codes(&self.protocol_types)?;
        Ok(ProxyFields {
            code: None,
            name: self.name,
            protocols,
            upstream_base_url: self.upstream_base_url,
            cargo_index_url: self.cargo_index_url,
            cargo_crates_url: self.cargo_crates_url,
            rustup_dist_url: self.rustup_dist_url,
            rustup_update_url: self.rustup_update_url,
            enabled: self.enabled,
            connect_timeout_ms: self.connect_timeout_ms,
            read_timeout_ms: self.read_timeout_ms,
            response_timeout_ms: self.response_timeout_ms,
            download_idle_timeout_ms: self.download_idle_timeout_ms,
            download_total_timeout_ms: self.download_total_timeout_ms,
            retry_count: self.retry_count,
            retry_backoff_ms: self.retry_backoff_ms,
            max_redirects: self.max_redirects,
            max_concurrent_downloads: self.max_concurrent_downloads,
            http_proxy_url: self.http_proxy_url,
            tls_verify: self.tls_verify,
            user_agent: self.user_agent,
        })
    }
}

/// 上游发现请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoverProxyUpstreamRequest {
    /// 待发现的镜像地址。
    pub url: String,
}

/// 创建代理绑定请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBindingRequest {
    /// 本地仓库 ID。
    pub repository_id: i64,
    /// 代理仓库 ID。
    pub proxy_repository_id: i64,
    /// 优先级，越小越先尝试。
    pub priority: i32,
    /// 失败切换策略。
    #[serde(default)]
    pub failover_policy: Option<String>,
    /// 是否启用。
    pub enabled: bool,
}

/// 更新代理绑定请求。
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateBindingRequest {
    /// 优先级，越小越先尝试。
    pub priority: i32,
    /// 失败切换策略。
    #[serde(default)]
    pub failover_policy: Option<String>,
    /// 是否启用。
    pub enabled: bool,
}

/// 代理上游端点。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyUpstreamEndpointView {
    /// 端点类型 code。
    pub kind: i32,
    /// 端点地址。
    pub url: String,
}

/// 上游发现结果。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyUpstreamDiscoveryView {
    /// 归一化后的镜像基础地址。
    pub upstream_base_url: String,
    /// 发现来源 code。
    pub source: i32,
    /// 置信度 code。
    pub confidence: i32,
    /// 端点列表。
    pub endpoints: Vec<ProxyUpstreamEndpointView>,
    /// 警告列表。
    pub warnings: Vec<String>,
}

/// 内置上游预设。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyUpstreamPresetView {
    /// 预设标识。
    pub id: String,
    /// 预设名称。
    pub name: String,
    /// 默认基础地址。
    pub base_url: String,
    /// 支持的协议类型 code 列表。
    pub protocol_types: Vec<i32>,
    /// 该预设的已知限制，例如制品覆盖不全或响应较慢。
    pub warnings: Vec<String>,
}

/// 单端点连通性测试结果，字段顺序。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyEndpointTestView {
    /// 端点类型 code。
    #[serde(rename = "type")]
    pub endpoint_type: Option<i32>,
    /// 展示名称。
    pub name: String,
    /// 上游根地址。
    pub upstream_root: Option<String>,
    /// 探测相对路径。
    pub probe_path: Option<String>,
    /// 实际探测地址。
    pub probe_url: Option<String>,
    /// 是否成功。
    pub success: bool,
    /// HTTP 状态码。
    pub status_code: Option<i32>,
    /// 耗时毫秒。
    pub elapsed_millis: i64,
    /// 结果说明。
    pub message: String,
    /// 本地仓库 ID。
    pub repository_id: Option<i64>,
    /// 本地仓库编码。
    pub repository_code: Option<String>,
    /// 本地仓库名称。
    pub repository_name: Option<String>,
    /// 代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 代理仓库编码。
    pub proxy_repository_code: Option<String>,
    /// 代理仓库名称。
    pub proxy_repository_name: Option<String>,
    /// 绑定 ID。
    pub binding_id: Option<i64>,
    /// 绑定优先级。
    pub priority: Option<i32>,
    /// 绑定是否启用。
    pub binding_enabled: Option<bool>,
    /// 代理仓库是否启用。
    pub proxy_repository_enabled: Option<bool>,
}

impl ProxyEndpointTestView {
    /// 构造一条失败结果。
    pub fn failed(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            endpoint_type: None,
            name: name.into(),
            upstream_root: None,
            probe_path: None,
            probe_url: None,
            success: false,
            status_code: None,
            elapsed_millis: 0,
            message: message.into(),
            repository_id: None,
            repository_code: None,
            repository_name: None,
            proxy_repository_id: None,
            proxy_repository_code: None,
            proxy_repository_name: None,
            binding_id: None,
            priority: None,
            binding_enabled: None,
            proxy_repository_enabled: None,
        }
    }
}

/// 全量端点测试结果。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestView {
    /// 是否存在测试结果。
    pub enabled: bool,
    /// 结果列表。
    pub endpoints: Vec<ProxyEndpointTestView>,
}

/// 规整可选字符串，供服务层复用。
pub fn optional(raw: Option<&str>) -> Option<String> {
    normalize_optional(raw)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_set_round_trips_codes() {
        let both = ProxyProtocolSet::from_codes(&[2, 1]).expect("合法协议");
        assert_eq!(both.encoded(), "1,2");
        assert_eq!(both.codes(), vec![1, 2]);
        assert_eq!(ProxyProtocolSet::parse("1,2").encoded(), "1,2");
        assert_eq!(ProxyProtocolSet::parse(" 2 ").codes(), vec![2]);
    }

    #[test]
    fn protocol_set_rejects_empty_and_unknown_codes() {
        let empty = ProxyProtocolSet::from_codes(&[]).expect_err("空列表应失败");
        assert_eq!(empty.code(), ErrorCode::ValidationFailed);
        let unknown = ProxyProtocolSet::from_codes(&[9]).expect_err("未知协议应失败");
        assert_eq!(unknown.code(), ErrorCode::ValidationFailed);
        let duplicate = ProxyProtocolSet::from_codes(&[1, 1]).expect_err("重复协议应失败");
        assert_eq!(duplicate.code(), ErrorCode::ValidationFailed);
    }

    #[test]
    fn protocol_set_ignores_unknown_text_on_parse() {
        // 手工改库写坏的列不应让读取路径报错，未知片段直接忽略。
        assert!(ProxyProtocolSet::parse("").is_empty());
        assert!(ProxyProtocolSet::parse("7,9").is_empty());
        assert_eq!(ProxyProtocolSet::parse("7,1").codes(), vec![1]);
    }
}
