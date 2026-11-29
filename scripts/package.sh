#!/usr/bin/env bash
# RSP Manager 发行包打包脚本。
#
# 用法：
#   scripts/package.sh <target-triple> [二进制路径]
#
# 例：
#   scripts/package.sh x86_64-unknown-linux-gnu
#   scripts/package.sh x86_64-pc-windows-gnu target/x86_64-pc-windows-gnu/release/rsp-server.exe
#
# 默认从 target/<triple>/release/ 取二进制，也可用 BINARY 环境变量覆盖路径。
# 产物写入 dist/（可用 DIST_DIR 覆盖）：发行目录 + 压缩包 + SHA256SUMS。
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$ROOT"

if [ $# -lt 1 ]; then
  echo "用法：scripts/package.sh <target-triple> [二进制路径]" >&2
  exit 2
fi

TRIPLE=$1
BINARY=${2:-${BINARY:-}}
DIST_DIR=${DIST_DIR:-dist}

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
if [ -z "$VERSION" ]; then
  echo "无法从 Cargo.toml 读取 workspace 版本" >&2
  exit 1
fi

case "$TRIPLE" in
  *windows*) EXE_SUFFIX=.exe; ARCHIVE=zip ;;
  *) EXE_SUFFIX=; ARCHIVE=tar.gz ;;
esac

if [ -z "$BINARY" ]; then
  BINARY="target/$TRIPLE/release/rsp-server$EXE_SUFFIX"
fi
if [ ! -f "$BINARY" ]; then
  echo "找不到二进制：$BINARY（先执行 cargo build --release --target $TRIPLE -p rsp-server）" >&2
  exit 1
fi

PKG_NAME="rsp-manager-$VERSION-$TRIPLE"
PKG_DIR="$DIST_DIR/$PKG_NAME"
rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR"

cp "$BINARY" "$PKG_DIR/rsp-server$EXE_SUFFIX"
mkdir -p "$PKG_DIR/config"
cp config/default.toml "$PKG_DIR/config/"
cp config/proxy-upstream-presets.example.toml "$PKG_DIR/config/"
mkdir -p "$PKG_DIR/migrations/sqlite"
cp migrations/*.sql "$PKG_DIR/migrations/"
cp migrations/sqlite/*.sql "$PKG_DIR/migrations/sqlite/"
mkdir -p "$PKG_DIR/docs"
cp -R docs/. "$PKG_DIR/docs/"
cp README.md "$PKG_DIR/"

GIT_SHA=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
printf '%s %s %s\n' "$VERSION" "$TRIPLE" "$GIT_SHA" > "$PKG_DIR/VERSION"

# 发行包不得携带运行态数据、真实配置与密钥。
if find "$PKG_DIR" \( -name '*.pem' -o -name '*.key' -o -name 'local.toml' -o -name '.env' \) | grep -q .; then
  echo "发行目录包含不应发布的文件，打包中止" >&2
  exit 1
fi

ARCHIVE_PATH="$DIST_DIR/$PKG_NAME.$ARCHIVE"
rm -f "$ARCHIVE_PATH"
case "$ARCHIVE" in
  zip) (cd "$DIST_DIR" && zip -qr "$PKG_NAME.zip" "$PKG_NAME") ;;
  tar.gz) (cd "$DIST_DIR" && tar -czf "$PKG_NAME.tar.gz" "$PKG_NAME") ;;
esac

# SHA256SUMS 汇总 dist 下所有压缩包，按文件名排序保证可重复。
(cd "$DIST_DIR" && sha256sum $(ls -1 *.tar.gz *.zip 2>/dev/null | sort) > SHA256SUMS)

echo "已生成 $ARCHIVE_PATH"
grep " $PKG_NAME.$ARCHIVE$" "$DIST_DIR/SHA256SUMS"
