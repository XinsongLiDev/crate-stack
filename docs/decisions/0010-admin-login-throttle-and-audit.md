# 0010 管理端登录限流与登录审计

本文档回答什么：管理端登录接口的频率限制策略、锁定语义与结构化登录审计的取舍。

- 状态：已采纳 | 日期：2026-12-17 | 更新：2026-12-31（补充 IP 兜底限流、并发预占与登录字段长度上限）
- 关联：[../protocols/auth.md](../protocols/auth.md)、[../protocols/errors.md](../protocols/errors.md)、[0007-numeric-error-codes.md](0007-numeric-error-codes.md)

## 背景

管理端登录接口 `POST /api/admin/session` 原先直接校验凭据，没有任何失败限流、锁定或登录审计；口令错误时配置账号使用常量时间比较、数据库账号使用固定 dummy 摘要，但攻击者仍可无限重试，且登录成功或失败只留下普通业务日志，无法按事件字段检索和告警。

## 决策

1. **双维度限流**：主键为 `client_ip + username.trim().to_ascii_lowercase()`，同一键在 15 分钟内连续失败 5 次后锁定 5 分钟；同时维护纯客户端 IP 维度，15 分钟内跨用户名累计失败 20 次后锁定 5 分钟，防止随机轮换用户名绕过主键。成功登录清除主键计数与锁定，IP 累计失败只按窗口或锁定期到期清理。
2. **渐进延迟**：同一主键第 n 次失败后的下一次尝试前延迟 `min(100ms × 2^(n-1), 2000ms)`，n 从 1 开始；IP 兜底维度只负责锁定，不额外叠加渐进延迟，避免单个账号失败波及同一出口 IP 的其他用户。
3. **锁定返回独立错误码**：新增 `42902 AdminLoginRateLimited`（HTTP 429，默认消息「登录失败次数过多，请稍后再试」）。锁定期内即使口令正确也拒绝，并附带 `Retry-After` 响应头与含剩余秒数的消息。不复用 `42901 CargoPublishConcurrencyLimit`，也不把锁定伪装成 `40101` 凭据错误，便于客户端和监控区分。
4. **IP 取 TCP 连接信息**：生产服务使用 `Router::into_make_service_with_connect_info::<SocketAddr>()` 注入 `ConnectInfo<SocketAddr>`。不信任 `X-Forwarded-For`，避免攻击者伪造来源绕过限流或把他人锁在门外；缺失连接信息时记为 `unknown`。
5. **进程内内存实现与并发预占**：限流状态放在 `AppState` 共享的 `AdminLoginLimiter` 中，主键上限 4096、IP 键上限 1024，满时先清理过期条目，再淘汰最旧且无进行中尝试的条目。检查与预占在同一次加锁内完成，进行中的登录尝试计入当前失败额度，并发请求不能同时越过阈值；请求取消或内部错误时通过守卫释放预占，不记为失败。状态不跨实例共享，重启后清零；多实例需要全局限流时应在反向代理或网关层补充。
6. **结构化审计使用 tracing**：登录成功、失败与限流分别写一条结构化日志，target 为 `cratestack::admin::audit`，事件字段固定为 `event = "admin_login"`、`outcome`（`success` / `failure` / `locked`）、`username`、`client_ip`、`subject`（`database` / `config` / `disabled`）、`reason`（`validation_failed` / `invalid_credentials` / `internal_error`）、`request_id`，限流时额外带 `retry_after_secs`。**任何字段都不记录口令**。
7. **只对真正的凭据失败计数**：只有 `40101 AdminUnauthorized` 计入失败；空用户名、空口令等 `40008 ValidationFailed` 与内部错误不计入失败，但同样写失败审计日志。
8. **暂不引入配置项与审计表**：限流阈值先采用代码常量，审计先使用既有 tracing 日志体系，不新增数据库表与同步写库开销；若后续需要按配置调整或集中审计查询，再评估配置化与审计存储。
9. **登录字段长度上限**：`username` 去除首尾空白后不超过 128 个 Unicode 字符，`password` 不超过 1024 字节；校验在限流预占前执行，超限返回 `40008` 且不消耗失败次数，避免超长输入拖慢哈希校验。

## 后果

- 同一出口 IP 下多个用户共享 NAT 时，单个用户名失败只锁定该主键；但跨用户名累计失败达到 20 次后整个 IP 会被锁定 5 分钟，可能影响该出口 IP 下的其他合法用户，需要在网关层允许时按真实源 IP 拆分。
- 若部署在多实例后面且没有网关限流，攻击者可通过轮换实例绕过部分限制；这是本决策已知边界。锁定期间该 IP + 用户名的合法登录会被拒绝 5 分钟，需等待锁定到期或从其他来源登录。
- `/api/admin/session` 仍按匿名契约放行，限流与审计在登录 handler 内执行，不改变鉴权中间件的路径规则。
