//! Cargo 协议模型。
//!
//! 字段名严格对齐 Cargo 客户端协议（`docs/protocols/http.md` 的「Cargo 客户端兼容」），
//! 禁止套用统一响应包装。空值字段不序列化，等价 Jackson `NON_NULL`。

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `GET /api/cargo/{registry}/config.json` 响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoRegistryConfigView {
    /// crate 下载地址模板。
    pub dl: String,
    /// 发布与 API 基地址。
    pub api: String,
    /// 是否需要 Cargo token。
    #[serde(rename = "auth-required")]
    pub auth_required: bool,
}

/// Cargo 错误响应：`{"errors":[{"detail":"..."}]}`。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoErrorResponse {
    pub errors: Vec<CargoErrorDetail>,
}

/// 单条 Cargo 错误明细。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoErrorDetail {
    pub detail: String,
}

impl CargoErrorResponse {
    /// 由错误描述构造响应。
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            errors: vec![CargoErrorDetail {
                detail: detail.into(),
            }],
        }
    }
}

/// Cargo API 通用成功响应。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoApiOkResponse {
    pub ok: bool,
}

impl Default for CargoApiOkResponse {
    fn default() -> Self {
        Self { ok: true }
    }
}

/// Cargo sparse index 行模型。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CargoIndexLine {
    /// crate 展示名。
    pub name: String,
    /// crate 版本号。
    pub vers: String,
    /// 依赖数组。
    pub deps: Vec<CargoIndexDependency>,
    /// crate 文件 SHA-256。
    pub cksum: String,
    /// features 映射。
    pub features: std::collections::BTreeMap<String, Vec<String>>,
    /// 是否 yanked。
    pub yanked: bool,
    /// links 字段。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<String>,
    /// rust-version 字段。
    #[serde(rename = "rust_version", skip_serializing_if = "Option::is_none")]
    pub rust_version: Option<String>,
    /// index schema 版本，features2 存在时为 2。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<i32>,
    /// features2 映射。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub features2: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// 上游发布时间（RFC 3339）。仅上游代理索引行携带，本地行不输出。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pubtime: Option<String>,
}

/// Cargo sparse index 依赖条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CargoIndexDependency {
    /// index 中出现的依赖名；显式重命名时为 package 别名。
    pub name: String,
    /// semver 版本约束。
    pub req: String,
    /// 启用的 feature 列表。
    pub features: Vec<String>,
    /// 是否可选依赖。
    pub optional: bool,
    /// 是否启用默认 features。
    #[serde(rename = "default_features")]
    pub default_features: bool,
    /// 目标平台条件。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 依赖类型：normal、dev 或 build。
    pub kind: String,
    /// 依赖所在 registry。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    /// 原始包名，仅在显式重命名时出现。
    #[serde(rename = "package", skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

/// Cargo publish 请求元数据。
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct CargoPublishMetadata {
    /// crate 名称。
    pub name: Option<String>,
    /// crate 版本号，Cargo 协议字段名为 vers。
    pub vers: Option<String>,
    /// 依赖数组，保留 Cargo Web API 原始结构。
    #[serde(default)]
    pub deps: Option<Vec<serde_json::Value>>,
    /// features 映射。
    #[serde(default)]
    pub features: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// features2 映射。
    #[serde(default)]
    pub features2: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// links 字段。
    #[serde(default)]
    pub links: Option<String>,
    /// rust-version 字段。
    #[serde(default)]
    pub rust_version: Option<String>,
    /// 分类列表。
    #[serde(default)]
    pub categories: Option<Vec<String>>,
    /// 徽章映射，值保留原始 JSON。
    #[serde(default)]
    pub badges: Option<std::collections::BTreeMap<String, serde_json::Value>>,
}

/// Cargo publish 警告响应。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoPublishWarningsResponse {
    /// 无效 category 警告列表。
    #[serde(rename = "invalid_categories")]
    pub invalid_categories: Vec<String>,
    /// 无效 badge 警告列表。
    #[serde(rename = "invalid_badges")]
    pub invalid_badges: Vec<String>,
    /// 其他警告列表。
    pub other: Vec<String>,
}

/// Cargo publish 响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoPublishResponse {
    /// 客户端可展示的警告。
    pub warnings: CargoPublishWarningsResponse,
}

/// Cargo owner 列表响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoOwnerListResponse {
    /// crate owner 列表。
    pub users: Vec<CargoOwnerUserResponse>,
}

/// Cargo owner 列表中的单个用户。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoOwnerUserResponse {
    /// Cargo 用户 ID，用户已删除时为 0。
    pub id: i64,
    /// 用户登录名。
    pub login: String,
    /// 用户显示名。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Cargo owner 添加或删除响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoOwnerMutationResponse {
    /// 操作是否成功。
    pub ok: bool,
    /// 展示给 Cargo 用户的说明。
    pub msg: String,
}

/// Cargo owner 添加或删除请求。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CargoOwnerMutationRequest {
    /// 需要添加或删除的 owner 登录名。
    pub users: Vec<String>,
}

/// Cargo 用户响应。
///
/// 字段命名与既有 本仓库 `CargoUserResponse` 一致，统一 camelCase。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CargoUserResponse {
    /// 用户 ID。
    pub id: i64,
    /// 用户名。
    pub username: String,
    /// API Token，仅在创建与重置时返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// 是否启用。
    pub enabled: bool,
    /// 用户描述。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 创建时间。
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// 更新时间。
    pub updated_at: chrono::DateTime<chrono::Utc>,
    /// 最后使用时间。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Cargo 用户创建请求。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CargoUserCreateRequest {
    /// 用户名。
    pub username: String,
    /// 用户描述。
    #[serde(default)]
    pub description: Option<String>,
}

/// Cargo 用户更新请求。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CargoUserUpdateRequest {
    /// 用户描述。
    #[serde(default)]
    pub description: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_config_uses_hyphenated_auth_required() {
        let view = CargoRegistryConfigView {
            dl: "https://rsp.local/api/cargo/hosted/api/v1/crates/{crate}/{version}/download"
                .to_owned(),
            api: "https://rsp.local/api/cargo/hosted".to_owned(),
            auth_required: true,
        };
        let json = serde_json::to_string(&view).expect("序列化应成功");
        assert_eq!(
            json,
            "{\"dl\":\"https://rsp.local/api/cargo/hosted/api/v1/crates/{crate}/{version}/download\",\"api\":\"https://rsp.local/api/cargo/hosted\",\"auth-required\":true}"
        );
    }

    #[test]
    fn index_line_omits_absent_optional_fields() {
        let line = CargoIndexLine {
            name: "serde".to_owned(),
            vers: "1.0.0".to_owned(),
            deps: Vec::new(),
            cksum: "0".repeat(64),
            features: Default::default(),
            yanked: false,
            links: None,
            rust_version: None,
            v: None,
            features2: None,
            pubtime: None,
        };
        let value = serde_json::to_value(&line).expect("序列化应成功");
        let object = value.as_object().expect("应为对象");
        assert!(!object.contains_key("links"));
        assert!(!object.contains_key("rust_version"));
        assert!(!object.contains_key("v"));
        assert!(!object.contains_key("features2"));
        assert!(!object.contains_key("pubtime"));
        assert_eq!(object["yanked"], serde_json::Value::Bool(false));
    }

    #[test]
    fn dependency_renames_package_and_default_features() {
        let dependency = CargoIndexDependency {
            name: "serde_alias".to_owned(),
            req: "^1".to_owned(),
            features: vec!["derive".to_owned()],
            optional: false,
            default_features: true,
            target: None,
            kind: "normal".to_owned(),
            registry: None,
            package: Some("serde".to_owned()),
        };
        let value = serde_json::to_value(&dependency).expect("序列化应成功");
        assert_eq!(value["package"], serde_json::json!("serde"));
        assert_eq!(value["default_features"], serde_json::json!(true));
        assert!(!value.as_object().expect("应为对象").contains_key("target"));
    }

    #[test]
    fn error_response_matches_cargo_shape() {
        let json = serde_json::to_string(&CargoErrorResponse::new("crate index 不存在"))
            .expect("序列化应成功");
        assert_eq!(json, "{\"errors\":[{\"detail\":\"crate index 不存在\"}]}");
    }
}
