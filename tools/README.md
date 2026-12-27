# 跨平台构建工具集成

## 本文档回答什么

如何在 Linux 或 Windows 主机上，用仓库自带的 `tools/` 脚本准备交叉工具链、构建 6 个目标三元组并打包。
二进制产物与下载缓存都不入库；`tools/` 只提交脚本、清单和本说明。

## 目录

| 路径 | 作用 |
| --- | --- |
| `tools/manifest.json` | 工具清单：zig 0.17.1、llvm-mingw 20261117、MinGW-w64 14.2.0、7-Zip 26.00；按主机键给出 URL、sha256、归档格式与解包目录 |
| `tools/bootstrap.py` | 下载、校验、解包到 `tools/<dest>/`；`tools/.cache/` 缓存原始压缩包，`tools/.manifest-state.json` 记录已安装状态 |
| `tools/build.py` | 按三元组设置 `CC_*` / linker / `RUSTFLAGS`，自动补齐缺失工具链与 `rustup target` 后调用 `cargo build`，再调用 `scripts/package.py` 打包；`--no-bootstrap` 可关闭自动准备 |
| `tools/build.ps1` | Windows 主机入口：探测 Python 并转发到 build.py（自动 bootstrap 由 build.py 完成） |

被 `.gitignore` 排除、不入库：`tools/.cache/`、`tools/.manifest-state.json`、`tools/.zig-cache/`、
`tools/.wrappers/`（构建时生成的 zig 适配器与 libgcc 替身）、`tools/zig-*/`、`tools/llvm-mingw-*/`、
`tools/mingw-*/`、`tools/7zip*/`、`tools/__pycache__/`。

## 主机准备

- Python 3.9+、Rust 1.94+、`rustup`；`rustup target add` 需要可写的 `RUSTUP_HOME`。
- Linux 主机可用 `python3 tools/build.py ...`；Windows 主机用 PowerShell `./tools/build.ps1 ...`。
- Windows 主机一次备齐所有主机工具变体：`python3 tools/bootstrap.py --all-hosts`；
  仅校验已下载缓存：`python3 tools/bootstrap.py --verify-only`。
- 解压 .7z 格式的 MinGW-w64 工具链前，`bootstrap.py` 会自动下载并安装**运行 bootstrap 的主机**所需的
  7-Zip：Linux 主机用 `tools/7zip-linux/7zz`，Windows 主机用 `tools/7zip/7zr.exe`（仅解压用），
  不再要求系统预装 `7z` / `7za`；系统 `7z` 只在本地自动工具缺失时兜底。
  `--host` 表示要安装的工具目标主机，解压程序始终按当前运行主机选择。
- `tools/build.py` 构建前会自动调用 `bootstrap.py` 安装缺失的交叉工具链，并对每个目标执行
  `rustup target add`（已安装则跳过），不需要手工先跑 bootstrap。
- 打包由纯 Python 标准库实现的 `scripts/package.py` 完成（`scripts/package.sh` / `scripts/package.ps1`
  只是薄包装），不依赖系统 `zip` / `tar` / `sha256sum` / `stat` / `sed` / `7z` 或 PowerShell 压缩命令；
  Linux 与 Windows 主机都能为任意目标生成正确格式的发行包。
- `tools/bootstrap.py`、`tools/build.py` 与 `scripts/package.py` 会把 stdout/stderr 重新配置为 UTF-8；
  Windows 主机在 PowerShell 中重定向输出到文件或 CI 日志时不会再因默认代码页打印中文失败。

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
在 Windows 主机则用 `llvm-mingw-windows` 与 `mingw-win32`。打包统一由 `scripts/package.py` 生成
（`package.sh` / `package.ps1` 仅转发参数），目标是否含 `windows` 决定可执行文件后缀与归档格式
（zip / tar.gz），命名与 CI 一致：`dist/cratestack-<version>-<triple>.<ext>`。

也可以直接单独打包（不编译、不下载工具链）：

~~~bash
# Linux 主机打 Windows 目标（zip）
python3 scripts/package.py x86_64-pc-windows-gnu target/x86_64-pc-windows-gnu/release/cratestack-server.exe
# 默认从 target/<triple>/release/ 取二进制
bash scripts/package.sh x86_64-unknown-linux-gnu
~~~

~~~powershell
# Windows 主机打 Linux 目标（tar.gz）
powershell -ExecutionPolicy Bypass -File scripts/package.ps1 aarch64-unknown-linux-gnu
~~~

## 工具链选择约定

| 目标 | C 编译器 | 归档器（`AR_*` / `RANLIB_*`） | linker / RUSTFLAGS |
| --- | --- | --- | --- |
| `x86_64-unknown-linux-gnu` | `zig cc`（经适配器） | `zig ar` / `zig ranlib`（经适配器） | 同 C 编译器 |
| `aarch64-unknown-linux-gnu` | `zig cc`（经适配器） | `zig ar` / `zig ranlib`（经适配器） | 同 C 编译器 |
| `x86_64-unknown-linux-musl` | `zig cc`（经适配器） | `zig ar` / `zig ranlib`（经适配器） | `rust-lld`（`zig cc` 链接会注入重复 `_start`） |
| `aarch64-unknown-linux-musl` | `zig cc`（经适配器） | `zig ar` / `zig ranlib`（经适配器） | `rust-lld` |
| `x86_64-pc-windows-gnu` | Windows 主机：MinGW-w64 `gcc`；Linux 主机：llvm-mingw `x86_64-w64-mingw32-clang`（niXman `posix` 归档是 Windows `.exe`，不能给 Linux 主机用） | Windows 主机 `ar.exe` / `ranlib.exe`；Linux 主机 `x86_64-w64-mingw32-ar` / `-ranlib` | 同左，`gcc` 或 `clang` |
| `aarch64-pc-windows-gnullvm` | llvm-mingw `aarch64-w64-mingw32-clang` | `aarch64-w64-mingw32-ar` / `-ranlib` | `clang` + `-lunwind` + `+crt-static` |

归档器必须显式指定：cc-rs 对非 wasm / android 目标不会去 `PATH` 里搜索 `llvm-ar`，只认裸名
`ar` / `ranlib`，缺失时报 `error occurred in cc-rs: failed to find tool "ar": program not found`。
`tools/build.py` 因此为每个目标设置 `AR_<target>` 与 `RANLIB_<target>`（下划线形式的目标三元组）。

`zig cc` 不能直接写进 `CC_*` / `CARGO_TARGET_*_LINKER`：这两个环境变量不接受带空格的命令，
rustc 会报 `linker ... zig cc not found`。`tools/build.py` 因此在 `tools/.wrappers/` 下生成
无空格的适配器脚本（不入库），它做三件改写：

1. 丢弃 cc-rs / rustc 传进来的 `--target=<Rust 三元组>` 与 `-target <Rust 三元组>`，改用自己的
   `--target=<arch>-linux-<abi>`（zig 不认识 Rust 三元组，直接传会报 `UnknownOperatingSystem`）。
2. 剔除 `--fix-cortex-a53-843419` 与 `--no-fix-cortex-a53-843419`：aarch64-gnu 的 rustc 默认会追加前者，
   而 zig 的链接器对两者都报 `unsupported linker arg`。
   注意 rustc 链接时会把这些参数写进 `@response-file` 整体传入，只在 `argv` 上过滤无效；
   适配器必须先展开 `@file`、逐行过滤，再以普通参数交给 zig。
3. 原样返回 zig 的退出码。cc-rs 用 `-?` 的退出码判断编译器家族，而 `os.execv` 在 Windows 上会把
   子进程退出码丢成 `0`；退出码一旦变成 0，cc-rs 就把 `zig cc` 误判成 MSVC，注入 `-nologo` /
   `/Zc:*` 与 `--` 分隔符，报 `error: unknown clang option: "--"`。适配器因此改用 `subprocess`
   转发并显式 `sys.exit(returncode)`。

`zig ar` / `zig ranlib` 走同一套适配器（`mode` 为 `ar` / `ranlib`）：它们不接受 `--target`，
适配器在非 `cc` 模式下原样透传参数，只做退出码转发。

Linux 主机交叉 `x86_64-pc-windows-gnu` 时，llvm-mingw 没有 `libgcc.a` / `libgcc_eh.a`，而该目标的
rustc 链接行硬编码了 `-lgcc` 与 `-lgcc_eh`；`tools/build.py` 用 clang 的 `libclang_rt.builtins` 与
`libunwind.a` 在 `tools/.wrappers/gcclibs/` 下生成同名替身，并把 llvm-mingw 的 `bin` 加入 `PATH`
供 cc-rs 调用 `x86_64-w64-mingw32-dlltool`。

所有平台统一使用系统默认分配器；构建命令不传任何分配器 feature，产物不带分配器变体后缀。
运行约束见 [../docs/operations/packaging.md](../docs/operations/packaging.md)。
