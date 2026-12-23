#!/usr/bin/env bash
# 在宿主机执行一轮完全冷启动验证：
#   1) 用当前工作区编译的 release cratestack-server，清空本机数据目录 ./data（含默认 SQLite 数据库）；
#      PostgreSQL 模式下为本轮创建全新的主机库与容器内验证库，轮末删除；
#   2) 以空库、空存储启动本机服务并断言冷态（仓库 2 条，crate/快照/channel/任务/代理缓存均为空）；
#   3) 在全新的 cratestack-verify:base 容器（无 Rust、空 CARGO_HOME/RUSTUP_HOME）内通过该服务拉取
#      rustup-init、工具链、目标平台与 Cargo 依赖并编译，再在容器内初始化全新后端并执行全量集成测试。
# 用法：bash docker/verify/run-cold-round.sh sqlite|postgres
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BACKEND="${1:-}"
case "$BACKEND" in
  sqlite|postgres) ;;
  *) echo "用法: bash docker/verify/run-cold-round.sh sqlite|postgres" >&2; exit 2 ;;
esac

export PATH="${HOME}/.cargo/bin:${PATH}"
command -v docker >/dev/null 2>&1 || { echo "需要 docker" >&2; exit 1; }
command -v python3 >/dev/null 2>&1 || { echo "需要 python3" >&2; exit 1; }

SERVICE_BASE="${CRATESTACK_SERVICE_BASE:-http://172.17.0.1:18090}"
case "$SERVICE_BASE" in
  http://localhost*|http://127.0.0.1*|https://localhost*|https://127.0.0.1*)
    echo "CRATESTACK_SERVICE_BASE 不能是 localhost/127.0.0.1：verify 容器访问不到宿主 loopback，请改用 docker0 网关或宿主 IP" >&2
    exit 2 ;;
  http://*|https://*) ;;
  *) echo "CRATESTACK_SERVICE_BASE 必须是 http:// 或 https:// 地址" >&2; exit 2 ;;
esac
HOST_PORT="$(python3 -c "import sys, urllib.parse as u; p = u.urlparse(sys.argv[1]); print(p.port or (443 if p.scheme == 'https' else 80))" "$SERVICE_BASE")"
if [ "$(python3 -c "import sys, urllib.parse as u; p = u.urlparse(sys.argv[1]); print(p.path.rstrip('/'))" "$SERVICE_BASE")" != "" ]; then
  echo "CRATESTACK_SERVICE_BASE 不能带路径" >&2; exit 2
fi

DATA_DIR="$ROOT/data"
if [ -z "$ROOT" ] || [ "$ROOT" = "/" ] || [ "$DATA_DIR" != "$ROOT/data" ]; then
  echo "拒绝清理异常数据目录: $DATA_DIR" >&2; exit 1
fi

GIT_URL="${VERIFY_GIT_URL:-}"
if [ -z "$GIT_URL" ]; then
  GIT_URL="$(git -C "$ROOT" config --get remote.origin.url || true)"
  case "$GIT_URL" in
    http://localhost:*) GIT_URL="http://172.17.0.1:${GIT_URL#http://localhost:}" ;;
    http://127.0.0.1:*) GIT_URL="http://172.17.0.1:${GIT_URL#http://127.0.0.1:}" ;;
    https://localhost:*) GIT_URL="https://172.17.0.1:${GIT_URL#https://localhost:}" ;;
    https://127.0.0.1:*) GIT_URL="https://172.17.0.1:${GIT_URL#https://127.0.0.1:}" ;;
  esac
fi
case "$GIT_URL" in
  http://*|https://*) ;;
  *) echo "VERIFY_GIT_URL 必须是容器可访问的 http(s) 仓库地址（当前: ${GIT_URL:-<空>}）" >&2; exit 1 ;;
esac
GIT_BRANCH="${VERIFY_GIT_BRANCH:-main}"
RUST_VERSION="${VERIFY_RUST_VERSION:-1.99.0}"
TARGET="${VERIFY_TARGET:-x86_64-unknown-linux-musl}"
IMAGE="${VERIFY_IMAGE:-cratestack-verify:base}"

if ! python3 -c "import socket, sys; s = socket.socket(); s.bind(('0.0.0.0', int(sys.argv[1]))); s.close()" "$HOST_PORT" 2>/dev/null; then
  echo "端口 $HOST_PORT 已被占用，请先停止占用进程，或用 CRATESTACK_SERVICE_BASE 指定其它地址" >&2
  exit 1
fi

echo "== 0. 准备验证镜像与 release 二进制（本机清理前）"
if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
  docker build -f "$ROOT/docker/Dockerfile.verify" -t "$IMAGE" "$ROOT"
fi
(cd "$ROOT" && cargo build --release --locked -p cratestack-server)

HOST_PID=""
WORK_TMP="$(mktemp -d "${TMPDIR:-/tmp}/cratestack-cold-round-XXXXXX")"
HOST_LOG="$WORK_TMP/host-server.log"
PG_ADMIN_URL="${VERIFY_PG_ADMIN_URL:-}"
PG_URL_BASE="${VERIFY_PG_URL_BASE:-}"
PG_URL_BASE="${PG_URL_BASE%/}"
PG_HOST_DB=""
PG_VERIFY_DB=""
HOST_DB_URL=""
VERIFY_PG_URL=""

run_psql() {
  if command -v psql >/dev/null 2>&1; then
    psql "$PG_ADMIN_URL" -X -q -v ON_ERROR_STOP=1 "$@"
  else
    docker run --rm --network host postgres:14 psql "$PG_ADMIN_URL" -X -q -v ON_ERROR_STOP=1 "$@"
  fi
}

stop_host() {
  if [ -n "$HOST_PID" ] && kill -0 "$HOST_PID" 2>/dev/null; then
    kill "$HOST_PID" 2>/dev/null || true
    for _ in $(seq 1 50); do
      kill -0 "$HOST_PID" 2>/dev/null || break
      sleep 0.1
    done
    kill -9 "$HOST_PID" 2>/dev/null || true
    wait "$HOST_PID" 2>/dev/null || true
  fi
  HOST_PID=""
}

drop_pg_dbs() {
  local db
  for db in "$PG_HOST_DB" "$PG_VERIFY_DB"; do
    if [ -n "$db" ]; then
      run_psql -c "DROP DATABASE IF EXISTS \"$db\" WITH (FORCE)" >/dev/null 2>&1 || true
    fi
  done
}

cleanup() {
  local status=$?
  trap - EXIT
  if [ "$status" -ne 0 ] && [ -f "$HOST_LOG" ]; then
    echo "--- 本机 cratestack-server 日志末尾 ---" >&2
    tail -n 80 "$HOST_LOG" >&2
    echo "完整日志保留在 $HOST_LOG" >&2
  fi
  stop_host
  drop_pg_dbs
  rm -rf -- "$DATA_DIR" || true
  if [ "$status" -eq 0 ]; then rm -rf -- "$WORK_TMP" || true; fi
  exit "$status"
}
trap cleanup EXIT

echo "== 1. 清除本机 ./data（含本地数据库与全部存储缓存）"
rm -rf -- "$DATA_DIR"
if [ "$BACKEND" = postgres ]; then
  if [ -z "$PG_ADMIN_URL" ] || [ -z "$PG_URL_BASE" ]; then
    echo "postgres 轮需要 VERIFY_PG_ADMIN_URL（建库/删库）与 VERIFY_PG_URL_BASE（应用连接串，不含数据库名）" >&2
    exit 2
  fi
  case "$PG_URL_BASE" in postgres://*) ;; *) echo "VERIFY_PG_URL_BASE 必须是 postgres:// 地址" >&2; exit 2 ;; esac
  PG_ROLE="$(python3 -c "import sys, urllib.parse as u; print(u.urlsplit(sys.argv[1]).username or '')" "$PG_URL_BASE")"
  if [ -n "$PG_ROLE" ] && ! [[ "$PG_ROLE" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
    echo "VERIFY_PG_URL_BASE 中的用户名不合法: $PG_ROLE" >&2; exit 2
  fi
  STAMP="$(date +%Y%m%d%H%M%S)_$$"
  PG_HOST_DB="cratestack_cold_host_$STAMP"
  PG_VERIFY_DB="cratestack_cold_verify_$STAMP"
  for db in "$PG_HOST_DB" "$PG_VERIFY_DB"; do
    if [ -n "$PG_ROLE" ]; then
      run_psql -c "CREATE DATABASE \"$db\" OWNER \"$PG_ROLE\""
    else
      run_psql -c "CREATE DATABASE \"$db\""
    fi
  done
  HOST_DB_URL="$PG_URL_BASE/$PG_HOST_DB"
  CONTAINER_PG_URL_BASE="$(python3 - "$PG_URL_BASE" <<'PY'
import sys
import urllib.parse as u

parts = u.urlsplit(sys.argv[1])
if parts.hostname in ("localhost", "127.0.0.1", "::1"):
    print("loopback")
else:
    print("keep")
PY
)"
  if [ "$CONTAINER_PG_URL_BASE" = "loopback" ]; then
    BRIDGE_IP="$(docker network inspect bridge -f '{{range .IPAM.Config}}{{.Gateway}} {{end}}' 2>/dev/null | awk '{print $1}')"
    if [ -z "$BRIDGE_IP" ]; then
      echo "无法解析 docker bridge 网关，VERIFY_PG_URL_BASE 请直接使用容器可访问的宿主地址" >&2; exit 2
    fi
    CONTAINER_PG_URL_BASE="$(python3 - "$PG_URL_BASE" "$BRIDGE_IP" <<'PY'
import sys
import urllib.parse as u

parts = u.urlsplit(sys.argv[1])
gateway = sys.argv[2]
userinfo = parts.netloc.rsplit("@", 1)[0] + "@" if "@" in parts.netloc else ""
port = f":{parts.port}" if parts.port else ""
netloc = userinfo + gateway + port
print(u.urlunsplit((parts.scheme, netloc, parts.path, parts.query, parts.fragment)))
PY
)"
    echo "VERIFY_PG_URL_BASE 的宿主回环地址改写为 $BRIDGE_IP（容器内访问宿主机 PostgreSQL）"
  else
    CONTAINER_PG_URL_BASE="$PG_URL_BASE"
  fi
  VERIFY_PG_URL="$CONTAINER_PG_URL_BASE/$PG_VERIFY_DB"
else
  HOST_DB_URL="sqlite://$DATA_DIR/cratestack.db"
fi

echo "== 2. 以空库、空存储启动本机 release cratestack-server（保留默认 request_timeout_ms=30000）"
(
  for name in $(compgen -e); do
    case "$name" in CRATESTACK_*) unset "$name" ;; esac
  done
  export CRATESTACK_SERVER__HOST=0.0.0.0
  export CRATESTACK_SERVER__PORT="$HOST_PORT"
  export CRATESTACK_SERVER__PUBLIC_BASE_URL="$SERVICE_BASE"
  export CRATESTACK_STORAGE__ROOT="$DATA_DIR"
  export CRATESTACK_DATABASE__URL="$HOST_DB_URL"
  export CRATESTACK_DEPLOYMENT__MODE=auto
  export CRATESTACK_LOGGING__FILE_ENABLED=false
  export CRATESTACK_LOGGING__CONSOLE_ENABLED=true
  export CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES=0
  export CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES=0
  exec "$ROOT/target/release/cratestack-server" --config "$ROOT/config/default.toml"
) >>"$HOST_LOG" 2>&1 &
HOST_PID=$!

HOST_BASE="http://127.0.0.1:$HOST_PORT"
READY=0
for _ in $(seq 1 90); do
  if curl -fsS "$HOST_BASE/api/health" >/dev/null 2>&1; then READY=1; break; fi
  if ! kill -0 "$HOST_PID" 2>/dev/null; then
    echo "本机 cratestack-server 启动失败：" >&2
    cat "$HOST_LOG" >&2
    exit 1
  fi
  sleep 1
done
if [ "$READY" != 1 ]; then echo "等待本机 cratestack-server 健康检查超时" >&2; exit 1; fi
grep -a -q "数据库迁移完成" "$HOST_LOG"
APPLIED_COUNT="$(grep -a -c "已应用迁移" "$HOST_LOG" || true)"
EXPECTED_MIGRATIONS="$(ls "$ROOT"/migrations/sqlite/*.sql | wc -l | tr -d ' ')"
if [ "$APPLIED_COUNT" != "$EXPECTED_MIGRATIONS" ]; then
  echo "本机全新数据库期望应用 $EXPECTED_MIGRATIONS 份迁移，实际 $APPLIED_COUNT" >&2
  exit 1
fi
echo "迁移日志断言通过（applied=$EXPECTED_MIGRATIONS），冷态接口断言："
python3 - "$HOST_BASE" <<'PY'
import json
import sys
import urllib.request

base = sys.argv[1]


def get(path):
    with urllib.request.urlopen(base + path, timeout=10) as resp:
        return json.load(resp)


repos = get("/api/repositories")["data"]["items"]
codes = sorted(item["code"] for item in repos)
assert codes == ["hosted", "rustup"], f"首次启动仓库应为 hosted/rustup，实际 {codes}"

crates = get("/api/cargo/hosted/api/v1/crates?page=1&size=1")
assert crates["crates"] == [] and crates["meta"]["total"] == 0, f"crate 目录应为空: {crates}"

for path in (
    "/api/rustup/snapshots?page=1&size=1",
    "/api/rustup/channels?page=1&size=1",
    "/api/jobs?page=1&size=1",
):
    page = get(path)["data"]
    assert page["items"] == [] and page["total"] == 0, f"{path} 应为空: {page}"

cache = get("/api/rustup/cache?size=1")["data"]
summary = cache["summary"]
assert summary["totalEntries"] == 0 and summary["totalBytes"] == 0, f"代理缓存应为空: {summary}"
assert cache["page"]["items"] == [], f"代理缓存列表应为空: {cache['page']}"

print("冷态断言通过：仓库 2 条，crate/快照/channel/任务/代理缓存均为空")
PY
LEFTOVER_FILES="$(find "$DATA_DIR" -type f ! -name "cratestack.db" ! -name "cratestack.db-wal" ! -name "cratestack.db-shm" -print -quit 2>/dev/null || true)"
if [ -n "$LEFTOVER_FILES" ]; then
  echo "全新启动后存储目录不应存在缓存文件，发现: $LEFTOVER_FILES" >&2; exit 1
fi

echo "== 3. 在全新无 Rust 容器内冷启动拉取并执行集成测试（$BACKEND）"
DOCKER_ENV=(
  -e "VERIFY_BACKEND=$BACKEND"
  -e "CRATESTACK_SERVICE_BASE=$SERVICE_BASE"
  -e "VERIFY_GIT_URL=$GIT_URL"
  -e "VERIFY_GIT_BRANCH=$GIT_BRANCH"
  -e "VERIFY_RUST_VERSION=$RUST_VERSION"
  -e "VERIFY_TARGET=$TARGET"
)
if [ "$BACKEND" = postgres ]; then
  DOCKER_ENV+=(-e "VERIFY_PG_URL=$VERIFY_PG_URL")
fi
docker run --rm --name "cratestack-cold-verify-$$" "${DOCKER_ENV[@]}" \
  -v "$ROOT/docker/verify/verify.sh:/verify.sh:ro" "$IMAGE" bash /verify.sh

echo "== COLD ROUND OK ($BACKEND)"
# trap 负责停止本机服务、删除 ./data 与本轮 PostgreSQL 数据库
