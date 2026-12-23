#!/bin/sh
# 容器入口：把 CRATESTACK_* 环境变量透传给服务端，缺省用镜像内 config/default.toml。
set -eu
exec /app/cratestack-server "$@"
