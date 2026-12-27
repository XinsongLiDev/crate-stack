//! rustup 目标平台的三维拆解：CPU 架构、操作系统与 ABI 环境。
//!
//! 目标 triple 形如 `{arch}-{vendor}-{system}-{env}`，其中 vendor 段可省略、
//! env 段可包含多段（例如 `wasm32-wasi-preview1-threads`），因此不能用固定的
//! 两段切分解析。这里按「已知操作系统名」定位 system 段，其余段按位置归入 arch 与 env，
//! 未知形态一律兜底而不报错，保证新增平台不会让目录端点失败。

use serde::{Deserialize, Serialize};

/// 无 ABI 后缀时使用的环境名。
pub const DEFAULT_ENVIRONMENT: &str = "default";
/// 无法解析时使用的系统名。
pub const UNKNOWN_SYSTEM: &str = "unknown";

/// 已知操作系统段，用于在多段 triple 中定位 system。
const KNOWN_SYSTEMS: &[&str] = &[
    "aix",
    "amdhsa",
    "android",
    "androideabi",
    "cuda",
    "darwin",
    "emscripten",
    "freebsd",
    "fuchsia",
    "hermit",
    "horizon",
    "illumos",
    "ios",
    "linux",
    "netbsd",
    "none",
    "nto",
    "openbsd",
    "psp",
    "redox",
    "solaris",
    "sgx",
    "tvos",
    "uefi",
    "unknown",
    "visionos",
    "vita",
    "wasi",
    "wasip1",
    "wasip2",
    "wasip3",
    "watchos",
    "windows",
    "zkvm",
];

/// 官方发布 `rustup-init` 的目标平台清单（2026-12 核对 `dist/{triple}/rustup-init`）。
///
/// 只有这些平台能预缓存 rustup 自更新引导文件；裸机、wasm、iOS 等平台上游没有对应产物。
/// 清单更新不及时也不会让同步失败：`update_root` 对 404 仍然跳过并告警。
pub const RUSTUP_INIT_TRIPLES: &[&str] = &[
    "aarch64-apple-darwin",
    "aarch64-linux-android",
    "aarch64-pc-windows-gnullvm",
    "aarch64-pc-windows-msvc",
    "aarch64-unknown-linux-gnu",
    "aarch64-unknown-linux-musl",
    "arm-linux-androideabi",
    "arm-unknown-linux-gnueabi",
    "arm-unknown-linux-gnueabihf",
    "armv7-linux-androideabi",
    "armv7-unknown-linux-gnueabihf",
    "i686-apple-darwin",
    "i686-linux-android",
    "i686-pc-windows-gnu",
    "i686-pc-windows-msvc",
    "i686-unknown-linux-gnu",
    "loongarch64-unknown-linux-gnu",
    "loongarch64-unknown-linux-musl",
    "mips-unknown-linux-gnu",
    "mips64-unknown-linux-gnuabi64",
    "mips64el-unknown-linux-gnuabi64",
    "mipsel-unknown-linux-gnu",
    "powerpc-unknown-linux-gnu",
    "powerpc64-unknown-linux-gnu",
    "powerpc64-unknown-linux-musl",
    "powerpc64le-unknown-linux-gnu",
    "powerpc64le-unknown-linux-musl",
    "riscv64gc-unknown-linux-gnu",
    "riscv64gc-unknown-linux-musl",
    "s390x-unknown-linux-gnu",
    "sparcv9-sun-solaris",
    "x86_64-apple-darwin",
    "x86_64-linux-android",
    "x86_64-pc-solaris",
    "x86_64-pc-windows-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-freebsd",
    "x86_64-unknown-illumos",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "x86_64-unknown-netbsd",
];

/// 判断某个目标平台是否有官方 `rustup-init`。
pub fn supports_rustup_init(triple: &str) -> bool {
    let normalized = triple.trim().to_ascii_lowercase();
    RUSTUP_INIT_TRIPLES.contains(&normalized.as_str())
}

/// 全部具备官方 `rustup-init` 的平台，保持白名单顺序。
///
/// 同步任务未指定平台时表示「不限平台」，update-root 预缓存需要覆盖全部平台，
/// 否则内网客户端首次安装 rustup 时会缺自己平台的引导文件。
pub fn all_rustup_init_triples() -> Vec<String> {
    RUSTUP_INIT_TRIPLES
        .iter()
        .map(|triple| (*triple).to_owned())
        .collect()
}

/// 计算 update-root 预缓存要覆盖的平台集合。
///
/// 无论显式指定还是来自 manifest，都只保留官方提供 `rustup-init` 的平台。
/// 目标三元组里还有大量只存在于 dist 清单、没有引导程序的平台（wasm、裸机、
/// sanitizer 等），对它们逐个请求 update-root 只会产生注定 404 的重试风暴。
pub fn merge_rustup_init_triples(requested: &[String], discovered: &[String]) -> Vec<String> {
    let normalized = |triples: &[String]| -> Vec<String> {
        let mut result: Vec<String> = Vec::new();
        for triple in triples {
            let value = triple.trim().to_ascii_lowercase();
            if !value.is_empty() && !result.contains(&value) && supports_rustup_init(&value) {
                result.push(value);
            }
        }
        result
    };
    if !requested.is_empty() {
        return normalized(requested);
    }
    let mut result = all_rustup_init_triples();
    for triple in normalized(discovered) {
        if !result.contains(&triple) {
            result.push(triple);
        }
    }
    result
}

/// 单个目标平台的三维拆解。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupPlatformView {
    /// 完整 triple。
    pub triple: String,
    /// CPU 架构段，取自 triple 第一段，例如 `x86_64`、`thumbv7em`。
    pub arch: String,
    /// 操作系统段，例如 `linux`、`windows`、`darwin`、`none`。
    pub system: String,
    /// 操作系统展示名。
    pub system_label: String,
    /// ABI 环境段，缺失时为 `default`。
    pub environment: String,
    /// ABI 环境展示名。
    pub environment_label: String,
    /// 该平台是否有官方 `rustup-init`，决定能否用于预缓存 rustup 自更新引导文件。
    pub rustup_init: bool,
}

/// 批量拆解目标 triple，保持输入顺序。
pub fn platform_views(triples: &[String]) -> Vec<RustupPlatformView> {
    triples
        .iter()
        .map(|triple| parse_platform(triple))
        .collect()
}

/// 拆解单个目标 triple。
pub fn parse_platform(triple: &str) -> RustupPlatformView {
    let (arch, system, environment) = split_triple(triple);
    RustupPlatformView {
        triple: triple.to_owned(),
        arch,
        system_label: system_label(&system),
        system,
        environment_label: environment_label(&environment),
        rustup_init: supports_rustup_init(triple),
        environment,
    }
}

/// 把 triple 拆成架构、系统与环境三段。
fn split_triple(triple: &str) -> (String, String, String) {
    let segments: Vec<&str> = triple.split('-').filter(|part| !part.is_empty()).collect();
    let arch = segments
        .first()
        .map(|value| (*value).to_owned())
        .unwrap_or_default();
    // 从右往左找第一个已知系统名：`aarch64-linux-android` 的系统是 android 而不是 linux，
    // `x86_64-unknown-linux-gnu` 的系统是 linux 而不是 gnu，只有最右的已知系统名才可靠。
    let system_index = segments
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, value)| KNOWN_SYSTEMS.contains(value))
        .map(|(index, _)| index)
        .next_back();
    let (system, environment) = match system_index {
        Some(index) => {
            let system = segments[index].to_owned();
            let env = segments[index + 1..].join("-");
            (system, env)
        }
        None => {
            // 未知操作系统：把第二段当系统，其余段当环境。
            let system = segments
                .get(1)
                .map(|value| (*value).to_owned())
                .unwrap_or_else(|| UNKNOWN_SYSTEM.to_owned());
            let env = segments
                .iter()
                .skip(2)
                .copied()
                .collect::<Vec<_>>()
                .join("-");
            (system, env)
        }
    };
    // `androideabi` 是 Android 的 ABI 而不是操作系统：归到 android 系统下的 androideabi 环境，
    // 否则目录里会出现两个同名的「Android」分组。
    let (system, environment) = if system == "androideabi" {
        let env = if environment.is_empty() {
            "androideabi".to_owned()
        } else {
            environment
        };
        ("android".to_owned(), env)
    } else {
        (system, environment)
    };
    let environment = if environment.is_empty() {
        DEFAULT_ENVIRONMENT.to_owned()
    } else {
        environment
    };
    (arch, system, environment)
}

/// 操作系统展示名，未收录时回退原始段。
fn system_label(system: &str) -> String {
    let label = match system {
        "aix" => "AIX",
        "amdhsa" => "AMD GPU (AMDHSA)",
        "android" => "Android",
        "cuda" => "NVIDIA CUDA",
        "darwin" => "macOS",
        "emscripten" => "Emscripten",
        "freebsd" => "FreeBSD",
        "fuchsia" => "Fuchsia",
        "hermit" => "Hermit",
        "horizon" => "Nintendo Horizon",
        "illumos" => "illumos",
        "ios" => "iOS",
        "linux" => "Linux",
        "netbsd" => "NetBSD",
        "none" => "裸机 (none)",
        "nto" => "QNX Neutrino",
        "androideabi" => "Android EABI",
        "ohos" => "OpenHarmony",
        "openbsd" => "OpenBSD",
        "psp" => "PlayStation Portable",
        "redox" => "Redox",
        "sgx" => "Intel SGX",
        "solaris" => "Solaris",
        "tvos" => "tvOS",
        "uefi" => "UEFI",
        "unknown" => "未知 / 通用",
        "visionos" => "visionOS",
        "vita" => "PlayStation Vita",
        "wasi" => "WASI",
        "wasip1" => "WASI Preview 1",
        "wasip2" => "WASI Preview 2",
        "wasip3" => "WASI Preview 3",
        "watchos" => "watchOS",
        "windows" => "Windows",
        "zkvm" => "RISC Zero zkVM",
        other => return other.to_owned(),
    };
    label.to_owned()
}

/// ABI 环境展示名，未收录时回退原始段。
fn environment_label(environment: &str) -> String {
    let label = match environment {
        DEFAULT_ENVIRONMENT => "默认",
        "eabi" => "EABI",
        "eabihf" => "EABI hard-float",
        "elf" => "ELF",
        "gnu" => "GNU (glibc)",
        "gnuabi64" => "GNU (glibc, abi64)",
        "gnuabiv2" => "GNU (glibc, abi v2)",
        "gnuabiv2hf" => "GNU (glibc, abi v2 hard-float)",
        "gnuasan" => "GNU + AddressSanitizer",
        "gnueabi" => "GNU EABI",
        "gnueabihf" => "GNU EABI hard-float",
        "gnullvm" => "GNU LLVM (mingw + LLVM)",
        "gnumsan" => "GNU + MemorySanitizer",
        "gnutsan" => "GNU + ThreadSanitizer",
        "gnux32" => "GNU (glibc, x32)",
        "macabi" => "Mac Catalyst (macabi)",
        "msvc" => "MSVC",
        "musl" => "musl",
        "muslabi64" => "musl (abi64)",
        "musleabi" => "musl EABI",
        "musleabihf" => "musl EABI hard-float",
        "ohos" => "OpenHarmony",
        "preview1-threads" => "WASI Preview 1 多线程",
        "sgx" => "SGX",
        "sim" => "模拟器 (sim)",
        "softfloat" => "软浮点 (softfloat)",
        "threads" => "多线程 (threads)",
        "amdhsa" => "AMDHSA",
        other => return other.to_owned(),
    };
    label.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rustup_init_triples_covers_whitelist() {
        let all = all_rustup_init_triples();
        assert_eq!(all.len(), RUSTUP_INIT_TRIPLES.len());
        assert!(
            all.iter()
                .any(|triple| triple == "x86_64-unknown-linux-gnu")
        );
        assert!(all.iter().any(|triple| triple == "aarch64-apple-darwin"));
        assert!(all.iter().all(|triple| supports_rustup_init(triple)));
    }

    #[test]
    fn merge_prefers_requested_triples() {
        let merged = merge_rustup_init_triples(
            &[" X86_64-Unknown-Linux-Gnu ".to_owned(), String::new()],
            &["aarch64-apple-darwin".to_owned()],
        );
        assert_eq!(merged, vec!["x86_64-unknown-linux-gnu".to_owned()]);
    }

    #[test]
    fn merge_filters_discovered_triples_without_rustup_init() {
        let merged = merge_rustup_init_triples(
            &[],
            &[
                "x86_64-unknown-linux-gnu".to_owned(),
                "brand-new-target".to_owned(),
                "brand-new-target".to_owned(),
            ],
        );
        assert_eq!(merged.len(), RUSTUP_INIT_TRIPLES.len());
        assert!(!merged.iter().any(|triple| triple == "brand-new-target"));
        assert!(merged.iter().any(|triple| triple == "aarch64-apple-darwin"));
    }

    #[test]
    fn merge_filters_requested_triples_without_rustup_init() {
        let merged = merge_rustup_init_triples(
            &[
                "x86_64-pc-windows-gnullvm".to_owned(),
                "x86_64-unknown-linux-gnu".to_owned(),
            ],
            &[],
        );
        assert_eq!(merged, vec!["x86_64-unknown-linux-gnu".to_owned()]);
    }

    #[test]
    fn splits_common_triples() {
        let platform = parse_platform("x86_64-unknown-linux-gnu");
        assert_eq!(platform.arch, "x86_64");
        assert_eq!(platform.system, "linux");
        assert_eq!(platform.environment, "gnu");

        let platform = parse_platform("x86_64-pc-windows-msvc");
        assert_eq!(platform.system, "windows");
        assert_eq!(platform.environment, "msvc");

        let platform = parse_platform("aarch64-apple-darwin");
        assert_eq!(platform.system, "darwin");
        assert_eq!(platform.environment, DEFAULT_ENVIRONMENT);
    }

    #[test]
    fn splits_multi_segment_environment() {
        let platform = parse_platform("wasm32-wasi-preview1-threads");
        assert_eq!(platform.arch, "wasm32");
        assert_eq!(platform.system, "wasi");
        assert_eq!(platform.environment, "preview1-threads");

        let platform = parse_platform("x86_64-unknown-linux-gnuasan");
        assert_eq!(platform.environment, "gnuasan");
    }

    #[test]
    fn splits_bare_metal_and_unknown_triples() {
        let platform = parse_platform("thumbv8m.main-none-eabihf");
        assert_eq!(platform.arch, "thumbv8m.main");
        assert_eq!(platform.system, "none");
        assert_eq!(platform.environment, "eabihf");

        let platform = parse_platform("wasm32-unknown-unknown");
        assert_eq!(platform.system, "unknown");
        assert_eq!(platform.environment, DEFAULT_ENVIRONMENT);

        let platform = parse_platform("arm-linux-androideabi");
        assert_eq!(platform.system, "android");
        assert_eq!(platform.environment, "androideabi");

        let platform = parse_platform("x86_64-fortanix-unknown-sgx");
        assert_eq!(platform.system, "sgx");
        assert_eq!(platform.environment, DEFAULT_ENVIRONMENT);

        let platform = parse_platform("weird");
        assert_eq!(platform.arch, "weird");
        assert_eq!(platform.system, UNKNOWN_SYSTEM);
        assert_eq!(platform.environment, DEFAULT_ENVIRONMENT);
    }

    #[test]
    fn keeps_labels_for_known_and_unknown_values() {
        let platform = parse_platform("x86_64-unknown-linux-musl");
        assert_eq!(platform.system_label, "Linux");
        assert_eq!(platform.environment_label, "musl");

        let platform = parse_platform("x86_64-unknown-linux-customabi");
        assert_eq!(platform.environment_label, "customabi");
    }
}
