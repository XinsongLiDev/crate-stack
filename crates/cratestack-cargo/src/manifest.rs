//! crate 包内 Cargo.toml 元数据读取。
//!
//! CrateMetadataReader：解压 gzip + tar，取第一个以 /Cargo.toml 结尾的普通文件，
//! 解析 package 段、依赖与 features，产出可直接落库的元数据。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use cratestack_common::{AppError, ErrorCode};
use flate2::read::GzDecoder;
use toml::Value;

use crate::model::CargoIndexDependency;

/// Cargo.toml 最大允许字节数。
pub const MAX_CARGO_TOML_BYTES: u64 = 1024 * 1024;

/// crate 包内元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateMetadata {
    /// crate 名称，保留 Cargo.toml 中的原始大小写。
    pub name: String,
    /// crate 版本号。
    pub version: String,
    /// package.description。
    pub description: Option<String>,
    /// 依赖数组 JSON，结构为 sparse index 依赖。
    pub dependencies_json: String,
    /// features 映射 JSON。
    pub features_json: String,
    /// Cargo v2 特性映射（含 `dep:` 前缀的依赖激活项），JSON 字符串。
    pub features2_json: Option<String>,
    /// package.links。
    pub links: Option<String>,
    /// package.rust-version。
    pub rust_version: Option<String>,
    /// package.license，SPDX 表达式。
    pub license: Option<String>,
    /// package.license-file，相对包根的路径。
    pub license_file: Option<String>,
    /// package.readme，相对包根的路径；`true` 归一为 README.md。
    pub readme: Option<String>,
    /// package.documentation。
    pub documentation: Option<String>,
    /// package.homepage。
    pub homepage: Option<String>,
    /// package.repository。
    pub repository: Option<String>,
    /// package.keywords 的 JSON 数组。
    pub keywords_json: Option<String>,
    /// package.categories 的 JSON 数组。
    pub categories_json: Option<String>,
}

/// 读取 crate 包内的 Cargo.toml 元数据。
pub fn read_metadata(crate_path: &Path) -> Result<CrateMetadata, AppError> {
    let manifest = read_manifest_text(crate_path)?;
    parse_manifest(&manifest)
}

/// 解压 crate 包并读取 Cargo.toml 文本。
fn read_manifest_text(crate_path: &Path) -> Result<String, AppError> {
    let file = File::open(crate_path).map_err(|error| {
        tracing::error!(error = %error, "打开 crate 包失败");
        AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "crate 包内未找到 Cargo.toml",
        )
        .with_source(error)
    })?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|error| {
        tracing::error!(error = %error, "读取 crate 包目录失败");
        AppError::with_message(
            ErrorCode::CargoRepositoryZipMissingEntry,
            "crate 包内未找到 Cargo.toml",
        )
        .with_source(error)
    })?;
    for entry in entries {
        let mut entry = match entry {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(error = %error, "跳过无法读取的 crate 包条目");
                continue;
            }
        };
        let path = match entry.path() {
            Ok(value) => value.to_string_lossy().replace('\\', "/"),
            Err(_) => continue,
        };
        if !path.ends_with("/Cargo.toml") {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let declared = entry.header().size().unwrap_or(0);
        if declared > MAX_CARGO_TOML_BYTES {
            return Err(AppError::with_message(
                ErrorCode::CargoExportRegistryLimitExceeded,
                "Cargo.toml 过大",
            ));
        }
        let mut buffer = Vec::new();
        let read = entry
            .by_ref()
            .take(MAX_CARGO_TOML_BYTES + 1)
            .read_to_end(&mut buffer)
            .map_err(|error| {
                tracing::error!(error = %error, "读取 Cargo.toml 失败");
                AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "Cargo.toml 解析失败")
                    .with_source(error)
            })?;
        if u64::try_from(read).unwrap_or(u64::MAX) > MAX_CARGO_TOML_BYTES {
            return Err(AppError::with_message(
                ErrorCode::CargoExportRegistryLimitExceeded,
                "Cargo.toml 过大",
            ));
        }
        return String::from_utf8(buffer).map_err(|error| {
            AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "Cargo.toml 解析失败")
                .with_source(error)
        });
    }
    Err(AppError::with_message(
        ErrorCode::CargoRepositoryZipMissingEntry,
        "crate 包内未找到 Cargo.toml",
    ))
}

/// 解析 Cargo.toml 文本。
pub fn parse_manifest(text: &str) -> Result<CrateMetadata, AppError> {
    let document: Value = toml::from_str(text).map_err(|error| {
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "Cargo.toml 解析失败")
            .with_source(error)
    })?;
    let package = document
        .get("package")
        .and_then(Value::as_table)
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "Cargo.toml 缺少 package 配置",
            )
        })?;
    let name = package
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(package_invalid)?;
    let version = package
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(package_invalid)?;
    let version = crate::version::validate(version)?.to_owned();
    let dependencies = read_dependencies(&document);
    let features = read_features(&document);
    let features2 = read_features2(&document);
    let keywords = read_string_list(package.get("keywords"));
    let categories = read_string_list(package.get("categories"));
    Ok(CrateMetadata {
        name: name.to_owned(),
        version,
        description: normalize_optional(package.get("description").and_then(Value::as_str)),
        dependencies_json: write_json(&dependencies)?,
        features_json: write_json(&features)?,
        features2_json: if features2.is_empty() {
            None
        } else {
            Some(write_json(&features2)?)
        },
        links: normalize_optional(package.get("links").and_then(Value::as_str)),
        rust_version: normalize_optional(package.get("rust-version").and_then(Value::as_str)),
        license: normalize_optional(package.get("license").and_then(Value::as_str)),
        license_file: normalize_optional(package.get("license-file").and_then(Value::as_str)),
        readme: readme_path(package.get("readme")),
        documentation: normalize_optional(package.get("documentation").and_then(Value::as_str)),
        homepage: normalize_optional(package.get("homepage").and_then(Value::as_str)),
        repository: normalize_optional(package.get("repository").and_then(Value::as_str)),
        keywords_json: read_optional_list_json(&keywords)?,
        categories_json: read_optional_list_json(&categories)?,
    })
}

/// 读取 package.readme：字符串取原值，`true` 归一为 README.md，`false` 与缺省为 None。
fn readme_path(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => normalize_optional(Some(text.as_str())),
        Some(Value::Boolean(true)) => Some("README.md".to_owned()),
        _ => None,
    }
}

/// 读取字符串数组字段（keywords / categories），忽略非字符串条目。
fn read_string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 空列表返回 None，避免落库无意义的 `[]`。
fn read_optional_list_json(items: &[String]) -> Result<Option<String>, AppError> {
    if items.is_empty() {
        return Ok(None);
    }
    write_json(&items).map(Some)
}

/// 读取全部依赖：普通、dev、build 以及 target 下的三张表。
fn read_dependencies(document: &Value) -> Vec<CargoIndexDependency> {
    let mut dependencies = Vec::new();
    collect_dependencies(document, None, &mut dependencies);
    if let Some(targets) = document.get("target").and_then(Value::as_table) {
        for (target, table) in targets {
            if table.as_table().is_none() {
                continue;
            }
            collect_dependencies(table, Some(target), &mut dependencies);
        }
    }
    dependencies
}

/// 读取单个表下的三类依赖。
fn collect_dependencies(
    table: &Value,
    target: Option<&str>,
    dependencies: &mut Vec<CargoIndexDependency>,
) {
    for (key, kind) in [
        ("dependencies", "normal"),
        ("dev-dependencies", "dev"),
        ("build-dependencies", "build"),
    ] {
        let Some(entries) = table.get(key).and_then(Value::as_table) else {
            continue;
        };
        for (name, value) in entries {
            if let Some(dependency) = dependency_of(name, value, target, kind) {
                dependencies.push(dependency);
            }
        }
    }
}

/// 将单个依赖声明转换为 index 依赖；path 与 git 依赖直接跳过。
fn dependency_of(
    name: &str,
    value: &Value,
    target: Option<&str>,
    kind: &str,
) -> Option<CargoIndexDependency> {
    let target = target.map(str::to_owned);
    match value {
        Value::String(requirement) => Some(CargoIndexDependency {
            name: name.to_owned(),
            req: requirement.clone(),
            features: Vec::new(),
            optional: false,
            default_features: true,
            target,
            kind: kind.to_owned(),
            registry: None,
            package: None,
        }),
        Value::Table(table) => {
            let requirement = table.get("version").and_then(Value::as_str)?;
            Some(CargoIndexDependency {
                name: name.to_owned(),
                req: requirement.to_owned(),
                features: string_array(table.get("features")),
                optional: table
                    .get("optional")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                default_features: table
                    .get("default-features")
                    .or_else(|| table.get("default_features"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                target,
                kind: kind.to_owned(),
                registry: table
                    .get("registry")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                package: table
                    .get("package")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        }
        _ => None,
    }
}

/// 读取 [features] 中值为数组的键。
fn read_features(document: &Value) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut features = std::collections::BTreeMap::new();
    let Some(table) = document.get("features").and_then(Value::as_table) else {
        return features;
    };
    for (key, value) in table {
        if value.as_array().is_none() {
            continue;
        }
        features.insert(key.clone(), string_array(Some(value)));
    }
    features
}

/// 读取 [features] 中含 `dep:` 项的键作为 Cargo v2 特性映射。
fn read_features2(document: &Value) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut features2 = std::collections::BTreeMap::new();
    let Some(table) = document.get("features").and_then(Value::as_table) else {
        return features2;
    };
    for (key, value) in table {
        let Some(items) = value.as_array() else {
            continue;
        };
        if items
            .iter()
            .filter_map(Value::as_str)
            .any(|item| item.starts_with("dep:"))
        {
            features2.insert(key.clone(), string_array(Some(value)));
        }
    }
    features2
}

/// 只保留数组中的字符串元素。
fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 序列化为 JSON，失败时返回元数据序列化错误。
fn write_json<T: serde::Serialize>(value: &T) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo.toml 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// 空白字符串归一为 None。
fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// package 缺少 name 或 version 的统一错误。
fn package_invalid() -> AppError {
    AppError::with_message(
        ErrorCode::CargoExportFileNameInvalid,
        "Cargo.toml 缺少 package.name 或 package.version",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
[package]
name = "Demo-Crate"
version = "1.2.3"
description = "示例 crate"
links = "demo"
rust-version = "1.88"

[dependencies]
serde = { version = "1", features = ["derive"], optional = true }
log = "0.4"

[dev-dependencies]
tempfile = "3"

[build-dependencies]
cc = { version = "1", default-features = false }

[target.'cfg(unix)'.dependencies]
libc = "0.2"

[features]
default = ["serde"]
extra = []
"#;

    #[test]
    fn manifest_extracts_package_and_dependencies() {
        let metadata = parse_manifest(MANIFEST).expect("应解析成功");
        assert_eq!(metadata.name, "Demo-Crate");
        assert_eq!(metadata.version, "1.2.3");
        assert_eq!(metadata.description.as_deref(), Some("示例 crate"));
        assert_eq!(metadata.links.as_deref(), Some("demo"));
        assert_eq!(metadata.rust_version.as_deref(), Some("1.88"));
        assert!(
            metadata.features2_json.is_none(),
            "无 dep: 项时 features2 应为空"
        );
        let dependencies: Vec<CargoIndexDependency> =
            serde_json::from_str(&metadata.dependencies_json).expect("应可解析");
        assert_eq!(dependencies.len(), 5);
        let serde = dependencies
            .iter()
            .find(|item| item.name == "serde")
            .expect("应包含 serde");
        assert!(serde.optional);
        assert_eq!(serde.features, vec!["derive".to_owned()]);
        let cc = dependencies
            .iter()
            .find(|item| item.name == "cc")
            .expect("应包含 cc");
        assert_eq!(cc.kind, "build");
        assert!(!cc.default_features);
        let libc = dependencies
            .iter()
            .find(|item| item.name == "libc")
            .expect("应包含 libc");
        assert_eq!(libc.target.as_deref(), Some("cfg(unix)"));
    }

    #[test]
    fn manifest_features_are_captured() {
        let metadata = parse_manifest(MANIFEST).expect("应解析成功");
        let features: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(&metadata.features_json).expect("应可解析");
        assert_eq!(features.get("default"), Some(&vec!["serde".to_owned()]));
    }

    #[test]
    fn manifest_captures_features2_with_dep_prefix() {
        let text = r#"
[package]
name = "demo"
version = "1.0.0"

[features]
default = ["std"]
std = []
extra = ["dep:serde", "std"]
"#;
        let metadata = parse_manifest(text).expect("应解析成功");
        let features: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(metadata.features_json.as_str()).expect("应可解析");
        assert_eq!(
            features.get("extra"),
            Some(&vec!["dep:serde".to_owned(), "std".to_owned()])
        );
        let features2: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(metadata.features2_json.as_deref().expect("应含 features2"))
                .expect("应可解析");
        assert_eq!(features2.len(), 1);
        assert_eq!(
            features2.get("extra"),
            Some(&vec!["dep:serde".to_owned(), "std".to_owned()])
        );
        assert!(!features2.contains_key("default"));
    }

    #[test]
    fn manifest_without_package_is_rejected() {
        let error = parse_manifest("[dependencies]\nlog = \"0.4\"\n").expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoRepositoryZipMissingEntry);
    }

    #[test]
    fn manifest_with_invalid_version_is_rejected() {
        let text = "[package]\nname = \"demo\"\nversion = \"1\"\n";
        let error = parse_manifest(text).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn manifest_captures_presentation_metadata() {
        let text = r#"
[package]
name = "demo"
version = "1.0.0"
license = "MIT OR Apache-2.0"
license-file = "LICENSE"
readme = true
documentation = "https://docs.rs/demo"
homepage = "https://example.com/demo"
repository = "https://example.com/demo.git"
keywords = ["demo", "sample"]
categories = ["development-tools"]
"#;
        let metadata = parse_manifest(text).expect("应解析成功");
        assert_eq!(metadata.license.as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(metadata.license_file.as_deref(), Some("LICENSE"));
        assert_eq!(metadata.readme.as_deref(), Some("README.md"));
        assert_eq!(
            metadata.documentation.as_deref(),
            Some("https://docs.rs/demo")
        );
        assert_eq!(
            metadata.homepage.as_deref(),
            Some("https://example.com/demo")
        );
        assert_eq!(
            metadata.repository.as_deref(),
            Some("https://example.com/demo.git")
        );
        assert_eq!(
            metadata.keywords_json.as_deref(),
            Some(r#"["demo","sample"]"#)
        );
        assert_eq!(
            metadata.categories_json.as_deref(),
            Some(r#"["development-tools"]"#)
        );
    }

    #[test]
    fn manifest_without_metadata_leaves_them_empty() {
        let text = "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n";
        let metadata = parse_manifest(text).expect("应解析成功");
        assert!(metadata.license.is_none());
        assert!(metadata.readme.is_none());
        assert!(metadata.keywords_json.is_none());
        assert!(metadata.categories_json.is_none());
    }

    #[test]
    fn path_dependency_is_skipped() {
        let text = "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n\n[dependencies]\nlocal = { path = \"../local\" }\n";
        let metadata = parse_manifest(text).expect("应解析成功");
        assert_eq!(metadata.dependencies_json, "[]");
    }
}
