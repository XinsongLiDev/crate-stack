#!/usr/bin/env python3
"""RSP Manager 跨平台构建编排。

根据目标三元组自动设置 C 编译器 / linker / RUSTFLAGS。所有平台统一使用系统默认
分配器，可在 Linux 或 Windows 主机上运行（需 Python 3.9+ 与 Rust 1.94+）。
交叉工具链由 tools/bootstrap.py 安装到 tools/<dest>/。

用法：
    python3 tools/bootstrap.py                              # 安装当前主机所需工具
    python3 tools/build.py --list                           # 列出目标矩阵
    python3 tools/build.py --target x86_64-unknown-linux-musl
    python3 tools/build.py --all                            # 按本机能力构建全部目标
    python3 tools/build.py --target x86_64-pc-windows-gnu --no-package
    python tools/build.py --host windows-x86_64 --all       # Windows 主机打包全部目标

本脚本只负责 build + 调用 scripts/package.* 打包，不下载工具链。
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

ROOT = Path(__file__).resolve().parent.parent
TOOLS = ROOT / "tools"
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


def build_env(target: dict, host: str) -> tuple[dict, list[str]]:
    """返回 (env 增量, rustflags 列表)。"""
    triple = target["triple"]
    env: dict[str, str] = {}
    flags: list[str] = []
    tool_id, tool_host = HOST_OVERRIDES.get((host, triple), (target["c"], host))
    target_key = triple.replace("-", "_").upper()

    if tool_id == "zig":
        zig = tool_path("zig", tool_host)
        env["CC_" + triple.replace("-", "_")] = zig + " cc"
        env["ZIG_GLOBAL_CACHE_DIR"] = str(TOOLS / ".zig-cache")
        if target["linker"] is None and "linux-gnu" in triple:
            env["CARGO_TARGET_" + target_key + "_LINKER"] = zig + " cc"
            if triple.startswith("aarch64"):
                # 跳过旧 ARM 勘误修复参数（x86_64 不接受该 linker 参数）。
                flags += ["-C", "link-arg=-Wl,--no-fix-cortex-a53-843419"]
        elif "musl" in triple:
            # musl 链接必须用 rust-lld，zig cc 链接会注入重复的 _start。
            env["CARGO_TARGET_" + target_key + "_LINKER"] = "rust-lld"
    elif tool_id == "mingw-win32":
        gcc = tool_path("mingw-win32", tool_host)
        env["PATH"] = str(Path(gcc).parent).replace(chr(92), "/") + os.pathsep + os.environ.get("PATH", "")
        env["CC_" + triple.replace("-", "_")] = gcc
        env["CARGO_TARGET_" + target_key + "_LINKER"] = gcc
    elif tool_id == "llvm-mingw":
        target_prefix = "aarch64-w64-mingw32" if "aarch64" in triple else "x86_64-w64-mingw32"
        clang = str(TOOLS / spec_of("llvm-mingw", tool_host)["dest"] / "bin" / (target_prefix + "-clang")).replace(chr(92), "/")
        lib_dir = str(Path(clang).parent.parent / target_prefix / "lib").replace(chr(92), "/")
        env["CC_" + triple.replace("-", "_")] = clang
        env["CARGO_TARGET_" + target_key + "_LINKER"] = clang
        flags += ["-C", "link-arg=-L" + lib_dir]
        if "aarch64" in triple:
            # ARM64 目标机不自带 libunwind.dll，必须静态链接并静态化 CRT。
            flags += ["-C", "link-arg=-lunwind", "-C", "target-feature=+crt-static"]
    return env, flags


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
    parser.add_argument("--host", default=host_key(), help="主机键，默认自动识别")
    parser.add_argument("--profile", default="release", choices=["release", "debug"])
    parser.add_argument("--no-package", action="store_true", help="只构建不打包")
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

    cargo = shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / "cargo")
    host = args.host
    for target in targets:
        env, flags = build_env(target, host)
        cmd = [cargo, "build", "--locked", "-p", "rsp-server", "--target", target["triple"]]
        if args.profile == "release":
            cmd.append("--release")
        if flags:
            env["RUSTFLAGS"] = " ".join(flags) + (" " + env["RUSTFLAGS"] if env.get("RUSTFLAGS") else "")
        print(f"\n=== {target['triple']} (allocator=system) ===", flush=True)
        run(cmd, env)

        if args.no_package:
            continue
        # 打包脚本只接受 <triple> [binary] 两个位置参数，不传分配器变体。
        if sys.platform == "win32":
            run(["powershell", "-ExecutionPolicy", "Bypass", "-File", "scripts/package.ps1",
                 target["triple"]], env)
        else:
            run(["bash", "scripts/package.sh", target["triple"]], env)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
