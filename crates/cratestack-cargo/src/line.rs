//! 由数据库实体构造 sparse index 行。
//!
//! 唯一入口是 [`to_index_line`]：`dependencies_json` 与 `features_json` 已按
//! index 行结构存储，因此这里只做反序列化与缺省归一。

use std::collections::BTreeMap;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::crate_version;

use crate::model::{CargoIndexDependency, CargoIndexLine};

/// 由版本实体构造 index 行。
pub fn to_index_line(entity: &crate_version::Model) -> Result<CargoIndexLine, AppError> {
    let features = read_features(&entity.features_json)?;
    let features2 = read_optional_features(entity.features2_json.as_deref())?;
    let name = match entity.crate_display_name.as_deref() {
        Some(value) if !value.trim().is_empty() => value.to_owned(),
        _ => entity.crate_name.clone(),
    };
    Ok(CargoIndexLine {
        name,
        vers: entity.crate_version.clone(),
        deps: read_dependencies(&entity.dependencies_json)?,
        cksum: entity.sha256.clone(),
        features,
        yanked: entity.yanked,
        links: entity.links.clone(),
        rust_version: entity.rust_version.clone(),
        v: features2.as_ref().map(|_| 2),
        features2,
        pubtime: entity.published_at.as_ref().map(format_pubtime),
    })
}

/// 把发布时间格式化为 sparse index 的 `pubtime`。
///
/// cargo 用 `strptime` 按 `%Y-%m-%dT%H:%M:%SZ` 解析该字段，必须输出字面量 `Z` 结尾的 UTC
/// 时间；RFC 3339 的 `+00:00` 偏移会让 cargo 整行解析失败并把该版本判为无效。
fn format_pubtime(value: &chrono::DateTime<chrono::FixedOffset>) -> String {
    value
        .with_timezone(&chrono::Utc)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// 反序列化依赖数组。
pub fn read_dependencies(json: &str) -> Result<Vec<CargoIndexDependency>, AppError> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(json).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportJsonInvalid,
            "Cargo index 依赖元数据无法读取",
        )
    })
}

/// 反序列化 features 映射，空白视为空映射。
pub fn read_features(json: &str) -> Result<BTreeMap<String, Vec<String>>, AppError> {
    Ok(read_optional_features(Some(json))?.unwrap_or_default())
}

/// 反序列化可空的 features2 映射。
pub fn read_optional_features(
    json: Option<&str>,
) -> Result<Option<BTreeMap<String, Vec<String>>>, AppError> {
    let Some(json) = json.filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    serde_json::from_str(json).map(Some).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportJsonInvalid,
            "Cargo index features 元数据无法读取",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cratestack_infra::entity::crate_version;

    fn entity(features2_json: Option<String>) -> crate_version::Model {
        crate_version::Model {
            id: 1,
            registry_code: "hosted".to_owned(),
            crate_name: "serde".to_owned(),
            crate_display_name: Some("Serde".to_owned()),
            crate_version: "1.0.0".to_owned(),
            semver_key: Some("1.0.0".to_owned()),
            dependencies_json: "[]".to_owned(),
            features_json: "{\"derive\":[]}".to_owned(),
            features2_json,
            links: None,
            rust_version: Some("1.88".to_owned()),
            description: None,
            license: None,
            license_file: None,
            readme: None,
            documentation: None,
            homepage: None,
            repository: None,
            keywords_json: None,
            categories_json: None,
            publisher: None,
            downloads: 0,
            last_downloaded_at: None,
            published_at: None,
            yanked: false,
            size_bytes: 10,
            sha256: "0".repeat(64),
            file_name: "serde-1.0.0.crate".to_owned(),
            storage_path: "cargo/hosted/serde-1.0.0.crate".to_owned(),
            source: 1,
            created_at: cratestack_common::time::now().fixed_offset(),
            updated_at: cratestack_common::time::now().fixed_offset(),
        }
    }

    #[test]
    fn display_name_wins_over_crate_name() {
        let line = to_index_line(&entity(None)).expect("应成功");
        assert_eq!(line.name, "Serde");
        assert_eq!(line.rust_version.as_deref(), Some("1.88"));
        assert_eq!(line.v, None);
    }

    #[test]
    fn features2_sets_schema_version_two() {
        let line = to_index_line(&entity(Some("{\"dep:\":[]}".to_owned()))).expect("应成功");
        assert_eq!(line.v, Some(2));
        assert!(line.features2.is_some());
    }

    #[test]
    fn blank_display_name_falls_back_to_crate_name() {
        let mut row = entity(None);
        row.crate_display_name = Some("  ".to_owned());
        let line = to_index_line(&row).expect("应成功");
        assert_eq!(line.name, "serde");
    }

    #[test]
    fn published_at_becomes_pubtime() {
        let mut row = entity(None);
        row.published_at = Some(
            chrono::DateTime::parse_from_rfc3339("2026-01-02T03:04:05Z")
                .expect("时间常量应合法")
                .fixed_offset(),
        );
        let line = to_index_line(&row).expect("应成功");
        let value = serde_json::to_value(&line).expect("应可序列化");
        assert_eq!(value["pubtime"], serde_json::json!("2026-01-02T03:04:05Z"));
    }

    #[test]
    fn malformed_dependencies_are_reported() {
        let error = read_dependencies("not-json").expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CargoExportJsonInvalid);
    }
}
