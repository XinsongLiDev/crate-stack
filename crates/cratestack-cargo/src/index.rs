//! Cargo sparse index 路径推导与 crate 名校验。
//!
//! 规则见 `docs/architecture/storage.md`：长度 1 → `1/{name}`，长度 2 → `2/{name}`，
//! 长度 3 → `3/{首字母}/{name}`，其余 → `{name[0..2]}/{name[2..4]}/{name}`。

use cratestack_common::{AppError, ErrorCode, validate_path_segment};

/// crate 名称最大长度。
pub const CRATE_NAME_MAX_LEN: usize = 64;

/// 索引路径推导与解析。
#[derive(Debug, Clone, Copy, Default)]
pub struct CargoIndexPath;

impl CargoIndexPath {
    /// crate 名归一化为小写。
    pub fn normalize_crate_name(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    /// 由 crate 名推导 sparse index 相对路径。
    ///
    /// 先按 crate 名规则校验并归一化，避免空串或非 ASCII 名称在按字节切片时 panic。
    pub fn to_index_path(name: &str) -> Result<String, AppError> {
        let name = Self::parse_crate_name(name)?;
        match name.len() {
            1 => Ok(format!("1/{name}")),
            2 => Ok(format!("2/{name}")),
            3 => Ok(format!("3/{}/{name}", &name[..1])),
            _ => Ok(format!("{}/{}/{name}", &name[..2], &name[2..4])),
        }
    }

    /// 校验并归一化 crate 展示名：保留大小写，只做合法性检查。
    pub fn normalize_crate_display_name(name: &str) -> Result<String, AppError> {
        if name.trim().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "crate 名称不能为空",
            ));
        }
        let normalized = name.trim();
        if normalized.len() > CRATE_NAME_MAX_LEN
            || !normalized
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "crate 名称最长 64 个字符，且只能包含 ASCII 字母、数字、下划线和连字符",
            ));
        }
        validate_path_segment(normalized).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("crate 名称不合法: {error}"),
            )
            .with_source(error)
        })?;
        Ok(normalized.to_owned())
    }

    /// 校验并归一化 crate 名（小写）。
    pub fn parse_crate_name(name: &str) -> Result<String, AppError> {
        Self::normalize_crate_display_name(name).map(|value| value.to_ascii_lowercase())
    }

    /// 由 sparse index 路径反解 crate 名，同时校验路径规范形。
    pub fn crate_name_from_path(path: &str) -> Result<String, AppError> {
        if path.trim().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo index 路径不能为空",
            ));
        }
        let normalized = normalize_index_path(path)?;
        if normalized.starts_with("..") || normalized.contains("/../") || normalized.contains("//")
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo index 路径不合法",
            ));
        }
        let name = match normalized.rsplit_once('/') {
            Some((_, name)) => name,
            None => normalized.as_str(),
        };
        if name.trim().is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo index 路径缺少 crate 名称",
            ));
        }
        let crate_name = Self::parse_crate_name(name)?;
        if Self::to_index_path(&crate_name)? != normalized {
            return Err(AppError::new(ErrorCode::CargoIndexPathMismatch));
        }
        Ok(crate_name)
    }
}

/// 归一化索引路径：反斜杠转正斜杠，去掉 `.` 段与首尾斜杠。
fn normalize_index_path(path: &str) -> Result<String, AppError> {
    let unified = path.trim().replace('\\', "/");
    let mut segments: Vec<&str> = Vec::new();
    for segment in unified.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportFileNameInvalid,
                    "Cargo index 路径不能包含上级目录引用",
                ));
            }
            other => {
                validate_path_segment(other).map_err(|error| {
                    AppError::with_message(
                        ErrorCode::CargoExportFileNameInvalid,
                        format!("Cargo index 路径不合法: {error}"),
                    )
                    .with_source(error)
                })?;
                segments.push(other);
            }
        }
    }
    if segments.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo index 路径不能为空",
        ));
    }
    Ok(segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_char_crate_uses_1_prefix() {
        assert_eq!(
            CargoIndexPath::to_index_path("a").expect("合法 crate 名"),
            "1/a"
        );
    }

    #[test]
    fn two_char_crate_uses_2_prefix() {
        assert_eq!(
            CargoIndexPath::to_index_path("ab").expect("合法 crate 名"),
            "2/ab"
        );
    }

    #[test]
    fn three_char_crate_uses_3_prefix() {
        assert_eq!(
            CargoIndexPath::to_index_path("abc").expect("合法 crate 名"),
            "3/a/abc"
        );
    }

    #[test]
    fn longer_crate_splits_two_by_two() {
        assert_eq!(
            CargoIndexPath::to_index_path("serde").expect("合法 crate 名"),
            "se/rd/serde"
        );
    }

    #[test]
    fn name_is_lowercased() {
        assert_eq!(
            CargoIndexPath::to_index_path("Serde").expect("合法 crate 名"),
            "se/rd/serde"
        );
    }

    #[test]
    fn path_round_trips_to_crate_name() {
        let crate_name = CargoIndexPath::crate_name_from_path("se/rd/serde").expect("应解析成功");
        assert_eq!(crate_name, "serde");
    }

    #[test]
    fn path_with_leading_slash_is_accepted() {
        let crate_name = CargoIndexPath::crate_name_from_path("/se/rd/serde").expect("应解析成功");
        assert_eq!(crate_name, "serde");
    }

    #[test]
    fn mismatched_path_is_rejected() {
        let error = CargoIndexPath::crate_name_from_path("ser/de/serde").expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoIndexPathMismatch);
    }

    #[test]
    fn parent_directory_reference_is_rejected() {
        let error = CargoIndexPath::crate_name_from_path("../se/rd/serde").expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn invalid_crate_name_is_rejected() {
        let error = CargoIndexPath::parse_crate_name("serde!").expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn overlong_crate_name_is_rejected() {
        let name = "a".repeat(65);
        let error = CargoIndexPath::parse_crate_name(&name).expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn to_index_path_rejects_empty_and_non_ascii_names() {
        for name in ["", "   ", "依赖", "..", "a/b"] {
            let error = CargoIndexPath::to_index_path(name).expect_err("应拒绝");
            assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        }
    }
}
