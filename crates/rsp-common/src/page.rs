//! 分页参数规整。
//!
//! 分页查询统一在服务层调用，避免无上限的 `size`（参见 PageQuery）：所有管理端分页接口必须在服务层调用，避免无上限的 `size`。

/// 管理端默认分页上限。
pub const DEFAULT_MAX_SIZE: u64 = 100;

/// rustup 明细列表分页上限。
pub const RUSTUP_DETAIL_MAX_SIZE: u64 = 200;

/// 低频版本目录分页上限。
pub const CATALOG_MAX_SIZE: u64 = 500;

/// 规整页码，最小为 1。
pub fn normalize_page(page: u64) -> u64 {
    page.max(1)
}

/// 按默认上限规整每页数量。
pub fn normalize_size(size: u64) -> u64 {
    normalize_size_with(size, DEFAULT_MAX_SIZE)
}

/// 按指定上限规整每页数量。
pub fn normalize_size_with(size: u64, max_size: u64) -> u64 {
    size.max(1).min(max_size.max(1))
}

/// 规整可选整数上限参数，`None` 时取默认值。
pub fn normalize_limit(value: Option<i64>, default_value: i64, max_value: i64) -> i64 {
    let actual = value.unwrap_or(default_value);
    actual.max(1).min(max_value.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_at_least_one() {
        assert_eq!(normalize_page(0), 1);
        assert_eq!(normalize_page(7), 7);
    }

    #[test]
    fn size_is_clamped_to_default_max() {
        assert_eq!(normalize_size(0), 1);
        assert_eq!(normalize_size(20), 20);
        assert_eq!(normalize_size(10_000), DEFAULT_MAX_SIZE);
    }

    #[test]
    fn size_honours_custom_max() {
        assert_eq!(
            normalize_size_with(1_000, RUSTUP_DETAIL_MAX_SIZE),
            RUSTUP_DETAIL_MAX_SIZE
        );
        assert_eq!(normalize_size_with(1_000, 0), 1);
    }

    #[test]
    fn limit_uses_default_and_clamps() {
        assert_eq!(normalize_limit(None, 20, 100), 20);
        assert_eq!(normalize_limit(Some(0), 20, 100), 1);
        assert_eq!(normalize_limit(Some(500), 20, 100), 100);
    }
}
