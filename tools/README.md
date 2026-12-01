# 跨平台构建工具集成

## 本文档回答什么

如何在 Linux 或 Windows 主机上，用仓库自带的 `tools/` 脚本准备交叉工具链、构建 6 个目标三元组并打包。
二进制产物与下载缓存都不入库；`tools/` 只提交脚本、清单和本说明。

## 目录

| 路径 | 作用 |
| --- | --- |
| `tools/manifest.json` | 工具清单：zig 0.17.1、llvm-mingw 20261117、MinGW-w64 14.2.0、7-Zip 26.00；按主机键给出 URL、sha256、归档格式与解包目录 |
| `tools/bootstrap.py` | 下载、校验、解包到 `tools/<dest>/`；`tools/.cache/` 缓存原始压缩包，`tools/.manifest-state.json` 记录已安装状态 |
| `tools/build.py` | 按三元组设置 `CC_*` / linker / `RUSTFLAGS`，调用 `cargo build` 与 `scripts/package.*`；不下载工具链 |
| `tools/build.ps1` | Windows 主机入口：先 bootstrap 再 build.py |

被 `.gitignore` 排除、不入库：`tools/.cache/`、`tools/.manifest-state.json`、`tools/.zig-cache/`、
`tools/zig-*/`、`tools/llvm-mingw-*/`、`tools/mingw-*/`、`tools/7zip*/`、`tools/__pycache__/`。

## 主机准备

- Python 3.9+、Rust 1.94+、`rustup`；`rustup target add` 需要可写的 `RUSTUP_HOME`。
- Linux 主机可用 `python3 tools/build.py ...`；Windows 主机用 PowerShell `./tools/build.ps1 ...`。
- Windows 主机一次备齐所有主机工具变体：`python3 tools/bootstrap.py --all-hosts`；
  仅校验已下载缓存：`python3 tools/bootstrap.py --verify-only`。
- 需要 7z 解压 MinGW-w64 时，系统无 `7z` 会自动使用 `tools/7zip-linux/7zz`（Linux）或
  `tools/7zip/7zr.exe`（Windows，仅解压用）。

## 构建与打包

~~~bash
# 查看矩阵（不下载工具链）
python3 tools/build.py --list

# 安装当前主机所需的全部交叉工具链
python3 tools/bootstrap.py

# 单目标构建 + 打包
python3 tools/build.py --target x86_64-unknown-linux-musl

# 全部 6 个目标（按当前主机能力选择工具链）
python3 tools/build.py --all

# 只构建不打包
python3 tools/build.py --target aarch64-pc-windows-gnullvm --no-package
~~~

Windows 主机（PowerShell）：

~~~powershell
.\tools\build.ps1 -List
.\tools\build.ps1 -Target x86_64-pc-windows-gnu
.\tools\build.ps1 -All
~~~

`build.py --all` 在 Linux 主机交叉 Windows 时自动用 `llvm-mingw-linux` 与 `mingw-posix-linux`，
在 Windows 主机则用 `llvm-mingw-windows` 与 `mingw-win32`。产物仍由 `scripts/package.sh` /
`scripts/package.ps1` 生成，命名与 CI 一致：`dist/rsp-manager-<version>-<triple>.<ext>`。

## 工具链选择约定

| 目标 | C 编译器 | linker / RUSTFLAGS |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | `zig cc` | 系统默认 |
| `aarch64-unknown-linux-gnu` | `zig cc` | `zig cc` + `-Wl,--no-fix-cortex-a53-843419` |
| `x86_64-unknown-linux-musl` | `zig cc` | `rust-lld`（`zig cc` 链接会注入重复 `_start`） |
| `aarch64-unknown-linux-musl` | `zig cc` | `rust-lld` |
| `x86_64-pc-windows-gnu` | Windows 主机：MinGW-w64 `gcc`；Linux 主机：llvm-mingw `x86_64-w64-mingw32-clang`（niXman `posix` 归档是 Windows `.exe`，不能给 Linux 主机用） | 同左，`gcc` 或 `clang` |
| `aarch64-pc-windows-gnullvm` | llvm-mingw `aarch64-w64-mingw32-clang` | `clang` + `-lunwind` + `+crt-static` |

所有平台统一使用系统默认分配器；构建命令不传任何分配器 feature，产物不带分配器变体后缀。
运行约束见 [../docs/operations/packaging.md](../docs/operations/packaging.md)。
