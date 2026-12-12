//! rustup 域热路径基准。
//!
//! 与 `rsp-cargo` 的基准同理：用 `std::time::Instant` 直接计时，不引入 `criterion`。
//! 这些函数都在代理请求路径上逐请求执行，正则缓存命中后的开销是主要观察对象。
//!
//! 输出的 `ns/op` 只适合同机前后对比，不同机器之间的绝对值没有可比性。

use std::hint::black_box;
use std::time::{Duration, Instant};

use rsp_rustup::path::{
    dist_cache_path, dist_request_path, dist_upstream_path, identity_from_path,
    is_v1_manifest_path, normalize_proxy_path, normalize_version, parse_identity,
};

/// 计时并打印单次操作耗时。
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

/// 真实的 rustup dist 请求路径。
const DIST_PATH: &str = "/dist/channel-rust-stable.toml";
/// 上游根已含 `dist` 段的情形。
const DIST_UPSTREAM_ROOT: &str = "https://static.rust-lang.org/dist";

fn main() {
    println!("rsp-rustup 热路径基准（同机前后对比用，绝对值不可跨机器比较）");

    measure("path::normalize_proxy_path(dist 请求)", 200_000, || {
        normalize_proxy_path(black_box(DIST_PATH))
    });
    measure("path::dist_request_path(绝对 URL)", 200_000, || {
        dist_request_path(black_box(
            "https://static.rust-lang.org/dist/2024-01-01/channel-rust-stable.toml",
        ))
    });
    measure("path::dist_cache_path", 200_000, || {
        dist_cache_path(black_box(DIST_PATH))
    });
    measure("path::dist_upstream_path(根含 dist)", 200_000, || {
        dist_upstream_path(black_box(DIST_UPSTREAM_ROOT), black_box(DIST_PATH))
    });
    measure("path::dist_upstream_path(根不含 dist)", 200_000, || {
        dist_upstream_path(
            black_box("https://mirrors.example.com"),
            black_box(DIST_PATH),
        )
    });

    measure("path::parse_identity(日期化 channel)", 200_000, || {
        parse_identity(black_box("stable-2024-01-01"))
    });
    measure("path::parse_identity(滚动 channel)", 200_000, || {
        parse_identity(black_box("nightly"))
    });
    measure("path::parse_identity(版本号)", 200_000, || {
        parse_identity(black_box("1.88.0"))
    });
    measure("path::identity_from_path(日期化清单)", 200_000, || {
        identity_from_path(black_box("2024-01-01/channel-rust-stable.toml"))
    });
    measure("path::is_v1_manifest_path", 200_000, || {
        is_v1_manifest_path(black_box("dist/channel-rust-stable"))
    });
    measure("path::normalize_version", 200_000, || {
        normalize_version(black_box(" 1.88.0-NIGHTLY "))
    });
}
