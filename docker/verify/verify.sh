#!/usr/bin/env bash
# 在全新容器内执行完全初始化：git 克隆源码 -> 从本机 CrateStack 服务初始化 rustup/工具链/目标平台
# -> Cargo 依赖指向本机 sparse registry -> 编译 -> 全新 PostgreSQL / SQLite 后台初始化与全量集成测试。
set -euo pipefail

BACKEND="${VERIFY_BACKEND:?VERIFY_BACKEND 必须为 postgres 或 sqlite}"
SERVICE_BASE="${CRATESTACK_SERVICE_BASE:?CRATESTACK_SERVICE_BASE 必须是容器可访问的 CrateStack 服务地址}"
GIT_URL="${VERIFY_GIT_URL:?VERIFY_GIT_URL 必须设置}"
GIT_BRANCH="${VERIFY_GIT_BRANCH:-main}"
PG_URL="${VERIFY_PG_URL:-}"
RUST_VERSION="${VERIFY_RUST_VERSION:-1.99.0}"
TARGET="${VERIFY_TARGET:-x86_64-unknown-linux-musl}"
WORK="/work/src"

export CARGO_HOME="/opt/rust/cargo"
export RUSTUP_HOME="/opt/rust/rustup"
export RUSTUP_UPDATE_ROOT="$SERVICE_BASE/api/rustup/update"
export RUSTUP_DIST_SERVER="$SERVICE_BASE/api/rustup"
export PATH="$CARGO_HOME/bin:$PATH"

echo '== 0. 确认镜像内初始没有 Rust/Cargo/rustup'
if command -v rustc >/dev/null 2>&1 || command -v cargo >/dev/null 2>&1 || command -v rustup >/dev/null 2>&1; then
  echo '镜像内不应预装 Rust/Cargo/rustup' >&2
  exit 1
fi

mkdir -p /work "$CARGO_HOME" "$RUSTUP_HOME"
if [ ! -d "$WORK/.git" ]; then
  git clone --branch "$GIT_BRANCH" --depth 1 "$GIT_URL" "$WORK"
fi
cd "$WORK"

echo '== 1. 从本机 CrateStack 服务下载并运行 rustup-init'
curl -fsSL "$RUSTUP_UPDATE_ROOT/dist/x86_64-unknown-linux-gnu/rustup-init" -o /tmp/rustup-init
chmod +x /tmp/rustup-init
/tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain none

echo '== 2. 通过本机 CrateStack 服务安装工具链与目标平台'
rustup toolchain install "$RUST_VERSION" --profile minimal --component rustfmt --component clippy
rustup default "$RUST_VERSION"
rustup target add "$TARGET"
rustc --version
cargo --version
rustup target list --installed | grep -qx "$TARGET"

echo '== 3. Cargo 依赖指向本机 CrateStack sparse registry'
mkdir -p "$CARGO_HOME"
cat > "$CARGO_HOME/config.toml" <<EOF
[source.crates-io]
replace-with = "cratestack"
[source.cratestack]
registry = "sparse+$SERVICE_BASE/api/cargo/hosted/"
EOF

echo '== 4. 拉取 Cargo 依赖'
cargo fetch --locked

echo '== 5. 编译工程'
cargo build --workspace --locked --offline

echo "== 6. 全新 $BACKEND 后台初始化与启动验证"
DATA_DIR="$(mktemp -d /tmp/cratestack-verify-data-XXXXXX)"
PORT=8080
export CRATESTACK_SERVER__HOST=127.0.0.1
export CRATESTACK_SERVER__PORT="$PORT"
export CRATESTACK_SERVER__PUBLIC_BASE_URL="http://127.0.0.1:$PORT"
export CRATESTACK_STORAGE__ROOT="$DATA_DIR/storage"
export CRATESTACK_LOGGING__FILE_ENABLED=false
export CRATESTACK_LOGGING__CONSOLE_ENABLED=true
export CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES=0
export CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES=0
export CRATESTACK_DEPLOYMENT__MODE=mixed
unset CRATESTACK_TEST_BACKEND CRATESTACK_TEST_DATABASE_URL CRATESTACK_TEST_REQUIRE_DB || true
if [ "$BACKEND" = postgres ]; then
  export CRATESTACK_DATABASE__URL="$PG_URL"
else
  export CRATESTACK_DATABASE__URL="sqlite://$DATA_DIR/cratestack.db"
fi
./target/debug/cratestack-server --config config/default.toml > "$DATA_DIR/server.log" 2>&1 &
SERVER_PID=$!
cleanup_server() {
  CLEANUP_STATUS=$?
  if [ "$CLEANUP_STATUS" != 0 ] && [ -f "$DATA_DIR/server.log" ]; then
    echo '--- server.log ---' >&2
    cat "$DATA_DIR/server.log" >&2
  fi
  kill "$SERVER_PID" 2>/dev/null || true
  wait "$SERVER_PID" 2>/dev/null || true
  rm -rf "$DATA_DIR"
}
trap cleanup_server EXIT
READY=0
for _ in $(seq 1 60); do
  if curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1; then
    READY=1
    break
  fi
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then
    echo 'cratestack-server 启动失败：' >&2
    cat "$DATA_DIR/server.log" >&2
    exit 1
  fi
  sleep 1
done
if [ "$READY" != 1 ]; then
  echo '等待 cratestack-server 健康检查超时' >&2
  cat "$DATA_DIR/server.log" >&2
  exit 1
fi
curl -fsS "http://127.0.0.1:$PORT/api/health"
echo
grep -a -q '数据库迁移完成' "$DATA_DIR/server.log"
APPLIED_COUNT="$(grep -a -c '已应用迁移' "$DATA_DIR/server.log" || true)"
EXPECTED_MIGRATIONS="$(ls migrations/sqlite/*.sql | wc -l | tr -d ' ')"
if [ "$APPLIED_COUNT" != "$EXPECTED_MIGRATIONS" ]; then
  echo "期望应用 $EXPECTED_MIGRATIONS 份迁移，实际 $APPLIED_COUNT" >&2
  exit 1
fi
REPOSITORIES_JSON="$(curl -fsS "http://127.0.0.1:$PORT/api/repositories")"
grep -q '"code":"hosted"' <<<"$REPOSITORIES_JSON"
grep -q '"code":"rustup"' <<<"$REPOSITORIES_JSON"
curl -fsS "http://127.0.0.1:$PORT/api/rustup/catalog" >/dev/null
kill "$SERVER_PID"
wait "$SERVER_PID" || true
trap - EXIT
rm -rf "$DATA_DIR"

echo "== 7. 集成测试（$BACKEND）"
# 主服务启动时注入的环境变量不得泄漏到单元测试，否则配置加载用例会读到进程环境。
unset CRATESTACK_SERVER__HOST CRATESTACK_SERVER__PORT CRATESTACK_SERVER__PUBLIC_BASE_URL \
  CRATESTACK_STORAGE__ROOT CRATESTACK_LOGGING__FILE_ENABLED CRATESTACK_LOGGING__CONSOLE_ENABLED \
  CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES \
  CRATESTACK_DEPLOYMENT__MODE CRATESTACK_DATABASE__URL || true
export CRATESTACK_TEST_REQUIRE_DB=1
export CRATESTACK_MIGRATIONS_DIR="$PWD/migrations"
if [ "$BACKEND" = postgres ]; then
  export CRATESTACK_TEST_DATABASE_URL="$PG_URL"
  unset CRATESTACK_TEST_BACKEND || true
else
  export CRATESTACK_TEST_BACKEND=sqlite
  unset CRATESTACK_TEST_DATABASE_URL || true
fi
cargo test --workspace --locked --offline --no-fail-fast

echo "== VERIFY OK ($BACKEND)"
