#!/usr/bin/env python3
"""CrateStack 发行包打包（跨平台，仅依赖 Python 标准库）。

在 Linux 或 Windows 主机上都能为任意受支持的目标三元组打包：目标是否含 windows 决定
二进制后缀 .exe 与归档格式（Windows 为 zip，其余为 tar.gz），与主机平台无关。
生成 dist/<pkg>/、对应压缩包并重算 dist/SHA256SUMS。

不依赖系统 zip / tar / sha256sum / stat / sed / git 等环境工具；Python 3.9+ 即可。

用法：
    python3 scripts/package.py <target-triple> [二进制路径]
    python scripts/package.py <target-triple> [二进制路径]

可用环境变量：
    DIST_DIR                    输出目录，默认 dist
    BINARY                      二进制路径，等价于第二个位置参数
    SKIP_BINARY_FRESHNESS_CHECK 设为 1 跳过二进制新鲜度校验
"""
from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

# Windows 重定向输出到文件时默认编码可能是 cp1252，中文提示会触发 UnicodeEncodeError。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent.parent

# 与 package.sh 原逻辑一致：源码、随包配置与迁移比二进制新即视为过期。
FRESHNESS_ROOTS = (
    "crates",
    "apps",
    "Cargo.toml",
    "Cargo.lock",
    "config",
    "migrations",
    "README.md",
    "README.en.md",
    "LICENSE",
)
FORBIDDEN_SUFFIXES = (".pem", ".key")
FORBIDDEN_NAMES = ("local.toml", ".env")
# 源码根下可能混入运行期/测试生成的目录（如 crates/<name>/data）或测试目录；
# 它们不属于随包分发的源码与配置，不应触发“二进制过期”误报。
FRESHNESS_SKIP_DIRS = {"data", "logs", "target", ".git", "node_modules", "tests"}


class PackageError(RuntimeError):
    """打包失败的可读错误。"""


def read_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise PackageError("无法从 Cargo.toml 读取 workspace 版本")
    return match.group(1)


def archive_kind(triple: str) -> str:
    return "zip" if "windows" in triple else "tar.gz"


def skip_freshness_source(path: Path) -> bool:
    name = path.name
    if name in FORBIDDEN_NAMES or name.endswith(".local.toml") or name.startswith(".env."):
        return True
    return name.endswith(FORBIDDEN_SUFFIXES)


def newest_payload_file(paths: list[Path], binary_mtime_ns: int) -> Path | None:
    """返回比二进制新的随包文件；不依赖 git，直接遍历相关源码与配置目录。"""
    for root in paths:
        if not root.exists():
            continue
        if root.is_file():
            try:
                if not skip_freshness_source(root) and root.stat().st_mtime_ns > binary_mtime_ns:
                    return root
            except OSError:
                continue
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames[:] = sorted(d for d in dirnames if d not in FRESHNESS_SKIP_DIRS)
            for filename in sorted(filenames):
                candidate = Path(dirpath) / filename
                if skip_freshness_source(candidate):
                    continue
                try:
                    if candidate.stat().st_mtime_ns > binary_mtime_ns:
                        return candidate
                except OSError:
                    continue
    return None


def git_sha() -> str:
    """git 仅用于展示版本信息，不存在时回退 unknown，不作为打包前置条件。"""
    try:
        result = subprocess.run(
            ["git", "rev-parse", "--short", "HEAD"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        return "unknown"
    sha = result.stdout.strip()
    return sha if result.returncode == 0 and sha else "unknown"


def copy_sql(pattern: str, dest: Path, required: bool = True) -> None:
    files = sorted(ROOT.glob(pattern))
    if required and not files:
        raise PackageError(f"未找到迁移文件: {pattern}")
    for path in files:
        if path.is_file():
            shutil.copy2(path, dest / path.name)


def prepare_payload(binary: Path, triple: str, pkg_dir: Path, version: str, sha: str) -> None:
    exe_suffix = ".exe" if "windows" in triple else ""
    if pkg_dir.exists():
        shutil.rmtree(pkg_dir)
    (pkg_dir / "config").mkdir(parents=True, exist_ok=True)
    (pkg_dir / "migrations" / "sqlite").mkdir(parents=True, exist_ok=True)
    (pkg_dir / "docs").mkdir(parents=True, exist_ok=True)

    target_binary = pkg_dir / f"cratestack-server{exe_suffix}"
    shutil.copy2(binary, target_binary)
    target_binary.chmod(0o755)

    shutil.copy2(ROOT / "config" / "default.toml", pkg_dir / "config" / "default.toml")
    shutil.copy2(ROOT / "config" / "default.en.toml", pkg_dir / "config" / "default.en.toml")
    shutil.copy2(
        ROOT / "config" / "proxy-upstream-presets.example.toml",
        pkg_dir / "config" / "proxy-upstream-presets.example.toml",
    )
    shutil.copy2(
        ROOT / "config" / "proxy-upstream-presets.example.en.toml",
        pkg_dir / "config" / "proxy-upstream-presets.example.en.toml",
    )
    copy_sql("migrations/*.sql", pkg_dir / "migrations")
    copy_sql("migrations/sqlite/*.sql", pkg_dir / "migrations" / "sqlite")
    shutil.copytree(ROOT / "docs", pkg_dir / "docs", dirs_exist_ok=True)
    shutil.copy2(ROOT / "README.md", pkg_dir / "README.md")
    shutil.copy2(ROOT / "README.en.md", pkg_dir / "README.en.md")
    shutil.copy2(ROOT / "LICENSE", pkg_dir / "LICENSE")

    version_file = pkg_dir / "VERSION"
    with version_file.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(f"{version} {triple} {sha}\n")

    for path in sorted(pkg_dir.rglob("*")):
        name = path.name
        if path.is_file() and (
            name in FORBIDDEN_NAMES or name.endswith(FORBIDDEN_SUFFIXES)
        ):
            raise PackageError(f"发行目录包含不应发布的文件：{path.relative_to(pkg_dir)}")


def write_zip(pkg_dir: Path, archive_path: Path, pkg_name: str) -> None:
    tmp_path = archive_path.with_name(archive_path.name + ".tmp")
    if tmp_path.exists():
        tmp_path.unlink()
    try:
        with zipfile.ZipFile(tmp_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            zf.write(pkg_dir, pkg_name)
            for path in sorted(pkg_dir.rglob("*")):
                arcname = f"{pkg_name}/{path.relative_to(pkg_dir).as_posix()}"
                zf.write(path, arcname)
        os.replace(tmp_path, archive_path)
    finally:
        if tmp_path.exists():
            tmp_path.unlink()


def write_tar_gz(pkg_dir: Path, archive_path: Path, pkg_name: str) -> None:
    tmp_path = archive_path.with_name(archive_path.name + ".tmp")
    if tmp_path.exists():
        tmp_path.unlink()
    try:
        with tarfile.open(tmp_path, "w:gz") as tf:
            root_info = tarfile.TarInfo(pkg_name)
            root_info.type = tarfile.DIRTYPE
            root_info.mode = 0o755
            root_info.mtime = int(pkg_dir.stat().st_mtime)
            tf.addfile(root_info)
            for path in sorted(pkg_dir.rglob("*")):
                arcname = f"{pkg_name}/{path.relative_to(pkg_dir).as_posix()}"
                info = tf.gettarinfo(str(path), arcname)
                info.uid = 0
                info.gid = 0
                info.uname = ""
                info.gname = ""
                if path.is_dir():
                    info.mode = 0o755
                    tf.addfile(info)
                elif path.is_file():
                    # 在 Windows 主机打 Linux 包时补上可执行位；普通文件固定 0644。
                    info.mode = 0o755 if path.name == "cratestack-server" else 0o644
                    with path.open("rb") as handle:
                        tf.addfile(info, handle)
                else:
                    tf.addfile(info)
        os.replace(tmp_path, archive_path)
    finally:
        if tmp_path.exists():
            tmp_path.unlink()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_checksums(dist_dir: Path) -> list[str]:
    archives = sorted(
        (
            path
            for path in dist_dir.iterdir()
            if path.is_file() and (path.name.endswith(".tar.gz") or path.name.endswith(".zip"))
        ),
        key=lambda path: path.name,
    )
    lines = [f"{sha256_file(path)}  {path.name}" for path in archives]
    with (dist_dir / "SHA256SUMS").open("w", encoding="utf-8", newline="\n") as handle:
        for line in lines:
            handle.write(line + "\n")
    return lines


def display_path(path: Path) -> str:
    try:
        return path.relative_to(ROOT).as_posix()
    except ValueError:
        return str(path)


def package(triple: str, binary_arg: str | None) -> None:
    version = read_version()
    exe_suffix = ".exe" if "windows" in triple else ""
    binary_value = binary_arg or os.environ.get("BINARY", "")
    if binary_value:
        binary = Path(binary_value)
        if not binary.is_absolute():
            binary = ROOT / binary
    else:
        binary = ROOT / "target" / triple / "release" / f"cratestack-server{exe_suffix}"
    if not binary.is_file():
        raise PackageError(
            f"找不到二进制：{binary}（先执行 cargo build --release --target {triple} -p cratestack-server）"
        )

    if os.environ.get("SKIP_BINARY_FRESHNESS_CHECK", "0") != "1":
        binary_mtime_ns = binary.stat().st_mtime_ns
        stale = newest_payload_file([ROOT / rel for rel in FRESHNESS_ROOTS], binary_mtime_ns)
        if stale is None and (ROOT / "web" / "dist").is_dir():
            stale = newest_payload_file([ROOT / "web" / "dist"], binary_mtime_ns)
        if stale is not None:
            raise PackageError(
                f"二进制过期：{binary} 早于 {stale.relative_to(ROOT)}，"
                f"请先执行 cargo build --release --locked --target {triple} -p cratestack-server；"
                "如确认二进制内容正确（例如交叉构建 mtime 失真），可设置 SKIP_BINARY_FRESHNESS_CHECK=1 跳过此检查"
            )
        if not (ROOT / "web" / "dist").is_dir():
            print(
                "警告：未找到 web/dist，产物不含 Web 管理端（先执行 npm run build --prefix web 再重新编译）",
                file=sys.stderr,
            )

    dist_value = os.environ.get("DIST_DIR", "dist")
    dist_dir = Path(dist_value)
    if not dist_dir.is_absolute():
        dist_dir = ROOT / dist_dir
    dist_dir.mkdir(parents=True, exist_ok=True)

    pkg_name = f"cratestack-{version}-{triple}"
    pkg_dir = dist_dir / pkg_name
    prepare_payload(binary, triple, pkg_dir, version, git_sha())

    extension = archive_kind(triple)
    archive_path = dist_dir / f"{pkg_name}.{extension}"
    if archive_path.exists():
        archive_path.unlink()
    if extension == "zip":
        write_zip(pkg_dir, archive_path, pkg_name)
    else:
        write_tar_gz(pkg_dir, archive_path, pkg_name)

    checksum_lines = write_checksums(dist_dir)
    print(f"已生成 {display_path(archive_path)}")
    archive_name = archive_path.name
    for line in checksum_lines:
        if line.endswith(f"  {archive_name}"):
            print(line)
            break


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("triple", help="目标三元组，如 x86_64-pc-windows-gnu")
    parser.add_argument("binary", nargs="?", help="二进制路径（默认 target/<triple>/release/cratestack-server）")
    args = parser.parse_args()
    try:
        package(args.triple, args.binary)
    except (PackageError, OSError, tarfile.TarError, zipfile.BadZipFile) as exc:
        print(f"打包失败：{exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
