# ADR 0009：拆分存活探针与就绪探针

本文档回答什么：为什么 `GET /api/health` 保持仅检查进程存活，新增 `GET /api/health/ready` 检查数据库与存储，以及为什么为就绪失败新增错误码 `50302` 而不复用 `50301`。

- 状态：已接受
- 日期：2026-12-17

## 背景

原实现中 `GET /api/health` 固定返回 `status: "ok"`，不查询数据库与存储；但部署文档将它描述为数据库不可用时返回 `503`，并同时称为存活探针。二者语义冲突：若把依赖检查塞进 `/api/health`，数据库短暂抖动会导致编排系统重启仍能正常服务的进程；若不检查依赖，运维又缺少可用的就绪信号。

`docs/operations/deployment.md` 的启动检查要求任一配置项失败即中止启动，但运行期依赖故障仍可能发生（数据库断连、存储目录被卸载或权限变化），需要独立端点暴露这类状态。

## 决策

1. **保留 `GET /api/health` 为存活探针**：只返回服务名、版本与启动时间，不访问数据库、存储或任何外部服务；成功始终 `200`。该端点不得做重查询。
2. **新增匿名端点 `GET /api/health/ready` 作为就绪探针**：
   - 数据库：执行 `SELECT 1`，超时预算固定 2 秒（`READINESS_DATABASE_TIMEOUT`）；未初始化数据库连接、查询失败或超时均判为未就绪。
   - 存储：在 `storage.root` 创建唯一探针文件 `.cratestack-readiness-probe-{pid}-{nanos}`，写入并刷新后删除；根目录不存在、不是目录或不可写均判为未就绪。该文件系统操作通过 `spawn_blocking` 执行，不阻塞异步线程。
   - 两项全部通过返回 `200`、统一响应外壳、`data.status = "ready"`、`data.checks = { database: "ok", storage: "ok" }`；任一失败返回 `503`、稳定错误码 `50302`、不返回 `data`。底层错误只作为内部诊断来源记录，不向客户端暴露驱动或路径细节。
3. **新增错误码 `50302 ServiceNotReady`**（HTTP 503，默认消息“服务未就绪”）。不复用 `50301 JobQueueUnavailable`：后者语义限定为任务队列不可用，复用会迫使监控按消息文本区分故障。`crates/cratestack-common/src/error/code.rs` 的规范变体与 `docs/protocols/errors.md` 同步扩展为 36 个稳定错误码。
4. **两个端点都匿名可访问**（`crates/cratestack-api/src/auth.rs` 的 `ANONYMOUS_PATTERNS`），否则认证开启时探针无法使用。

## 后果

- 编排系统应使用 `/api/health` 判断是否重启容器，使用 `/api/health/ready` 判断是否接入流量；两者不得互换。
- 就绪探针每次调用产生一次数据库往返和一次临时文件创建/删除，调用频率由运维探针间隔控制；数据库查询受 2 秒超时约束，不会无限挂起。
- 新增端点使 OpenAPI 路径数从 123 增至 124、操作数从 153 增至 154，`crates/cratestack-api/tests/openapi.rs` 与 `docs/protocols/api.md` 固定该数字，任何端点变更都会显式失败。
- 错误码总数从 35 增至 36，依赖错误码清单的测试与文档已同步更新。
