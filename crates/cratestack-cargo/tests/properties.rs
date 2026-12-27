//! Cargo 索引路径、版本排序与切卷规划的性质测试。
//!
//! 仓库不引入 proptest（离线环境无法新增依赖），改用**穷举小定义域**：
//! 对定义域内每个取值都断言不变量，比随机采样更强且完全确定。

use std::cmp::Ordering;

use cratestack_cargo::bundle::{
    BundleEntry, CargoRepositoryBundleCrate, EXPORT_METADATA_RESERVE_BYTES, MIN_VOLUME_SIZE_BYTES,
    expected_bundle_path, plan_volume_groups, safe_filename, safe_zip_path_segment,
    validate_safe_zip_entry_path,
};
use cratestack_cargo::version::{
    compare_ascending, compare_descending, compare_for_registry_output, uniqueness_key, validate,
};
use cratestack_cargo::{CRATE_NAME_MAX_LEN, CargoIndexPath};

/// 覆盖 1/2/3/4+ 四种索引分桶的 crate 名样本。
const CRATE_NAMES: [&str; 10] = [
    "a",
    "z",
    "ab",
    "serde",
    "tokio",
    "Rust",
    "demo_crate",
    "a-b",
    "x1",
    "someverylongcratename",
];

/// 单条目在卷内占用的估算字节（与 plan_volume_groups 内部口径一致）。
const ZIP_ENTRY_OVERHEAD_BYTES: i64 = 256;

fn bundle_entry(name: &str, size_bytes: i64) -> BundleEntry {
    let file_name = format!("{name}-1.0.0.crate");
    let path = expected_bundle_path(name, "1.0.0", &file_name);
    BundleEntry {
        source_path: std::path::PathBuf::from("/nonexistent").join(&file_name),
        entry_path: path.clone(),
        crate_entry: CargoRepositoryBundleCrate {
            path,
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            file_name,
            size_bytes,
            sha256: "0".repeat(64),
            yanked: false,
            published_at: None,
        },
    }
}

#[test]
fn index_path_is_lowercase_and_ends_with_the_name() {
    for name in CRATE_NAMES {
        let path = CargoIndexPath::to_index_path(name).expect("crate 名合法");
        let lowered = name.to_ascii_lowercase();
        assert_eq!(
            path,
            CargoIndexPath::to_index_path(&lowered).expect("crate 名合法")
        );
        assert!(path.ends_with(&lowered), "{path} 应以 {lowered} 结尾");
        assert!(!path.starts_with('/'));
        assert!(!path.contains("//"));
        assert!(!path.contains(".."));
    }
}

#[test]
fn index_path_bucket_matches_name_length() {
    for name in CRATE_NAMES {
        let path = CargoIndexPath::to_index_path(name).expect("crate 名合法");
        let segments: Vec<&str> = path.split('/').collect();
        // 索引路径统一小写，分桶前缀必须取小写名的切片。
        let lowered = name.to_ascii_lowercase();
        match lowered.len() {
            1 => assert_eq!(segments, vec!["1", lowered.as_str()]),
            2 => assert_eq!(segments, vec!["2", lowered.as_str()]),
            3 => assert_eq!(
                segments,
                vec!["3", &lowered[..1], lowered.as_str()],
                "三字符名走首字母分桶"
            ),
            _ => assert_eq!(
                segments,
                vec![&lowered[..2], &lowered[2..4], lowered.as_str()],
                "长名应走两段前缀分桶"
            ),
        }
    }
}

#[test]
fn index_path_round_trips_back_to_crate_name() {
    for name in CRATE_NAMES {
        let path = CargoIndexPath::to_index_path(name).expect("crate 名合法");
        let parsed = CargoIndexPath::crate_name_from_path(&path).expect("规范路径应可反解");
        assert_eq!(parsed, name.to_ascii_lowercase());
        assert_eq!(
            CargoIndexPath::to_index_path(&parsed).expect("crate 名合法"),
            path
        );
    }
}

#[test]
fn index_path_rejects_layout_that_does_not_match_the_name() {
    for wrong in ["x/serde", "se/rd/serde", "1/serde", "3/s/serde", "ab/cd"] {
        let parsed = CargoIndexPath::crate_name_from_path(wrong);
        if let Ok(name) = parsed {
            assert_eq!(
                CargoIndexPath::to_index_path(&name).expect("crate 名合法"),
                wrong,
                "反解成功的路径必须是规范形"
            );
        }
    }
    assert!(CargoIndexPath::crate_name_from_path("../etc/passwd").is_err());
    assert!(CargoIndexPath::crate_name_from_path("").is_err());
}

#[test]
fn display_name_validation_accepts_only_short_ascii_names() {
    for name in CRATE_NAMES {
        let normalized = CargoIndexPath::normalize_crate_display_name(name).expect("应合法");
        assert_eq!(normalized, name, "展示名保留大小写与内容");
    }
    let too_long = "a".repeat(CRATE_NAME_MAX_LEN + 1);
    assert!(CargoIndexPath::normalize_crate_display_name(&too_long).is_err());
    let boundary = "a".repeat(CRATE_NAME_MAX_LEN);
    assert!(CargoIndexPath::normalize_crate_display_name(&boundary).is_ok());
    for invalid in ["", "   ", "a b", "a/b", "a:b", "中文"] {
        assert!(
            CargoIndexPath::normalize_crate_display_name(invalid).is_err(),
            "{invalid:?} 应被拒绝"
        );
    }
}

#[test]
fn version_comparison_is_antisymmetric_and_consistent() {
    let versions = [
        "0.0.1",
        "0.1.0",
        "1.0.0",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0+build",
        "1.0.1",
        "1.10.0",
        "2.0.0",
        "garbage",
        "",
    ];
    for left in versions {
        for right in versions {
            assert_eq!(
                compare_ascending(left, right),
                compare_ascending(right, left).reverse(),
                "compare_ascending({left:?}, {right:?}) 必须反对称"
            );
            assert_eq!(
                compare_descending(left, right),
                compare_ascending(right, left)
            );
        }
        assert_eq!(compare_ascending(left, left), Ordering::Equal);
    }
}

#[test]
fn validated_versions_always_compare_by_semver() {
    for major in 0..=2_u64 {
        for minor in 0..=2_u64 {
            for patch in 0..=2_u64 {
                let version = format!("{major}.{minor}.{patch}");
                assert!(validate(&version).is_ok(), "{version} 应合法");
                assert_eq!(
                    compare_ascending(&version, &version),
                    Ordering::Equal,
                    "{version} 与自身必须相等"
                );
                let next = format!("{major}.{minor}.{}", patch + 1);
                assert_eq!(
                    compare_ascending(&version, &next),
                    Ordering::Less,
                    "{version} < {next}"
                );
            }
        }
    }
}

#[test]
fn uniqueness_key_ignores_build_metadata_only() {
    for core in ["1.0.0", "0.1.2", "1.0.0-alpha.1"] {
        let plain = uniqueness_key(core).expect("应合法");
        assert_eq!(plain, core);
        for build in ["build", "5", "20240101.abc"] {
            let with_build = format!("{core}+{build}");
            assert_eq!(
                uniqueness_key(&with_build).expect("应合法"),
                plain,
                "{with_build} 的唯一性键应与 {core} 相同"
            );
            // 唯一性键忽略 build metadata，但 semver 的 Ord 会比较它：
            // 排序上带 build 的版本不会被判定为更小，二者因此不能混用。
            assert_ne!(
                compare_ascending(&with_build, core),
                Ordering::Less,
                "{with_build} 的排序结果不得小于 {core}"
            );
        }
    }
    for invalid in ["1.0", "1", "01.0.0", "1.0.0-01", "", "  "] {
        assert!(uniqueness_key(invalid).is_err(), "{invalid:?} 应被拒绝");
    }
}

#[test]
fn registry_output_puts_yanked_last_then_versions_descending() {
    let rows = [
        (false, "1.0.0"),
        (false, "1.2.0"),
        (true, "1.0.0"),
        (true, "2.0.0"),
    ];
    for left in rows {
        for right in rows {
            let ordering = compare_for_registry_output(left.0, left.1, right.0, right.1);
            if left.0 != right.0 {
                assert_eq!(
                    ordering,
                    left.0.cmp(&right.0),
                    "yanked 必须排在未 yanked 之后"
                );
            } else if left.1 != right.1 {
                assert_eq!(
                    ordering,
                    compare_descending(left.1, right.1),
                    "同 yanked 状态按版本降序"
                );
            } else {
                assert_eq!(ordering, Ordering::Equal);
            }
        }
    }
}

#[test]
fn volume_groups_partition_entries_in_order() {
    let sizes = [0_i64, 1, 1024, 64 * 1024, 1024 * 1024, 100 * 1024 * 1024];
    let mut entries = Vec::new();
    for (index, size) in sizes.iter().enumerate() {
        entries.push(bundle_entry(&format!("crate{index}"), *size));
    }
    for max in [MIN_VOLUME_SIZE_BYTES, 2 * 1024 * 1024, 8 * 1024 * 1024] {
        let groups = plan_volume_groups(&entries, max);
        let flattened: Vec<usize> = groups.iter().flatten().copied().collect();
        assert_eq!(
            flattened,
            (0..entries.len()).collect::<Vec<_>>(),
            "卷分组必须保持顺序且不重不漏"
        );
        for group in &groups {
            assert!(!group.is_empty(), "不允许出现空卷");
            let total = group
                .iter()
                .fold(EXPORT_METADATA_RESERVE_BYTES, |acc, index| {
                    acc.saturating_add(entries[*index].crate_entry.size_bytes)
                        .saturating_add(ZIP_ENTRY_OVERHEAD_BYTES)
                });
            assert!(
                total <= max || group.len() == 1,
                "单卷超限只允许发生在单条目卷：total={total} max={max}"
            );
        }
    }
    assert!(plan_volume_groups(&[], MIN_VOLUME_SIZE_BYTES).is_empty());
}

#[test]
fn oversized_entry_gets_its_own_volume() {
    let entries = vec![
        bundle_entry("small", 1024),
        bundle_entry("huge", 10 * MIN_VOLUME_SIZE_BYTES),
        bundle_entry("tail", 1024),
    ];
    let groups = plan_volume_groups(&entries, MIN_VOLUME_SIZE_BYTES);
    assert_eq!(groups, vec![vec![0], vec![1], vec![2]]);
}

#[test]
fn safe_segments_only_contain_zip_safe_characters() {
    let samples = [
        "serde",
        "serde/json",
        "a b",
        "1.0.0",
        "..",
        "中文",
        "a+b",
        "x_y-z",
        "",
    ];
    for sample in samples {
        let segment = safe_zip_path_segment(sample);
        assert!(
            segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-')),
            "{sample:?} 规整后仍含不安全字符：{segment:?}"
        );
        if !sample.trim().is_empty() {
            if sample == ".." {
                assert_eq!(segment, "file");
            } else {
                assert_eq!(segment.chars().count(), sample.trim().chars().count());
            }
        }
    }
}

#[test]
fn bundle_paths_are_always_safe_and_stable() {
    for name in CRATE_NAMES {
        for version in ["0.0.1", "1.0.0", "1.0.0-alpha.1"] {
            let file_name = format!("{name}-{version}.crate");
            let path = expected_bundle_path(name, version, &file_name);
            assert!(
                validate_safe_zip_entry_path(&path).is_ok(),
                "{path} 应是安全的 zip 条目路径"
            );
            assert_eq!(
                path,
                expected_bundle_path(name, version, &file_name),
                "同输入必须产出同路径"
            );
        }
    }
    for unsafe_path in ["../evil", "a//b", "C:/x", "/abs", "..", "a/../b", "a/.."] {
        assert!(
            validate_safe_zip_entry_path(unsafe_path).is_err(),
            "{unsafe_path:?} 应被拒绝"
        );
    }
}

#[test]
fn safe_filename_strips_directories_and_falls_back() {
    assert_eq!(safe_filename(None), "upload.crate");
    assert_eq!(safe_filename(Some("   ")), "upload.crate");
    assert_eq!(safe_filename(Some("dir/")), "upload.crate");
    for input in ["dir/demo-1.0.0.crate", "demo-1.0.0.crate"] {
        assert_eq!(safe_filename(Some(input)), "demo-1.0.0.crate", "{input}");
    }
    assert!(!safe_filename(Some("dir/demo.crate")).contains('/'));
}
