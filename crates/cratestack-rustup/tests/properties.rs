//! rustup 路径规整、切卷判据与归档格式的性质测试。
//!
//! 仓库不引入 proptest（离线环境无法新增依赖），改用**穷举小定义域**：
//! 对定义域内每个取值都断言不变量，比随机采样更强且完全确定。

use cratestack_rustup::bundle::{
    ARCHIVE_FORMATS, DEFAULT_ARCHIVE_FORMAT, TAR_ENTRY_OVERHEAD_BYTES,
    file_matches_archive_formats, is_safe_export_file_name, is_safe_relative_path, is_sha256_hex,
    normalize_archive_formats, normalize_version_list, saturated_add, should_roll_volume,
    tar_entry_bytes, trim_to_none,
};
use cratestack_rustup::{normalize_proxy_path, normalize_version};

/// tar 头部固定 512 字节。
const TAR_HEADER_BYTES: i64 = 512;

#[test]
fn saturated_add_never_overflows_and_ignores_non_positive() {
    for left in [0_i64, 1, 1024, i64::MAX - 1, i64::MAX] {
        for right in [-1_i64, 0, 1, 1024, i64::MAX] {
            let sum = saturated_add(left, right);
            if right <= 0 {
                assert_eq!(sum, left, "right<=0 时必须原样返回 left");
            } else {
                assert_eq!(sum, left.saturating_add(right));
                assert!(sum >= left, "正数相加不得变小");
            }
        }
    }
}

#[test]
fn tar_entry_bytes_aligns_to_blocks_and_never_shrinks() {
    for size in [0_i64, 1, 511, 512, 513, 1024, 1025, 1 << 20] {
        let bytes = tar_entry_bytes(size);
        assert_eq!(
            bytes % TAR_HEADER_BYTES,
            0,
            "必须按 512 对齐：{size} -> {bytes}"
        );
        assert!(
            bytes >= size + TAR_HEADER_BYTES,
            "必须容纳文件头：{size} -> {bytes}"
        );
        assert!(bytes < size + TAR_HEADER_BYTES + TAR_HEADER_BYTES);
    }
    for negative in [-1_i64, -1024, i64::MIN] {
        assert_eq!(tar_entry_bytes(negative), TAR_HEADER_BYTES);
    }
    let mut previous = 0;
    for size in 0..=4096_i64 {
        let bytes = tar_entry_bytes(size);
        assert!(bytes >= previous, "tar_entry_bytes 必须单调不减");
        previous = bytes;
    }
}

#[test]
fn should_roll_volume_requires_at_least_one_entry_and_exceeding_limit() {
    for current in [0_i64, 512, 1024, 4096] {
        for header in [0_i64, 512, 1024] {
            for next in [0_i64, 1, 512, 1 << 20] {
                for limit in [1024_i64, 4096, 1 << 20] {
                    let roll = should_roll_volume(current, header, next, limit);
                    if current <= header {
                        assert!(!roll, "空卷不得切卷：current={current} header={header}");
                    }
                    if roll {
                        assert!(
                            saturated_add(current, saturated_add(next, TAR_ENTRY_OVERHEAD_BYTES))
                                > limit,
                            "切卷必须由超限驱动：current={current} next={next} limit={limit}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn safe_relative_paths_exclude_traversal_and_absolute_forms() {
    for safe in [
        "dist/channel-rust-stable.toml",
        "a/b/c",
        "file",
        "a-b_c.d+e",
    ] {
        assert!(is_safe_relative_path(safe), "{safe:?} 应视为安全路径");
    }
    for unsafe_path in [
        "", "   ", "../x", "a/../b", "a/..", "/abs", "a\\b", "C:/x", "a//b", ".", "..",
    ] {
        assert!(
            !is_safe_relative_path(unsafe_path),
            "{unsafe_path:?} 必须被拒绝"
        );
    }
}

#[test]
fn safe_export_file_name_rejects_separators_and_dotdot() {
    for safe in [
        "channel-rust-stable.toml",
        "rust-1.75.0-x86_64.tar.xz",
        "a.b",
    ] {
        assert!(is_safe_export_file_name(safe), "{safe:?} 应合法");
    }
    for unsafe_name in ["", "   ", "a/b", "a\\b", "..", "a..b", "../x"] {
        assert!(
            !is_safe_export_file_name(unsafe_name),
            "{unsafe_name:?} 必须被拒绝"
        );
    }
}

#[test]
fn sha256_hex_accepts_exactly_64_hex_digits() {
    let valid = "a".repeat(64);
    assert!(is_sha256_hex(&valid));
    let mixed = format!("{}{}", "0".repeat(63), "F");
    assert!(is_sha256_hex(&mixed), "十六进制大小写均应接受");
    assert!(!is_sha256_hex(&"a".repeat(63)));
    assert!(!is_sha256_hex(&"a".repeat(65)));
    let mut non_hex = String::from("g");
    non_hex.push_str(&"a".repeat(63));
    assert!(!is_sha256_hex(&non_hex), "非十六进制字符必须被拒绝");
    assert!(!is_sha256_hex(""));
}

#[test]
fn version_list_normalization_keeps_order_and_drops_duplicates() {
    let input = ["1.75.0", "1.75.0", "1.74.0", "1.75.0"];
    let values: Vec<String> = input.iter().map(|item| (*item).to_owned()).collect();
    let normalized = normalize_version_list(&values).expect("应合法");
    assert_eq!(normalized, vec!["1.75.0", "1.74.0"]);
    let again = normalize_version_list(&normalized).expect("应合法");
    assert_eq!(again, normalized, "去重必须幂等");
    for invalid in ["", "  ", "1.0/2"] {
        assert!(normalize_version_list(&[invalid.to_owned()]).is_err());
    }
}

#[test]
fn trim_to_none_treats_blank_as_absent() {
    assert_eq!(trim_to_none(None), None);
    assert_eq!(trim_to_none(Some("")), None);
    assert_eq!(trim_to_none(Some("   ")), None);
    assert_eq!(trim_to_none(Some(" x ")), Some("x".to_owned()));
}

#[test]
fn archive_formats_are_deduped_and_ordered_by_the_whitelist() {
    assert_eq!(ARCHIVE_FORMATS, ["xz", "gz", "zst"]);
    assert_eq!(DEFAULT_ARCHIVE_FORMAT, "xz");
    assert_eq!(
        normalize_archive_formats(&[]).expect("空列表应回退缺省值"),
        vec![DEFAULT_ARCHIVE_FORMAT.to_owned()]
    );
    let input = ["ZST", " xz ", "zst", "gz"];
    let values: Vec<String> = input.iter().map(|item| (*item).to_owned()).collect();
    let normalized = normalize_archive_formats(&values).expect("应合法");
    assert_eq!(normalized, vec!["xz", "gz", "zst"]);
    assert_eq!(
        normalize_archive_formats(&normalized).expect("应合法"),
        normalized,
        "规整必须幂等"
    );
    for value in normalized.iter() {
        assert!(ARCHIVE_FORMATS.contains(&value.as_str()));
    }
    assert!(normalize_archive_formats(&["zip".to_owned()]).is_err());
}

#[test]
fn archive_format_matching_is_suffix_and_case_insensitive() {
    let formats = vec!["xz".to_owned(), "zst".to_owned()];
    for name in ["rust-1.75.0-x86_64.tar.xz", "rust-1.75.0-x86_64.TAR.XZ"] {
        assert!(file_matches_archive_formats(name, &formats));
    }
    assert!(file_matches_archive_formats("rust.tar.zst", &formats));
    assert!(!file_matches_archive_formats("rust.tar.gz", &formats));
    assert!(!file_matches_archive_formats(
        "rust.tar.xz.sha256",
        &formats
    ));
    assert!(!file_matches_archive_formats("rust.tar", &formats));
}

#[test]
fn proxy_paths_are_relative_and_idempotent() {
    let samples = [
        "/dist/channel-rust-stable.toml",
        "dist/2024-01-01/channel-rust-nightly.toml",
        "dist//a/./b",
        "a/b/",
    ];
    for sample in samples {
        let Ok(normalized) = normalize_proxy_path(sample) else {
            continue;
        };
        assert!(!normalized.starts_with('/'), "{sample:?} -> {normalized:?}");
        assert!(!normalized.contains("\\"), "{normalized:?} 不得含反斜杠");
        assert!(!normalized.contains("//"), "{normalized:?} 不得含空段");
        assert!(!normalized.split('/').any(|item| item == ".."));
        assert_eq!(
            normalize_proxy_path(&normalized).expect("已规整路径应仍合法"),
            normalized,
            "规整必须幂等"
        );
    }
    assert!(normalize_proxy_path("").is_err());
    assert!(normalize_proxy_path("   ").is_err());
    assert!(normalize_proxy_path("../etc/passwd").is_err());
    assert!(normalize_proxy_path("dist/../../etc").is_err());
}

#[test]
fn normalized_versions_are_lowercase_and_restricted() {
    for raw in ["1.75.0", " 1.75.0 ", "1.75.0-X86_64", "stable"] {
        let normalized = normalize_version(raw).expect("应合法");
        assert_eq!(normalized, normalized.to_ascii_lowercase());
        assert!(
            normalized
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-')),
            "{raw:?} -> {normalized:?}"
        );
        assert_eq!(
            normalize_version(&normalized).expect("应合法"),
            normalized,
            "规整必须幂等"
        );
    }
    for invalid in ["", "   ", "1.0/2", "1.0 2", "版本"] {
        assert!(normalize_version(invalid).is_err(), "{invalid:?} 应被拒绝");
    }
}
