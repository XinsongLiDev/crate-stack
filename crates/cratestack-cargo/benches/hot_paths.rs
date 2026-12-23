//! Cargo 域热路径基准。
//!
//! 用 `std::time::Instant` 直接计时，不引入 `criterion`：这里需要的是「改完立刻能看出
//! 快慢变化」的本地依据，而不是 CI 里的回归门禁——没有历史基线时基准无法断言回归，
//! 只会变成拖慢 CI 的步骤。运行方式见 `docs/architecture/overview.md` 的「验证要求」。
//!
//! 输出的 `ns/op` 只适合同机前后对比，不同机器之间的绝对值没有可比性。

use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cratestack_cargo::bundle::{BundleEntry, plan_volume_groups};
use cratestack_cargo::{CargoIndexPath, CargoRepositoryBundleCrate, parse_manifest, semver_req};

/// 计时并打印单次操作耗时。
///
/// 预热取正式迭代数的十分之一，避免首次分配与惰性初始化的抖动进入结果；
/// 每次结果都过一遍 `black_box`，防止优化器把整个调用消掉。
fn measure<T>(name: &str, iterations: u32, mut op: impl FnMut() -> T) {
    for _ in 0..(iterations / 10).max(1) {
        black_box(op());
    }
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(op());
    }
    report(name, iterations, start.elapsed());
}

/// 打印一行结果：单次耗时与吞吐。
fn report(name: &str, iterations: u32, elapsed: Duration) {
    let per_op = elapsed.as_secs_f64() / f64::from(iterations);
    println!(
        "{name:<56}{:>12.1} ns/op{:>16.0} ops/s",
        per_op * 1e9,
        1.0 / per_op
    );
}

/// 覆盖四种长度分支的 crate 名，用于索引路径推导。
const CRATE_NAMES: [&str; 6] = [
    "a",
    "ab",
    "abc",
    "serde",
    "serde_json",
    "rustls-platform-verifier",
];

/// 200 个候选版本，模拟一次完整性分析的匹配规模。
fn version_candidates() -> Vec<String> {
    (0..200).map(|minor| format!("1.{minor}.0")).collect()
}

/// 一份包含各类依赖分组的 Cargo.toml。
const MANIFEST: &str = r#"
[package]
name = "demo-crate"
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

/// 20000 个导出条目，模拟一次多卷规划的规模。
fn bundle_entries() -> Vec<BundleEntry> {
    (0..20_000)
        .map(|index| BundleEntry {
            source_path: PathBuf::from(format!("/data/crates/demo-{index}.crate")),
            entry_path: format!("crates/demo-{index}/1.0.0/demo-{index}-1.0.0.crate"),
            crate_entry: CargoRepositoryBundleCrate {
                path: format!("crates/demo-{index}/1.0.0/demo-{index}-1.0.0.crate"),
                name: format!("demo-{index}"),
                version: "1.0.0".to_owned(),
                file_name: format!("demo-{index}-1.0.0.crate"),
                size_bytes: 1024 * 1024,
                sha256: "0".repeat(64),
                yanked: false,
                published_at: None,
            },
        })
        .collect()
}

fn main() {
    println!("cratestack-cargo 热路径基准（同机前后对比用，绝对值不可跨机器比较）");

    measure("CargoIndexPath::to_index_path(短名)", 200_000, || {
        CargoIndexPath::to_index_path(black_box("serde_json"))
    });
    measure("CargoIndexPath::to_index_path(长名)", 200_000, || {
        CargoIndexPath::to_index_path(black_box("rustls-platform-verifier"))
    });
    measure(
        "CargoIndexPath::to_index_path(全部分支)",
        100_000,
        || {
            CRATE_NAMES
                .iter()
                .map(|name| CargoIndexPath::to_index_path(name))
                .collect::<Vec<_>>()
        },
    );
    measure("CargoIndexPath::crate_name_from_path", 200_000, || {
        CargoIndexPath::crate_name_from_path(black_box("se/rd/serde_json"))
    });
    measure("CargoIndexPath::parse_crate_name", 200_000, || {
        CargoIndexPath::parse_crate_name(black_box("Serde_Json"))
    });

    let candidates = version_candidates();
    measure(
        "semver_req::matches_requirement(200 候选)",
        20_000,
        || semver_req::matches_requirement(black_box("^1.120"), black_box(&candidates)),
    );
    measure(
        "semver_req::matches_requirement(不可解析)",
        100_000,
        || semver_req::matches_requirement(black_box("not a requirement"), black_box(&candidates)),
    );

    measure("manifest::parse_manifest(含四类依赖)", 20_000, || {
        parse_manifest(black_box(MANIFEST))
    });

    measure("bundle::validate_safe_zip_entry_path", 200_000, || {
        cratestack_cargo::bundle::validate_safe_zip_entry_path(black_box(
            "crates/serde_json/1.0.0/serde_json-1.0.0.crate",
        ))
    });

    let entries = bundle_entries();
    measure(
        "bundle::plan_volume_groups(20000 条目, 64MiB/卷)",
        200,
        || plan_volume_groups(black_box(&entries), black_box(64 * 1024 * 1024)),
    );
}
