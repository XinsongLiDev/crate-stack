#!/usr/bin/env python3
"""CrateStack 跨平台构建编排。

根据目标三元组自动设置 C 编译器 / linker / RUSTFLAGS。所有平台统一使用系统默认
分配器，可在 Linux 或 Windows 主机上运行（需 Python 3.9+ 与 Rust 1.94+）。
交叉工具链由 tools/bootstrap.py 安装到 tools/<dest>/。

用法：
    python3 tools/bootstrap.py                              # 安装当前主机所需工具
    python3 tools/build.py --list                           # 列出目标矩阵
    python3 tools/build.py --target x86_64-unknown-linux-musl
    python3 tools/build.py --all                            # 按本机能力构建全部目标
    python3 tools/build.py --target x86_64-pc-windows-gnu --no-package

本脚本构建前会自动调用 tools/bootstrap.py 补齐缺失的交叉工具链并执行 rustup target add，
然后调用 scripts/package.py 打包；--no-bootstrap 可关闭自动准备。打包不依赖系统
zip / tar / sha256sum / 7z，也不依赖 PowerShell 压缩命令。--host 默认自动识别当前运行
主机，一般无需指定；跨主机打包请直接调用 scripts/package.py 或其 .sh / .ps1 包装。
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

# Windows 重定向输出到文件时默认编码可能是 cp1252，中文提示会触发 UnicodeEncodeError。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent.parent
TOOLS = ROOT / "tools"
WRAPPERS = TOOLS / ".wrappers"
MANIFEST = json.loads((TOOLS / "manifest.json").read_text(encoding="utf-8"))

# 目标 -> 平台策略。只维护 C 工具链选择，避免命令行粘贴易错的环境变量。
TARGETS = [
    {"triple": "x86_64-unknown-linux-gnu", "c": "zig", "linker": None},
    {"triple": "aarch64-unknown-linux-gnu", "c": "zig", "linker": None},
    {"triple": "x86_64-unknown-linux-musl", "c": "zig", "linker": "rust-lld"},
    {"triple": "aarch64-unknown-linux-musl", "c": "zig", "linker": "rust-lld"},
    {"triple": "x86_64-pc-windows-gnu", "c": "mingw-win32", "linker": None},
    {"triple": "aarch64-pc-windows-gnullvm", "c": "llvm-mingw", "linker": None},
]

# 交叉工具链覆盖：Windows 主机不能运行 ELF 工具链，Linux 主机交叉 Windows 时用 Linux 版工具。
HOST_OVERRIDES = {
    ("linux-x86_64", "aarch64-pc-windows-gnullvm"): ("llvm-mingw", "linux-x86_64"),
    # niXman 的 posix 归档是 Windows .exe（posix 指线程模型），Linux 主机改用 llvm-mingw。
    ("linux-x86_64", "x86_64-pc-windows-gnu"): ("llvm-mingw", "linux-x86_64"),
}

# zig 不认识 Rust 三元组（--target=aarch64-unknown-linux-gnu 报 UnknownOperatingSystem），
# 它要的是自己的目标查询形式，把 -unknown- 段去掉即可。
ZIG_TARGET_QUERY = {
    "x86_64-unknown-linux-gnu": "x86_64-linux-gnu",
    "aarch64-unknown-linux-gnu": "aarch64-linux-gnu",
    "x86_64-unknown-linux-musl": "x86_64-linux-musl",
    "aarch64-unknown-linux-musl": "aarch64-linux-musl",
}

# zig 的链接器不接受这两个 ld 参数：aarch64-gnu 目标 rustc 默认会追加 --fix-cortex-a53-843419，
# 而 --no-fix 变体同样不被识别，因此包装脚本把两者一并剔除。
ZIG_DROPPED_LINK_ARGS = (
    "-Wl,--fix-cortex-a53-843419",
    "-Wl,--no-fix-cortex-a53-843419",
    "--fix-cortex-a53-843419",
    "--no-fix-cortex-a53-843419",
)

ZIG_WRAPPER_TEMPLATE = '''#!/usr/bin/env python3
"""由 tools/build.py 生成，勿手工编辑。

zig 工具适配器：把 cc / ar / ranlib 三种调用统一转发给 zig，并做必要的参数改写。

1. --target=<Rust 三元组> 与 -target <Rust 三元组>：zig 只认自己的目标查询形式，
   丢弃后改用固定的 --target={zig_target}（仅 cc 模式）。
2. --fix-cortex-a53-843419 系列：zig 的链接器不识别，全部剔除（仅 cc 模式）。
   rustc 链接时会把参数写进 @response-file 整体传入，因此必须展开响应文件逐条改写，
   只在 argv 上过滤是无效的。
3. 退出码必须原样返回。cc-rs 用 `-?` 的退出码判断编译器家族：zig cc 对该参数
   退出码为 1，而 os.execv 在 Windows 上会把子进程退出码丢成 0，导致 cc-rs 把
   zig cc 误判成 MSVC，进而注入 -nologo / /Zc:* 与 `--` 分隔符，报
   `unknown clang option: "--"`。这里改用 subprocess 转发并显式传递 returncode。
"""
import os
import subprocess
import sys
import tempfile

ZIG = {zig_bin!r}
ZIG_TARGET = {zig_target!r}
MODE = {mode!r}
DROPPED = {dropped!r}


def rewrite(argv):
    kept = []
    skip_next = False
    for arg in argv:
        if skip_next:
            skip_next = False
            continue
        if arg == "-target":
            skip_next = True
            continue
        if arg.startswith("--target="):
            continue
        if arg in DROPPED:
            continue
        kept.append(arg)
    return kept


def expand_response_files(argv):
    """把 @file 展开成真实参数，并返回 (展开后的参数, 临时文件列表)。

    rustc 在命令行长度受限时用 @response-file 传链接参数，zig 自己也支持 @file，
    但 zig 会原样读取其中的 `-Wl,--fix-cortex-a53-843419` 并报 unsupported linker arg，
    所以必须由适配器先展开、过滤、再以普通参数传给 zig。
    """
    expanded = []
    temps = []
    for arg in argv:
        if not arg.startswith("@") or len(arg) == 1:
            expanded.append(arg)
            continue
        path = arg[1:]
        try:
            with open(path, encoding="utf-8", errors="surrogateescape") as handle:
                content = handle.read()
        except OSError:
            expanded.append(arg)
            continue
        lines = [line for line in content.splitlines() if line.strip()]
        filtered = [line for line in lines if line.strip() not in DROPPED]
        if len(filtered) == len(lines):
            # 没有需要剔除的参数，直接沿用原响应文件，避免重复落盘。
            expanded.append(arg)
            continue
        handle = tempfile.NamedTemporaryFile(
            "w", suffix=".cratestack", delete=False, encoding="utf-8", errors="surrogateescape"
        )
        with handle:
            handle.write(chr(10).join(filtered) + chr(10))
        temps.append(handle.name)
        expanded.append("@" + handle.name)
    return expanded, temps


def main():
    argv = sys.argv[1:]
    temps = []
    if MODE == "cc":
        argv, temps = expand_response_files(argv)
        argv = rewrite(argv)
        cmd = [ZIG, "cc", "--target=" + ZIG_TARGET, *argv]
    else:
        cmd = [ZIG, MODE, *argv]
    try:
        code = subprocess.run(cmd).returncode
    finally:
        for name in temps:
            try:
                os.unlink(name)
            except OSError:
                pass
    sys.exit(code)


if __name__ == "__main__":
    main()
'''

POSIX_SHIM_TEMPLATE = """#!/bin/sh
# 由 tools/build.py 生成：把 zig 适配器包成无空格路径，供 CC_* / AR_* / RANLIB_* / *_LINKER 使用。
exec {python} {script} "$@"
"""

WINDOWS_SHIM_TEMPLATE = """@echo off
rem 由 tools/build.py 生成：把 zig 适配器包成无空格路径，供 CC_* / AR_* / RANLIB_* / *_LINKER 使用。
"{python}" "{script}" %*
exit /b %ERRORLEVEL%
"""


def host_key() -> str:
    system = platform.system().lower()
    machine = platform.machine().lower()
    arch = "x86_64" if machine in ("x86_64", "amd64") else machine
    return f"{system}-{arch}"


def spec_of(tool_id: str, host: str) -> dict:
    tool = next(t for t in MANIFEST["tools"] if t["id"] == tool_id)
    spec = tool["hosts"].get(host) or next(iter(tool["hosts"].values()))
    return spec


def tool_path(tool_id: str, host: str) -> str:
    return str(TOOLS / spec_of(tool_id, host)["dest"] / spec_of(tool_id, host)["bin"]).replace(chr(92), "/")


def posix(path: str) -> str:
    return path.replace(chr(92), "/")


def zig_wrapper(triple: str, host: str, tool_host: str, mode: str = "cc") -> str:
    """生成（或复用）zig 适配器，返回可直接写进 CC_* / AR_* / RANLIB_* / *_LINKER 的脚本路径。

    mode 取 cc / ar / ranlib；ar 与 ranlib 与目标三元组无关，共用同一个适配器。
    """
    zig_bin = tool_path("zig", tool_host)
    zig_target = ZIG_TARGET_QUERY[triple]
    name = f"zig-{zig_target}" if mode == "cc" else f"zig-{mode}"
    WRAPPERS.mkdir(parents=True, exist_ok=True)
    script = WRAPPERS / f"{name}.py"
    script.write_text(
        ZIG_WRAPPER_TEMPLATE.format(
            zig_bin=zig_bin,
            zig_target=zig_target,
            mode=mode,
            dropped=ZIG_DROPPED_LINK_ARGS,
        ),
        encoding="utf-8",
    )
    if host.startswith("windows"):
        shim = WRAPPERS / f"{name}.cmd"
        shim.write_text(
            WINDOWS_SHIM_TEMPLATE.format(python=sys.executable, script=script),
            encoding="utf-8",
        )
        return str(shim)
    shim = WRAPPERS / f"{name}.sh"
    shim.write_text(
        POSIX_SHIM_TEMPLATE.format(python=posix(sys.executable or "python3"), script=posix(str(script))),
        encoding="utf-8",
    )
    shim.chmod(0o755)
    return str(shim)


def archiver_paths(bin_dir: Path, prefix: str, tool_host: str) -> tuple[str, str]:
    """返回交叉工具链 (ar, ranlib) 的绝对路径。

    cc-rs 对非 wasm / android 目标不会去 PATH 里找 llvm-ar，只认 `ar` 与 `ranlib`，
    因此必须显式通过 AR_<target> / RANLIB_<target> 指定。llvm-mingw 的归档器名带
    目标前缀，MinGW-w64 的 `ar.exe` / `ranlib.exe` 不带前缀。`.exe` 后缀由工具链所在
    主机变体（tool_host）决定，而不是运行主机：Linux 版工具链的文件不带 `.exe`。
    """
    exe = ".exe" if tool_host.startswith("windows") else ""
    ar = bin_dir / f"{prefix}ar{exe}"
    ranlib = bin_dir / f"{prefix}ranlib{exe}"
    if not ar.is_file() or not ranlib.is_file():
        raise SystemExit(f"交叉工具链缺少归档器：{ar} / {ranlib}")
    return posix(str(ar)), posix(str(ranlib))


def gnu_runtime_shims(root: Path, target_prefix: str) -> str:
    """为 llvm-mingw 生成 GNU ABI 需要的 libgcc / libgcc_eh 替身，返回其目录。

    x86_64-pc-windows-gnu 的 rustc 链接行里硬编码了 -lgcc 与 -lgcc_eh，llvm-mingw 不提供
    这两个归档：前者用 clang 的 compiler-rt builtins 顶替，后者用 libunwind 顶替
    （它导出 _Unwind_* 与 _GCC_specific_handler）。
    """
    shims = WRAPPERS / "gcclibs"
    shims.mkdir(parents=True, exist_ok=True)
    builtins = sorted((root / "lib" / "clang").glob("*/lib/windows/libclang_rt.builtins-x86_64.a"))
    if not builtins:
        raise SystemExit("llvm-mingw 缺少 compiler-rt builtins，无法为 GNU ABI 目标提供 libgcc")
    pairs = [
        (shims / "libgcc.a", builtins[-1]),
        (shims / "libgcc_eh.a", root / target_prefix / "lib" / "libunwind.a"),
    ]
    for link, source in pairs:
        if not source.is_file():
            raise SystemExit(f"缺少 {source}，无法为 GNU ABI 目标生成 {link.name}")
        if link.exists() or link.is_symlink():
            link.unlink()
        link.symlink_to(source)
    return posix(str(shims))


def build_env(target: dict, host: str) -> tuple[dict, list[str]]:
    """返回 (env 增量, rustflags 列表)。"""
    triple = target["triple"]
    env: dict[str, str] = {}
    flags: list[str] = []
    tool_id, tool_host = HOST_OVERRIDES.get((host, triple), (target["c"], host))
    target_key = triple.replace("-", "_").upper()

    if tool_id == "zig":
        env["ZIG_GLOBAL_CACHE_DIR"] = str(TOOLS / ".zig-cache")
        wrapper = zig_wrapper(triple, host, tool_host)
        env["CC_" + triple.replace("-", "_")] = wrapper
        # zig ar / ranlib 与目标三元组无关，各目标共用；cc-rs 不会自己找 llvm-ar，
        # 缺这两个变量会报 `failed to find tool "ar": program not found`。
        env["AR_" + triple.replace("-", "_")] = zig_wrapper(triple, host, tool_host, mode="ar")
        env["RANLIB_" + triple.replace("-", "_")] = zig_wrapper(triple, host, tool_host, mode="ranlib")
        if target["linker"] is None and "linux-gnu" in triple:
            # zig cc 既作 C 编译器也作链接器，保证 GLIBC 符号版本可控。
            env["CARGO_TARGET_" + target_key + "_LINKER"] = wrapper
        elif "musl" in triple:
            # musl 链接必须用 rust-lld，zig cc 链接会注入重复的 _start。
            env["CARGO_TARGET_" + target_key + "_LINKER"] = "rust-lld"
    elif tool_id == "mingw-win32":
        gcc = tool_path("mingw-win32", tool_host)
        bin_dir = Path(gcc).parent
        env["PATH"] = posix(str(bin_dir)) + os.pathsep + os.environ.get("PATH", "")
        env["CC_" + triple.replace("-", "_")] = gcc
        env["CARGO_TARGET_" + target_key + "_LINKER"] = gcc
        ar, ranlib = archiver_paths(bin_dir, "", host)
        env["AR_" + triple.replace("-", "_")] = ar
        env["RANLIB_" + triple.replace("-", "_")] = ranlib
    elif tool_id == "llvm-mingw":
        target_prefix = "aarch64-w64-mingw32" if "aarch64" in triple else "x86_64-w64-mingw32"
        bin_dir = TOOLS / spec_of("llvm-mingw", tool_host)["dest"] / "bin"
        clang = posix(str(bin_dir / (target_prefix + "-clang" + (".exe" if tool_host.startswith("windows") else ""))))
        lib_dir = posix(str(bin_dir.parent / target_prefix / "lib"))
        env["CC_" + triple.replace("-", "_")] = clang
        env["CARGO_TARGET_" + target_key + "_LINKER"] = clang
        ar, ranlib = archiver_paths(bin_dir, target_prefix + "-", tool_host)
        env["AR_" + triple.replace("-", "_")] = ar
        env["RANLIB_" + triple.replace("-", "_")] = ranlib
        flags += ["-C", "link-arg=-L" + lib_dir]
        if triple == "x86_64-pc-windows-gnu":
            # GNU ABI 目标由 rustc 硬编码 -lgcc / -lgcc_eh，而 llvm-mingw 没有这两个归档；
            # 用 clang 的 builtins 顶替 libgcc，用 libunwind 顶替 libgcc_eh。同时把
            # llvm-mingw 的 bin 放进 PATH，供 cc-rs 调用 x86_64-w64-mingw32-dlltool。
            flags += ["-C", "link-arg=-L" + gnu_runtime_shims(bin_dir.parent, target_prefix)]
            env["PATH"] = posix(str(bin_dir)) + os.pathsep + os.environ.get("PATH", "")
        if "aarch64" in triple:
            # ARM64 目标机不自带 libunwind.dll，必须静态链接并静态化 CRT。
            flags += ["-C", "link-arg=-lunwind", "-C", "target-feature=+crt-static"]
    return env, flags


def tool_ready(tool_id: str, host: str) -> bool:
    tool = next(t for t in MANIFEST["tools"] if t["id"] == tool_id)
    spec = tool["hosts"].get(host)
    if spec is None:
        return False
    if not (TOOLS / spec["dest"] / spec["bin"]).exists():
        return False
    state_path = TOOLS / ".manifest-state.json"
    try:
        state = json.loads(state_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    return state.get(f"{tool_id}/{host}") == spec["url"]


def required_tool_ids(targets: list[dict], host: str) -> list[str]:
    ids: list[str] = []
    for target in targets:
        tool_id, _ = HOST_OVERRIDES.get((host, target["triple"]), (target["c"], host))
        if tool_id not in ids:
            ids.append(tool_id)
    return ids


def ensure_rust_target(triple: str) -> None:
    exe_suffix = ".exe" if os.name == "nt" else ""
    rustup = shutil.which("rustup")
    if not rustup:
        candidate = Path.home() / ".cargo" / "bin" / f"rustup{exe_suffix}"
        rustup = str(candidate) if candidate.exists() else None
    if not rustup:
        print(f"警告：未找到 rustup，跳过自动安装 Rust 目标 {triple}（请先安装 rustup）", flush=True)
        return
    try:
        listed = subprocess.run(
            [rustup, "target", "list", "--installed"],
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        print(f"警告：无法执行 rustup，跳过自动安装 Rust 目标 {triple}", flush=True)
        return
    if listed.returncode != 0:
        print(f"警告：rustup target list 失败，跳过自动安装 Rust 目标 {triple}", flush=True)
        return
    if triple in listed.stdout.split():
        return
    print(f"== 自动安装 Rust 目标 {triple} ==", flush=True)
    run([rustup, "target", "add", triple])


def run(cmd: list[str], env: dict | None = None, cwd: Path = ROOT) -> None:
    full = dict(os.environ)
    if env:
        full.update({k: str(v) for k, v in env.items()})
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=cwd, env=full, check=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", help="目标三元组（与 --all 互斥）")
    parser.add_argument("--all", action="store_true", help="构建全部目标")
    parser.add_argument("--list", action="store_true", help="列出目标矩阵")
    parser.add_argument(
        "--host",
        default=host_key(),
        help="运行主机的工具变体键（默认自动识别，一般无需指定；跨主机打包用 scripts/package.py）",
    )
    parser.add_argument("--profile", default="release", choices=["release", "debug"])
    parser.add_argument("--no-package", action="store_true", help="只构建不打包")
    parser.add_argument("--no-bootstrap", action="store_true", help="跳过自动下载交叉工具链与 rustup target")
    args = parser.parse_args()

    if args.list:
        for t in TARGETS:
            print(f"{t['triple']:<38} allocator=system  c={t['c']}")
        return 0

    if not args.all and not args.target:
        parser.error("必须指定 --target 或 --all（或用 --list 查看矩阵）")
    targets = TARGETS if args.all else [t for t in TARGETS if t["triple"] == args.target]
    if not targets:
        parser.error(f"未知目标: {args.target}")

    cargo = shutil.which("cargo")
    if not cargo:
        cargo = str(Path.home() / ".cargo" / "bin" / f"cargo{'.exe' if os.name == 'nt' else ''}")
    host = args.host
    if not args.no_bootstrap:
        missing = [tool_id for tool_id in required_tool_ids(targets, host) if not tool_ready(tool_id, host)]
        if missing:
            print(f"== 自动引导缺失工具链：{', '.join(missing)} ==", flush=True)
            run([sys.executable, str(TOOLS / "bootstrap.py"), "--host", host, "--tool", *missing])
        for target in targets:
            ensure_rust_target(target["triple"])
    for target in targets:
        env, flags = build_env(target, host)
        cmd = [cargo, "build", "--locked", "-p", "cratestack-server", "--target", target["triple"]]
        if args.profile == "release":
            cmd.append("--release")
        if flags:
            env["RUSTFLAGS"] = " ".join(flags) + (" " + env["RUSTFLAGS"] if env.get("RUSTFLAGS") else "")
        print(f"\n=== {target['triple']} (allocator=system) ===", flush=True)
        run(cmd, env)

        if args.no_package:
            continue
        # 统一调用纯 Python 打包器：Linux / Windows 主机都能为任意目标生成正确归档格式，
        # 不依赖 PowerShell 压缩命令或系统 zip / tar / sha256sum。
        run([sys.executable, str(ROOT / "scripts" / "package.py"), target["triple"]], env)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
