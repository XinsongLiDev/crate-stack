# 0010 管理端登录限流与登录审计

本文档回答什么：管理端登录接口的频率限制策略、锁定语义与结构化登录审计的取舍。

- 状态：已采纳
- 日期：2026-12-17
- 关联：`docs/protocols/auth.md`、`docs/protocols/errors.md`、`docs/decisions/0007-numeric-error-codes.md`

## 背景

管理端登录接口 `POST /api/admin/session` 原先直接校验凭据，没有任何失败限流、锁定或登录审计。
口令错误时虽然配置账号使用常量时间比较、数据库账号使用固定 dummy 摘要，但攻击者仍可无限重试，
且登录成功或失败后只留下普通业务日志，无法按事件字段检索和告警。

## 决策

1. **按客户端 IP 与用户名组合限流**。键为 `client_ip + username.trim().to_ascii_lowercase()`；
   同一键在 15 分钟内连续失败 5 次后锁定 5 分钟。成功登录清除计数，窗口过期或锁定到期也清零。
2. **渐进延迟**：第 n 次失败后的下一次尝试前延迟
   `min(100ms × 2^(n-1), 2000ms)`，n 从 1 开始，降低暴力尝试速率，同时避免无上限延迟占住请求。
3. **锁定返回独立错误码**：新增 `42902 AdminLoginRateLimited`（HTTP 429，默认消息
   “登录失败次数过多，请稍后再试”）。锁定期内即使口令正确也拒绝，并附带 `Retry-After` 响应头与
   含剩余秒数的消息。不复用 `42901 CargoPublishConcurrencyLimit`，也不把锁定伪装成 `40101`
   凭据错误，便于客户端和监控区分。
4. **IP 取 TCP 连接信息**：生产服务使用 `Router::into_make_service_with_connect_info::<SocketAddr>()`
   注入 `ConnectInfo<SocketAddr>`。不信任 `X-Forwarded-For`，避免攻击者伪造来源绕过限流或
   把他人锁在门外；缺失连接信息时记为 `unknown`。
5. **进程内内存实现**：限流状态放在 `AppState` 共享的 `AdminLoginLimiter` 中，键数量上限 4096，
   满时先清理过期条目，再淘汰最旧条目以限制内存占用。状态不跨实例共享，重启后清零；多实例需要
   全局限流时应在反向代理或网关层补充。
6. **结构化审计使用 tracing**：登录成功、失败与限流分别写一条结构化日志，target 为
   `cratestack::admin::audit`，事件字段固定为 `event = "admin_login"`、`outcome`（`success` / `failure` /
   `locked`）、`username`、`client_ip`、`subject`（`database` / `config` / `disabled`）、
   `reason`（`validation_failed` / `invalid_credentials` / `internal_error`）、`request_id`，
   限流时额外带 `retry_after_secs`。**任何字段都不记录口令**。
7. **只对真正的凭据失败计数**：只有 `40101 AdminUnauthorized` 计入失败；空用户名、空口令等
   `40008 ValidationFailed` 与内部错误不计入失败，但同样写失败审计日志。
8. **暂不引入配置项与审计表**：限流阈值先采用代码常量，避免在配置校验、环境变量映射与部署文档中
   扩散；审计先使用既有 tracing 日志体系，不新增数据库表与同步写库开销。若后续需要按配置调整或
   集中审计查询，再评估配置化与审计存储。

## 后果

- 同一出口 IP 下多个用户共享 NAT 时，只有同一用户名被锁定，不会因一个账号失败而波及其他用户名。
- 若部署在多实例后面且没有网关限流，攻击者可通过轮换实例绕过部分限制；这是本决策已知边界。
- 锁定期间该 IP + 用户名的合法登录会被拒绝 5 分钟，需等待锁定到期或从其他来源登录。
- `/api/admin/session` 仍按匿名契约放行，限流与审计在登录 handler 内执行，不改变鉴权中间件的路径规则。
