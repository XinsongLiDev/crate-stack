//! publish 元数据校验辅助：依赖/features 序列化与发布警告计算。

use cratestack_common::{AppError, ErrorCode};

use crate::model::{
    CargoIndexDependency, CargoPublishBadgeValue, CargoPublishDependency, CargoPublishMetadata,
    CargoPublishWarningsResponse,
};

/// 计算发布警告：非法 category 与非 https 徽章。
pub fn publish_warnings(metadata: &CargoPublishMetadata) -> CargoPublishWarningsResponse {
    let mut invalid_categories = Vec::new();
    if let Some(categories) = metadata.categories.as_ref() {
        for category in categories {
            let normalized = category.trim().to_ascii_lowercase();
            if normalized.is_empty() {
                continue;
            }
            if !KNOWN_CATEGORIES.contains(&normalized.as_str()) {
                invalid_categories.push(category.clone());
            }
        }
    }
    let mut invalid_badges = Vec::new();
    if let Some(badges) = metadata.badges.as_ref() {
        for badge in badges.values() {
            for url in badge_urls(badge) {
                if !url.starts_with("https://") {
                    invalid_badges.push(url);
                }
            }
        }
    }
    CargoPublishWarningsResponse {
        invalid_categories,
        invalid_badges,
        other: Vec::new(),
    }
}

/// 收集徽章中的 URL，仅保留含 :// 的字符串。
fn badge_urls(value: &CargoPublishBadgeValue) -> Vec<String> {
    let mut urls = Vec::new();
    collect_badge_urls(value, &mut urls);
    urls
}

/// 递归收集徽章值中的 URL。
fn collect_badge_urls(value: &CargoPublishBadgeValue, urls: &mut Vec<String>) {
    match value {
        CargoPublishBadgeValue::Text(text) => {
            let trimmed = text.trim();
            if trimmed.contains("://") {
                urls.push(trimmed.to_owned());
            }
        }
        CargoPublishBadgeValue::List(items) => {
            for item in items {
                collect_badge_urls(item, urls);
            }
        }
        CargoPublishBadgeValue::Map(map) => {
            for field in BADGE_URL_FIELDS {
                if let Some(value) = map.get(*field) {
                    collect_badge_urls(value, urls);
                }
            }
        }
        CargoPublishBadgeValue::Other => {}
    }
}

/// 将 publish 依赖数组转换为 index 依赖 JSON。
pub fn dependencies_json(metadata: &CargoPublishMetadata) -> Result<String, AppError> {
    let mut dependencies = Vec::new();
    if let Some(items) = metadata.deps.as_ref() {
        for item in items {
            dependencies.push(to_index_dependency(item)?);
        }
    }
    serde_json::to_string(&dependencies).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// features 序列化，None 视为空映射。
pub fn features_json(metadata: &CargoPublishMetadata) -> Result<String, AppError> {
    let empty = std::collections::BTreeMap::new();
    let features = metadata.features.as_ref().unwrap_or(&empty);
    serde_json::to_string(features).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// features2 序列化，None 或空映射返回 None。
pub fn features2_json(metadata: &CargoPublishMetadata) -> Result<Option<String>, AppError> {
    let Some(features2) = metadata.features2.as_ref() else {
        return Ok(None);
    };
    if features2.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(features2).map(Some).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// 单个 publish 依赖转 index 依赖。
fn to_index_dependency(item: &CargoPublishDependency) -> Result<CargoIndexDependency, AppError> {
    let features = item.features.clone().unwrap_or_default();
    // 官方索引协议里 default_features 缺省为 true；缺省写成 false 会让
    // default-features = false 的语义反转，下游会多启用一批默认特性。
    let default_features = item.default_features.unwrap_or(true);
    let original_name = required_text(item.name.as_deref(), "name")?;
    let explicit_name = optional_text(item.explicit_name_in_toml.as_deref());
    let (name, package) = match explicit_name {
        Some(explicit) => (explicit, Some(original_name)),
        None => (original_name, None),
    };
    Ok(CargoIndexDependency {
        name,
        req: required_text(item.version_req.as_deref(), "version_req")?,
        features,
        optional: item.optional.unwrap_or(false),
        default_features,
        target: optional_text(item.target.as_deref()),
        kind: normalize_dependency_kind(optional_text(item.kind.as_deref()))?,
        registry: optional_text(item.registry.as_deref()),
        package,
    })
}

/// 必填文本字段，缺失或空白报错。
fn required_text(value: Option<&str>, field: &str) -> Result<String, AppError> {
    optional_text(value).ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("Cargo publish 依赖字段缺失: {field}"),
        )
    })
}

/// 可选文本字段，缺失、null 或空白返回 None。
fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 依赖类型归一，仅接受 normal/dev/build。
fn normalize_dependency_kind(kind: Option<String>) -> Result<String, AppError> {
    let Some(kind) = kind else {
        return Ok("normal".to_owned());
    };
    match kind.as_str() {
        "dev" | "build" | "normal" => Ok(kind),
        _ => Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
    }
}

/// 徽章中可能承载 URL 的字段，顺序。
const BADGE_URL_FIELDS: &[&str] = &["badge", "url", "link", "repository", "homepage"];

/// crates.io 内置分类快照。
const KNOWN_CATEGORIES: &[&str] = &[
    "accessibility",
    "aerospace",
    "algorithms",
    "api-bindings",
    "artificial-intelligence",
    "asynchronous",
    "authentication",
    "automotive",
    "caching",
    "command-line-interface",
    "command-line-utilities",
    "compilers",
    "compression",
    "computer-vision",
    "concurrency",
    "config",
    "cryptography",
    "data-structures",
    "database",
    "database-implementations",
    "date-and-time",
    "development-tools",
    "email",
    "embedded",
    "emulators",
    "encoding",
    "external-ffi-bindings",
    "filesystem",
    "finance",
    "game-development",
    "game-engines",
    "games",
    "graphics",
    "gui",
    "hardware-support",
    "internationalization",
    "localization",
    "mathematics",
    "memory-management",
    "multimedia",
    "network-programming",
    "no-std",
    "os",
    "parser-implementations",
    "parsing",
    "rendering",
    "rust-patterns",
    "science",
    "security",
    "simulation",
    "template-engine",
    "text-editors",
    "text-processing",
    "value-formatting",
    "virtualization",
    "visualization",
    "wasm",
    "web-programming",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_conversion_renames_explicit_package() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![CargoPublishDependency {
                name: Some("serde".to_owned()),
                version_req: Some("^1".to_owned()),
                features: Some(vec!["derive".to_owned()]),
                optional: Some(true),
                default_features: Some(true),
                kind: Some("normal".to_owned()),
                explicit_name_in_toml: Some("serde_alias".to_owned()),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let json = dependencies_json(&metadata).expect("应成功");
        let dependencies: Vec<CargoIndexDependency> =
            serde_json::from_str(&json).expect("应可解析");
        assert_eq!(dependencies[0].name, "serde_alias");
        assert_eq!(dependencies[0].package.as_deref(), Some("serde"));
    }

    #[test]
    fn dependency_default_features_defaults_to_true() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![CargoPublishDependency {
                name: Some("serde".to_owned()),
                version_req: Some("^1".to_owned()),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let json = dependencies_json(&metadata).expect("应成功");
        let dependencies: Vec<CargoIndexDependency> =
            serde_json::from_str(&json).expect("应可解析");
        assert!(dependencies[0].default_features);
    }

    #[test]
    fn missing_dependency_field_is_reported() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![CargoPublishDependency {
                version_req: Some("^1".to_owned()),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let error = dependencies_json(&metadata).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn warnings_flag_unknown_categories_and_insecure_badges() {
        let metadata = CargoPublishMetadata {
            categories: Some(vec![
                "web-programming".to_owned(),
                "not-a-category".to_owned(),
            ]),
            badges: Some(std::collections::BTreeMap::from([(
                "maintenance".to_owned(),
                CargoPublishBadgeValue::Map(std::collections::BTreeMap::from([(
                    "url".to_owned(),
                    CargoPublishBadgeValue::Text("http://img.example/badge.svg".to_owned()),
                )])),
            )])),
            ..Default::default()
        };
        let warnings = publish_warnings(&metadata);
        assert_eq!(
            warnings.invalid_categories,
            vec!["not-a-category".to_owned()]
        );
        assert_eq!(
            warnings.invalid_badges,
            vec!["http://img.example/badge.svg".to_owned()]
        );
        assert!(warnings.other.is_empty());
    }
}
