//! crate 版本 SemVer 校验与排序。
//!
//! `CargoSemverValidator` / `CargoVersionOrdering` 语义：
//! 只接受完整三段式 SemVer；版本唯一性忽略 build metadata。

use std::cmp::Ordering;

use cratestack_common::{AppError, ErrorCode};
use semver::Version;

/// 校验版本号，成功返回原字符串切片。
pub fn validate(version: &str) -> Result<&str, AppError> {
    if version.trim().is_empty() {
        return Err(invalid_version());
    }
    Version::parse(version).map_err(|_| invalid_version())?;
    Ok(version)
}

/// 版本唯一性键：去掉 `+build` 部分。
pub fn uniqueness_key(version: &str) -> Result<String, AppError> {
    let validated = validate(version)?;
    Ok(match validated.split_once('+') {
        Some((core, _)) => core.to_owned(),
        None => validated.to_owned(),
    })
}

/// 按 SemVer 升序比较；无法解析的版本排在可解析版本之前。
pub fn compare_ascending(left: &str, right: &str) -> Ordering {
    let left_normalized = normalize(left);
    let right_normalized = normalize(right);
    match (left_normalized, right_normalized) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => {
            let left_version = Version::parse(left);
            let right_version = Version::parse(right);
            match (left_version, right_version) {
                (Ok(left_version), Ok(right_version)) => left_version
                    .cmp(&right_version)
                    .then_with(|| compare_ignore_case(left, right)),
                (Ok(_), Err(_)) => Ordering::Greater,
                (Err(_), Ok(_)) => Ordering::Less,
                (Err(_), Err(_)) => compare_ignore_case(left, right),
            }
        }
    }
}

/// 按 SemVer 降序比较。
pub fn compare_descending(left: &str, right: &str) -> Ordering {
    compare_ascending(right, left)
}

/// registry 输出排序：yanked 升序 → 版本降序 → 版本忽略大小写升序。
pub fn compare_for_registry_output(
    left_yanked: bool,
    left_version: &str,
    right_yanked: bool,
    right_version: &str,
) -> Ordering {
    left_yanked
        .cmp(&right_yanked)
        .then_with(|| compare_descending(left_version, right_version))
        .then_with(|| compare_ignore_case(left_version, right_version))
}

/// 版本字符串归一化：空白视为无值。
fn normalize(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// ASCII 忽略大小写比较，等价 `String.CASE_INSENSITIVE_ORDER`。
fn compare_ignore_case(left: &str, right: &str) -> Ordering {
    left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase())
}

fn invalid_version() -> AppError {
    AppError::new(ErrorCode::CargoExportFileNameInvalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incomplete_versions() {
        assert!(validate("1.0").is_err());
        assert!(validate("").is_err());
        assert!(validate("01.0.0").is_err());
    }

    #[test]
    fn rejects_prerelease_numeric_leading_zero() {
        let error = validate("1.0.0-01").expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn accepts_prerelease_and_build_metadata() {
        assert!(validate("1.0.0-alpha.1+build.5").is_ok());
    }

    #[test]
    fn uniqueness_key_drops_build_metadata() {
        assert_eq!(
            uniqueness_key("1.0.7+extra").expect("应成功"),
            "1.0.7".to_owned()
        );
        assert_eq!(uniqueness_key("1.0.7").expect("应成功"), "1.0.7");
    }

    #[test]
    fn ascending_compares_semver_not_text() {
        assert_eq!(compare_ascending("1.0.0", "1.0.1"), Ordering::Less);
        assert_eq!(compare_ascending("1.10.0", "1.9.0"), Ordering::Greater);
        assert_eq!(compare_ascending("1.0.0-alpha", "1.0.0"), Ordering::Less);
    }

    #[test]
    fn unparseable_versions_sort_before_parseable() {
        assert_eq!(compare_ascending("garbage", "1.0.0"), Ordering::Less);
        assert_eq!(compare_ascending("1.0.0", "garbage"), Ordering::Greater);
    }

    #[test]
    fn registry_output_puts_yanked_last_and_versions_descending() {
        let mut rows = vec![(true, "1.0.0"), (false, "1.0.0"), (false, "1.2.0")];
        rows.sort_by(|left, right| compare_for_registry_output(left.0, left.1, right.0, right.1));
        assert_eq!(
            rows,
            vec![(false, "1.2.0"), (false, "1.0.0"), (true, "1.0.0")]
        );
    }
}
