//! rustup 导出预设：平台组与组件组的稳定名称及展开规则。
//!
//! 预设是协议层的稳定字符串，前端只按名称选择，服务端展开为具体的
//! host triple 与 component 名称，因此新增平台组不需要改动客户端。
//! 平台组展开为 **host triple**：快照表中的 `host_triple` 恒等于
//! `target_triple`，交叉 std 也以目标平台自身作为 host 落行，
//! 所以只要 host 白名单命中即可覆盖该平台的全部组件与 std。

use std::collections::BTreeSet;

use rsp_common::{AppError, ErrorCode};

/// 通配符：命中该维度的全部取值。
pub const PRESET_WILDCARD: &str = "*";

/// 平台组预设。
#[derive(Debug, Clone, Copy)]
pub struct PlatformPreset {
    /// 协议中的稳定名称。
    pub name: &'static str,
    /// 展示名。
    pub label: &'static str,
    /// 展开后的 host triple 列表。
    pub hosts: &'static [&'static str],
}

/// 组件组预设，`components` 为空表示不限制组件。
#[derive(Debug, Clone, Copy)]
pub struct ComponentPreset {
    /// 协议中的稳定名称。
    pub name: &'static str,
    /// 展示名。
    pub label: &'static str,
    /// 展开后的 component 名称列表。
    pub components: &'static [&'static str],
}

/// 全部平台组。
pub const PLATFORM_PRESETS: &[PlatformPreset] = &[
    PlatformPreset {
        name: "all",
        label: "全部平台",
        hosts: &[PRESET_WILDCARD],
    },
    PlatformPreset {
        name: "linux-x86_64",
        label: "Linux x86_64",
        hosts: &["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"],
    },
    PlatformPreset {
        name: "linux-aarch64",
        label: "Linux aarch64",
        hosts: &["aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl"],
    },
    PlatformPreset {
        name: "linux-other",
        label: "Linux 其他架构",
        hosts: &[
            "arm-unknown-linux-gnueabi",
            "arm-unknown-linux-gnueabihf",
            "armv7-unknown-linux-gnueabihf",
            "i686-unknown-linux-gnu",
            "loongarch64-unknown-linux-gnu",
            "loongarch64-unknown-linux-musl",
            "powerpc-unknown-linux-gnu",
            "powerpc64-unknown-linux-gnu",
            "powerpc64-unknown-linux-musl",
            "powerpc64le-unknown-linux-gnu",
            "powerpc64le-unknown-linux-musl",
            "riscv64gc-unknown-linux-gnu",
            "riscv64gc-unknown-linux-musl",
            "s390x-unknown-linux-gnu",
            "aarch64-unknown-linux-ohos",
        ],
    },
    PlatformPreset {
        name: "windows-x86_64",
        label: "Windows x86_64",
        hosts: &[
            "x86_64-pc-windows-msvc",
            "x86_64-pc-windows-gnu",
            "x86_64-pc-windows-gnullvm",
        ],
    },
    PlatformPreset {
        name: "windows-aarch64",
        label: "Windows aarch64",
        hosts: &["aarch64-pc-windows-msvc", "aarch64-pc-windows-gnullvm"],
    },
    PlatformPreset {
        name: "windows-x86",
        label: "Windows i686",
        hosts: &["i686-pc-windows-msvc", "i686-pc-windows-gnu"],
    },
    PlatformPreset {
        name: "macos",
        label: "macOS",
        hosts: &["x86_64-apple-darwin", "aarch64-apple-darwin"],
    },
    PlatformPreset {
        name: "bsd-solaris",
        label: "BSD / Solaris",
        hosts: &[
            "x86_64-unknown-freebsd",
            "aarch64-unknown-freebsd",
            "x86_64-unknown-netbsd",
            "x86_64-pc-solaris",
            "sparcv9-sun-solaris",
            "x86_64-unknown-illumos",
        ],
    },
    PlatformPreset {
        name: "wasm",
        label: "WASM",
        hosts: &[
            "wasm32-unknown-unknown",
            "wasm32-unknown-emscripten",
            "wasm32-wasip1",
            "wasm32-wasip1-threads",
            "wasm32-wasip2",
            "wasm32v1-none",
        ],
    },
];

/// 全部组件组。
pub const COMPONENT_PRESETS: &[ComponentPreset] = &[
    ComponentPreset {
        name: "minimal",
        label: "最小工具链",
        components: &["rustc", "cargo", "rust-std"],
    },
    ComponentPreset {
        name: "standard",
        label: "标准工具链",
        components: &[
            "rustc",
            "cargo",
            "rust-std",
            "rust-docs",
            "rustfmt-preview",
            "clippy-preview",
        ],
    },
    ComponentPreset {
        name: "full",
        label: "全部组件",
        components: &[],
    },
];

/// 展开平台组名称。
///
/// 未知名称为空字符串时忽略，遇到未知名称返回 `RustupExportPresetInvalid`。
pub fn expand_platforms(names: &[String]) -> Result<BTreeSet<String>, AppError> {
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    for name in names {
        let key = name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let preset = PLATFORM_PRESETS
            .iter()
            .find(|preset| preset.name == key)
            .ok_or_else(|| unknown_preset("平台组", &key))?;
        for host in preset.hosts {
            hosts.insert((*host).to_owned());
        }
    }
    Ok(hosts)
}

/// 展开组件组名称；`full` 展开为空集合，表示不限制组件。
pub fn expand_components(names: &[String]) -> Result<BTreeSet<String>, AppError> {
    let mut components: BTreeSet<String> = BTreeSet::new();
    for name in names {
        let key = name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let preset = COMPONENT_PRESETS
            .iter()
            .find(|preset| preset.name == key)
            .ok_or_else(|| unknown_preset("组件组", &key))?;
        for component in preset.components {
            components.insert((*component).to_owned());
        }
    }
    Ok(components)
}

fn unknown_preset(kind: &str, name: &str) -> AppError {
    AppError::with_message(
        ErrorCode::RustupExportPresetInvalid,
        format!("未知的{kind}预设: {name}"),
    )
}
