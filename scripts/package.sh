#!/usr/bin/env bash
# CrateStack 发行包打包脚本（Linux / 跨平台入口）。
#
# 用法：
#   scripts/package.sh <target-triple> [二进制路径]
#
# 例：
#   scripts/package.sh x86_64-unknown-linux-gnu
#   scripts/package.sh x86_64-pc-windows-gnu target/x86_64-pc-windows-gnu/release/cratestack-server.exe
#
# 实际打包由 scripts/package.py 完成（仅依赖 Python 3.9+ 标准库，不依赖系统 zip/tar/sha256sum）。
# Windows 目标产出 zip，其余目标产出 tar.gz；默认从 target/<triple>/release/ 取二进制，
# 也可用 BINARY 环境变量覆盖路径。产物写入 dist/（可用 DIST_DIR 覆盖）。
set -euo pipefail

SOURCE=${BASH_SOURCE[0]}
case "$SOURCE" in
  */*) SCRIPT_DIR=${SOURCE%/*} ;;
  *) SCRIPT_DIR=. ;;
esac
ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd)

if command -v python3 >/dev/null 2>&1; then
  PYTHON=python3
elif command -v python >/dev/null 2>&1; then
  PYTHON=python
else
  echo "需要 Python 3.9+（python3 或 python 需在 PATH 中）" >&2
  exit 1
fi

exec "$PYTHON" "$ROOT/scripts/package.py" "$@"
