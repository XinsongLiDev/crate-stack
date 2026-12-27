#!/usr/bin/env python3
"""CrateStack 跨平台构建工具 Bootstrap。

从 tools/manifest.json 读取工具清单，按当前主机平台下载、校验（有 sha256 时）并解包到
tools/<dest>/。下载缓存放在 tools/.cache/，解包后的工具链不入库。重复运行是幂等的：
已有对应可执行文件且在 tools/.manifest-state.json 中记录了相同 URL 时会跳过。

用法：
    python3 tools/bootstrap.py                 # 当前主机所需全部工具
    python3 tools/bootstrap.py --host windows-x86_64 --all-hosts  # 任意主机下载全部工具
    python3 tools/bootstrap.py --tool zig llvm-mingw              # 只装指定工具
    python3 tools/bootstrap.py --verify-only                      # 仅校验已缓存压缩包

解压 .7z（MinGW-w64）前会自动下载并安装当前主机（Linux 用 7zz、Windows 用 7zr.exe）
的 7-Zip 到 tools/<dest>/，不依赖系统已安装的 7z/7za；--host 指定的是要安装的工具目标主机，
解压程序始终按运行 bootstrap 的主机选择。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

# Windows 重定向输出到文件时默认编码可能是 cp1252，中文提示会触发 UnicodeEncodeError；
# 统一把标准输出/错误切换为 UTF-8，保证 build/bootstrap/package 在 CI 与日志重定向下可用。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent
MANIFEST = ROOT / "manifest.json"
CACHE = ROOT / ".cache"
STATE = ROOT / ".manifest-state.json"


def host_key() -> str:
    system = platform.system().lower()
    machine = platform.machine().lower()
    arch = "x86_64" if machine in ("x86_64", "amd64") else machine
    if system == "linux" and arch == "x86_64":
        return "linux-x86_64"
    if system == "windows" and arch == "x86_64":
        return "windows-x86_64"
    return f"{system}-{arch}"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def find_tool(manifest: dict, tool_id: str, host: str) -> tuple[dict, dict] | None:
    for tool in manifest["tools"]:
        if tool["id"] != tool_id:
            continue
        spec = tool["hosts"].get(host)
        if spec is not None:
            return tool, spec
    return None


def local_7zip_path(manifest: dict, host: str) -> Path | None:
    found = find_tool(manifest, "7zip", host)
    if found is None:
        return None
    _, spec = found
    candidate = ROOT / spec["dest"] / spec["bin"]
    return candidate if candidate.exists() else None


def extract(archive: Path, archive_type: str, dest: Path, strip: int, seven_zip: str | None = None) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True, exist_ok=True)

    def safe_target(rel: Path) -> Path:
        parts = rel.parts
        if '..' in parts or rel.is_absolute() or (len(parts) > 1 and parts[0] in (str(rel.anchor), '/')):
            raise RuntimeError(f'归档条目包含不安全路径: {rel}')
        selected = parts[strip:] if len(parts) > strip else (rel.name,)
        candidate = dest.joinpath(*selected).resolve()
        root = dest.resolve()
        if root != candidate and root not in candidate.parents:
            raise RuntimeError(f'归档条目逃逸目标目录: {rel}')
        return candidate


    if archive_type == "zip":
        with zipfile.ZipFile(archive) as zf:
            for info in zf.infolist():
                if info.is_dir():
                    continue
                rel = Path(info.filename)
                target = safe_target(rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                with zf.open(info) as src, target.open("wb") as out:
                    shutil.copyfileobj(src, out)
                mode = (info.external_attr >> 16) & 0o777
                if mode & 0o111:
                    target.chmod(mode | 0o644)
    elif archive_type in ("tar.xz", "tar.gz", "tgz"):
        with tarfile.open(archive, "r:*") as tf:
            for member in tf.getmembers():
                rel = Path(member.name)
                target = safe_target(rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                if member.issym():
                    # llvm-mingw 的 *-clang 入口全是符号链接，必须重建，否则工具链不可用。
                    if target.is_symlink() or target.exists():
                        target.unlink()
                    target.symlink_to(member.linkname)
                elif member.isfile():
                    src = tf.extractfile(member)
                    if src is None:
                        continue
                    with src, target.open("wb") as out:
                        shutil.copyfileobj(src, out)
                    if member.mode & 0o111:
                        target.chmod(member.mode | 0o644)
    elif archive_type == "7z":
        # 优先使用 bootstrap 自动下载到 tools/<dest>/ 的 7-Zip；系统 7z 只作缺省兜底，
        # 这样 Linux / Windows 主机都不要求预装 7z。
        sevenz = seven_zip or ""
        if not sevenz:
            local = ROOT / "7zip" / "7zr.exe" if os.name == "nt" else ROOT / "7zip-linux" / "7zz"
            if local.exists():
                sevenz = str(local)
        if not sevenz:
            sevenz = shutil.which("7z") or shutil.which("7za") or shutil.which("7zz") or ""
        if not sevenz:
            raise RuntimeError("缺少 7-Zip 解压程序；bootstrap 会自动下载当前主机所需的 7-Zip，请检查下载是否失败")
        subprocess.run([sevenz, "x", "-y", f"-o{dest}", str(archive)], check=True, stdout=subprocess.DEVNULL)
        if strip:
            # 7z 归档通常顶层是一个目录，将其中的内容上移一层。
            entries = list(dest.iterdir())
            if len(entries) == 1 and entries[0].is_dir():
                top = entries[0]
                for item in top.iterdir():
                    shutil.move(str(item), str(dest / item.name))
                top.rmdir()
    elif archive_type == "exe":
        target = dest / archive.name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(archive, target)
    else:
        raise ValueError(f"不支持的归档类型: {archive_type}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default=host_key(), help="目标主机键，如 linux-x86_64 / windows-x86_64")
    parser.add_argument("--tool", nargs="*", help="只安装指定工具 id")
    parser.add_argument("--all-hosts", action="store_true", help="安装清单中所有主机变体（供打包机一次备齐）")
    parser.add_argument("--verify-only", action="store_true", help="仅校验缓存")
    args = parser.parse_args()

    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    CACHE.mkdir(parents=True, exist_ok=True)
    state = json.loads(STATE.read_text(encoding="utf-8")) if STATE.exists() else {}
    failures = []

    # 选择任务时 --host 表示“要安装哪台主机的工具变体”，而解压 .7z 用的是
    # 当前运行 bootstrap 的主机（runner_host）的工具：Linux 主机可用 7zz 解压
    # windows-x86_64 变体的 .7z，Windows 主机可用 7zr.exe 解压 linux-x86_64 变体。
    runner_host = host_key()
    tasks: list[tuple[dict, str, dict]] = []
    for tool in manifest["tools"]:
        if args.tool and tool["id"] not in args.tool:
            continue
        hosts = tool["hosts"] if args.all_hosts else {args.host: tool["hosts"].get(args.host)}
        for host, spec in hosts.items():
            if spec is None:
                print(f"[skip] {tool['id']} 无 {host} 变体")
                continue
            tasks.append((tool, host, spec))

    # 只要本次需要解包 .7z 且本机还没有 7z 工具，就自动把当前主机的 7zip 任务
    # 加入队首先安装；即使 --tool 只指定了 mingw-win32 也不依赖系统 7z。
    if not args.verify_only and any(spec.get("archive") == "7z" for _, _, spec in tasks):
        if local_7zip_path(manifest, runner_host) is None:
            found = find_tool(manifest, "7zip", runner_host)
            if found is None:
                failures.append(f"清单缺少当前主机 {runner_host} 的 7zip 工具，无法自动解压 .7z")
            else:
                seven_tool, seven_spec = found
                if not any(
                    tool["id"] == "7zip" and host == runner_host for tool, host, _ in tasks
                ):
                    print(f"[bootstrap] 需要解压 .7z，自动加入 {runner_host} 的 7zip 工具")
                    tasks.append((seven_tool, runner_host, seven_spec))

    def task_priority(task: tuple[dict, str, dict]) -> int:
        tool, host, spec = task
        if tool["id"] == "7zip" and host == runner_host:
            return 0
        if spec.get("archive") == "7z":
            return 2
        return 1

    tasks.sort(key=task_priority)

    for tool, host, spec in tasks:
        url = spec["url"]
        expected = spec.get("sha256") or ""
        name = url.rsplit("/", 1)[-1]
        cached = CACHE / name
        state_key = f"{tool['id']}/{host}"

        if not cached.exists() and not args.verify_only:
            print(f"[download] {state_key}: {url}")
            try:
                urllib.request.urlretrieve(url, cached)
            except Exception as exc:  # noqa: BLE001 - bootstrap 需要尽可能继续安装其余工具
                failures.append(f"{state_key} 下载失败: {exc}")
                continue
        if not cached.exists():
            failures.append(f"{state_key} 缓存不存在: {cached}")
            continue

        digest = sha256(cached)
        if expected:
            if digest != expected:
                failures.append(f"{state_key} 校验失败: 期望 {expected} 实际 {digest}")
                continue
            print(f"[verify] {state_key} sha256 OK")
        else:
            print(f"[verify] {state_key} sha256={digest}（清单未记录官方摘要）")

        if args.verify_only:
            continue
        if state.get(state_key) == url and (ROOT / spec["dest"] / spec["bin"]).exists():
            print(f"[skip] {state_key} 已安装")
            continue
        print(f"[extract] {state_key} -> {spec['dest']}")
        try:
            seven_zip = None
            if spec["archive"] == "7z":
                local_seven = local_7zip_path(manifest, runner_host)
                if local_seven is not None:
                    seven_zip = str(local_seven)
            extract(
                cached,
                spec["archive"],
                ROOT / spec["dest"],
                int(spec.get("strip", 1)),
                seven_zip=seven_zip,
            )
            bin_path = ROOT / spec["dest"] / spec["bin"]
            if bin_path.exists() and os.name != "nt":
                bin_path.chmod(0o755)
            state[state_key] = url
        except Exception as exc:  # noqa: BLE001
            failures.append(f"{state_key} 解包失败: {exc}")

    STATE.write_text(json.dumps(state, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if failures:
        print("\nBootstrap 存在问题：", file=sys.stderr)
        for failure in failures:
            print(" -", failure, file=sys.stderr)
        return 1
    print("\nBootstrap 完成。工具链位于 tools/ 下各 dest 目录，可用 python3 tools/build.py 或 tools/build.ps1 直接调用。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
