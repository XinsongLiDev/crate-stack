//! 分页参数与响应外壳的性质测试。
//!
//! 仓库不引入外部测试依赖（离线环境下 proptest 无法安装），这里用**穷举小定义域**
//! 代替随机采样：断言对定义域内每一个取值都成立，比随机抽样更强，且完全确定。

use cratestack_common::page::{
    CATALOG_MAX_SIZE, DEFAULT_MAX_SIZE, RUSTUP_DETAIL_MAX_SIZE, normalize_limit, normalize_page,
    normalize_size, normalize_size_with,
};
use cratestack_common::{ApiResult, CODE_OK, MESSAGE_OK, PageResult};

/// 三档分页上限再加上 0（上限为 0 时必须退化为 1，不允许出现 0 条/页）。
const MAX_SIZE_CANDIDATES: [u64; 4] = [0, 1, RUSTUP_DETAIL_MAX_SIZE, CATALOG_MAX_SIZE];

#[test]
fn page_number_never_below_one_and_is_idempotent() {
    for page in 0..=64_u64 {
        let normalized = normalize_page(page);
        assert_eq!(normalized, page.max(1));
        assert_eq!(normalize_page(normalized), normalized);
    }
}

#[test]
fn page_size_is_clamped_into_one_and_max() {
    for size in 0..=512_u64 {
        let normalized = normalize_size(size);
        assert!((1..=DEFAULT_MAX_SIZE).contains(&normalized));
        assert_eq!(normalize_size(normalized), normalized);
    }
    for max_size in MAX_SIZE_CANDIDATES {
        for size in 0..=512_u64 {
            let normalized = normalize_size_with(size, max_size);
            assert!((1..=max_size.max(1)).contains(&normalized));
            assert_eq!(normalize_size_with(normalized, max_size), normalized);
        }
    }
}

#[test]
fn limit_falls_back_to_default_then_clamps() {
    for default_value in [0_i64, 1, 20, 500] {
        for max_value in [0_i64, 1, 100, 1000] {
            for value in (0..=600_i64).map(Some).chain(std::iter::once(None)) {
                let normalized = normalize_limit(value, default_value, max_value);
                assert!((1..=max_value.max(1)).contains(&normalized));
                assert_eq!(
                    normalize_limit(Some(normalized), default_value, max_value),
                    normalized
                );
            }
        }
    }
}

#[test]
fn page_result_has_next_matches_offset_arithmetic() {
    for page in 1..=6_u64 {
        for size in 0..=5_u64 {
            for total in 0..=30_u64 {
                let result = PageResult::new(Vec::<u8>::new(), page, size, total);
                let expected = size > 0 && page.saturating_mul(size) < total;
                assert_eq!(
                    result.has_next, expected,
                    "page={page} size={size} total={total}"
                );
            }
        }
    }
}

#[test]
fn page_result_serializes_camel_case_fields() {
    let value = serde_json::to_value(PageResult::new(vec![1_u8], 1, 10, 1)).expect("应可序列化");
    for key in ["items", "page", "size", "total", "hasNext"] {
        assert!(value.get(key).is_some(), "缺少字段 {key}");
    }
    assert!(value.get("has_next").is_none());
}

#[test]
fn api_result_omits_data_on_failure_and_keeps_constants() {
    let ok = serde_json::to_value(ApiResult::ok(7_u8, "req-1")).expect("应可序列化");
    assert_eq!(ok["code"], CODE_OK);
    assert_eq!(ok["message"], MESSAGE_OK);
    assert_eq!(ok["requestId"], "req-1");
    assert_eq!(ok["data"], 7);

    let failed = serde_json::to_value(ApiResult::<u8>::fail("SomeCode", "失败", "req-2"))
        .expect("应可序列化");
    assert_eq!(failed["code"], "SomeCode");
    assert_eq!(failed["message"], "失败");
    assert!(failed.get("data").is_none(), "失败响应必须省略 data");
}
