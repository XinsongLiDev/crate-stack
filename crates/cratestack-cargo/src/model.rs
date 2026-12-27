//! Cargo 协议模型。
//!
//! 字段名严格对齐 Cargo 客户端协议（`docs/protocols/http.md` 的「Cargo 客户端兼容」），
//! 禁止套用统一响应包装。空值字段不序列化，等价 Jackson `NON_NULL`。

use serde::{Deserialize, Serialize};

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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CargoErrorResponse {
    pub errors: Vec<CargoErrorDetail>,
}

/// 单条 Cargo 错误明细。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

/// Cargo publish 依赖条目。
///
/// 字段保持可选，由发布校验统一给出缺失字段提示，并在转换时归一化默认值。
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct CargoPublishDependency {
    /// 依赖包名。
    #[serde(default)]
    pub name: Option<String>,
    /// semver 版本约束。
    #[serde(default)]
    pub version_req: Option<String>,
    /// 启用的 feature 列表。
    #[serde(default)]
    pub features: Option<Vec<String>>,
    /// 是否可选依赖。
    #[serde(default)]
    pub optional: Option<bool>,
    /// 是否启用默认 features，缺省按 true 处理。
    #[serde(default, alias = "default-features")]
    pub default_features: Option<bool>,
    /// 目标平台条件。
    #[serde(default)]
    pub target: Option<String>,
    /// 依赖类型：normal、dev 或 build。
    #[serde(default)]
    pub kind: Option<String>,
    /// 依赖所在 registry。
    #[serde(default)]
    pub registry: Option<String>,
    /// Cargo.toml 中显式重命名后的依赖名。
    #[serde(default)]
    pub explicit_name_in_toml: Option<String>,
}

/// Cargo publish 徽章值：文本、列表、映射或其他标量。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CargoPublishBadgeValue {
    /// 文本值。
    Text(String),
    /// 列表值。
    List(Vec<CargoPublishBadgeValue>),
    /// 映射值。
    Map(std::collections::BTreeMap<String, CargoPublishBadgeValue>),
    /// 布尔、数值、null 等不参与 URL 检查的标量。
    Other,
}

impl<'de> Deserialize<'de> for CargoPublishBadgeValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct BadgeVisitor;

        impl<'de> serde::de::Visitor<'de> for BadgeVisitor {
            type Value = CargoPublishBadgeValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("任意 Cargo 徽章 JSON 值")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(CargoPublishBadgeValue::Text(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(CargoPublishBadgeValue::Text(value))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<CargoPublishBadgeValue>()? {
                    items.push(item);
                }
                Ok(CargoPublishBadgeValue::List(items))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut entries = std::collections::BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, CargoPublishBadgeValue>()? {
                    entries.insert(key, value);
                }
                Ok(CargoPublishBadgeValue::Map(entries))
            }

            fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(CargoPublishBadgeValue::Other)
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                CargoPublishBadgeValue::deserialize(deserializer)
            }
        }

        deserializer.deserialize_any(BadgeVisitor)
    }
}

/// Cargo publish 请求元数据。
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct CargoPublishMetadata {
    /// crate 名称。
    pub name: Option<String>,
    /// crate 版本号，Cargo 协议字段名为 vers。
    pub vers: Option<String>,
    /// 依赖数组。
    #[serde(default)]
    pub deps: Option<Vec<CargoPublishDependency>>,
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
    /// 徽章映射。
    #[serde(default)]
    pub badges: Option<std::collections::BTreeMap<String, CargoPublishBadgeValue>>,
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct CargoOwnerMutationRequest {
    /// 需要添加或删除的 owner 登录名。
    pub users: Vec<String>,
}

/// Cargo 用户响应。
///
/// 字段命名与既有 本仓库 `CargoUserResponse` 一致，统一 camelCase。
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

impl std::fmt::Debug for CargoUserResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CargoUserResponse")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("enabled", &self.enabled)
            .field("description", &self.description)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("last_used_at", &self.last_used_at)
            .finish()
    }
}

/// Cargo 用户创建请求。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
            dl:
                "https://cratestack.local/api/cargo/hosted/api/v1/crates/{crate}/{version}/download"
                    .to_owned(),
            api: "https://cratestack.local/api/cargo/hosted".to_owned(),
            auth_required: true,
        };
        let json = serde_json::to_string(&view).expect("序列化应成功");
        assert_eq!(
            json,
            "{\"dl\":\"https://cratestack.local/api/cargo/hosted/api/v1/crates/{crate}/{version}/download\",\"api\":\"https://cratestack.local/api/cargo/hosted\",\"auth-required\":true}"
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
