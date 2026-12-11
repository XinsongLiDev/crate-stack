//! rustup 平台组与组件组的分组常量。
//!
//! 这里只提供「分组」这一份静态事实：`GET /api/rustup/catalog` 把它下发给前端，
//! 供平台选择面板按组快速勾选，最终仍由前端把具体的 host triple 与 component
//! 名称写进 `hostTriples` / `components`。服务端不再接受预设名称作为过滤条件，
//! 因此不存在「名称 → 取值」的展开逻辑。

/// 通配符：命中该维度的全部取值。
pub const MATRIX_WILDCARD: &str = "*";

/// 平台组。
#[derive(Debug, Clone, Copy)]
pub struct PlatformGroup {
    /// 稳定名称，作为前端分组的标识。
    pub name: &'static str,
    /// 展示名。
    pub label: &'static str,
    /// 分组包含的 host triple 列表。
    pub hosts: &'static [&'static str],
}

/// 组件组，`components` 为空表示不限制组件。
#[derive(Debug, Clone, Copy)]
pub struct ComponentGroup {
    /// 稳定名称，作为前端分组的标识。
    pub name: &'static str,
    /// 展示名。
    pub label: &'static str,
    /// 分组包含的 component 名称列表。
    pub components: &'static [&'static str],
}

/// 全部平台组。
pub const PLATFORM_GROUPS: &[PlatformGroup] = &[
    PlatformGroup {
        name: "all",
        label: "全部平台",
        hosts: &[MATRIX_WILDCARD],
    },
    PlatformGroup {
        name: "linux-x86_64",
        label: "Linux x86_64",
        hosts: &["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"],
    },
    PlatformGroup {
        name: "linux-aarch64",
        label: "Linux aarch64",
        hosts: &["aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl"],
    },
    PlatformGroup {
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
    PlatformGroup {
        name: "windows-x86_64",
        label: "Windows x86_64",
        hosts: &[
            "x86_64-pc-windows-msvc",
            "x86_64-pc-windows-gnu",
            "x86_64-pc-windows-gnullvm",
        ],
    },
    PlatformGroup {
        name: "windows-aarch64",
        label: "Windows aarch64",
        hosts: &["aarch64-pc-windows-msvc", "aarch64-pc-windows-gnullvm"],
    },
    PlatformGroup {
        name: "windows-x86",
        label: "Windows i686",
        hosts: &["i686-pc-windows-msvc", "i686-pc-windows-gnu"],
    },
    PlatformGroup {
        name: "macos",
        label: "macOS",
        hosts: &["x86_64-apple-darwin", "aarch64-apple-darwin"],
    },
    PlatformGroup {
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
    PlatformGroup {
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
pub const COMPONENT_GROUPS: &[ComponentGroup] = &[
    ComponentGroup {
        name: "minimal",
        label: "最小工具链",
        components: &["rustc", "cargo", "rust-std"],
    },
    ComponentGroup {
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
    ComponentGroup {
        name: "full",
        label: "全部组件",
        components: &[],
    },
];
