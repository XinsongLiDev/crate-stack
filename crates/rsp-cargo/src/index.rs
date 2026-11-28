//! Cargo sparse index 路径推导。
//!
//! 规则见 `docs/architecture/storage.md`：长度 1 → `1/{name}`，长度 2 → `2/{name}`，
//! 长度 3 → `3/{首字母}/{name}`，其余 → `{name[0..2]}/{name[2..4]}/{name}`。

/// 索引路径推导器。
#[derive(Debug, Clone, Copy, Default)]
pub struct CargoIndexPath;

impl CargoIndexPath {
    /// crate 名归一化为小写。
    pub fn normalize_crate_name(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    /// 由 crate 名推导 sparse index 相对路径。
    pub fn to_index_path(name: &str) -> String {
        let name = Self::normalize_crate_name(name);
        match name.len() {
            1 => format!("1/{name}"),
            2 => format!("2/{name}"),
            3 => format!("3/{}/{name}", &name[..1]),
            _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_char_crate_uses_1_prefix() {
        assert_eq!(CargoIndexPath::to_index_path("a"), "1/a");
    }

    #[test]
    fn two_char_crate_uses_2_prefix() {
        assert_eq!(CargoIndexPath::to_index_path("ab"), "2/ab");
    }

    #[test]
    fn three_char_crate_uses_3_prefix() {
        assert_eq!(CargoIndexPath::to_index_path("abc"), "3/a/abc");
    }

    #[test]
    fn longer_crate_splits_two_by_two() {
        assert_eq!(CargoIndexPath::to_index_path("serde"), "se/rd/serde");
    }

    #[test]
    fn name_is_lowercased() {
        assert_eq!(CargoIndexPath::to_index_path("Serde"), "se/rd/serde");
    }
}
