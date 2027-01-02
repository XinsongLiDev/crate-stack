# ADR 0004：Cargo 发布并发准入与索引缓存失效

本文档回答什么：Cargo publish 的并发准入策略、错误码与稀疏索引缓存失效粒度、缓存淘汰策略。

- 状态：已接受
- 日期：2026-12-05

## 背景

- 同一 crate 不同版本并发发布：`uk_crate_version_registry_name_semver` 唯一索引保证版本唯一；concurrent owner 登记与 artifact 登记均以 `ON CONFLICT DO NOTHING` 幂等处理重复 sha256。
- 1w+ 并发提交：每个 publish 需多次数据库往返（认证、权限、查重、事务写入）与两次阻塞线程池任务（解压 Cargo.toml、落盘 SHA-256），而数据库连接池默认配置 8 条连接（PostgreSQL 推荐 20）、获取超时 3 秒；无准入控制时第 9 个并发请求起排队，超时后返回 500。批量发布还会使 registry 级索引缓存反复整体失效，命中率坍塌。

## 决策

1. 进程级准入：`AppState` 持有 `Arc<Semaphore>`，许可数为 `database.max_connections` 的 60%（向下取整，至少 1；默认 8 连接时为 4，PostgreSQL 推荐 20 连接时为 12）；publish handler 在解析请求体前尝试获取许可，获取不到立即返回 HTTP 429 与错误码 `42901`。
2. 闸门为进程级，多实例部署各自独立计数；不引入分布式限流组件。
3. sparse index 缓存按 crate 精确失效：`invalidate_crate(registry, crate)` 只删除 `{registry}:{index_path}` 条目；publish 与 yank 走精确失效，只有索引重建仍全量失效。
4. `42901`（HTTP 429）为稳定错误码，同步 `docs/protocols/errors.md` 与 `crates/cratestack-common/src/error/code.rs` 的目录测试。
5. 索引缓存淘汰改为 LRU：`IndexCache` 维护单调递增时钟，条目记录 `last_used`；写入前先清理过期条目，再在「条目数 ≥ 512 或字节数 + 新条目 > 64 MiB」时按 `last_used` 最小逐个淘汰直到容纳新条目；命中刷新 `last_used`，TTL 仍以写入时间起算。

## 理由与后果

- 失败快速返回 429 而非等 3 秒超时返回 500，客户端可退避重试，服务端不把连接池打满；保留 40% 连接给读请求与后台任务，批量发布期间索引、检索与下载不被饿死。
- 精确失效只让单个 key 短暂失效，避免批量发布时命中率坍塌与 DB 查询翻倍；LRU 只淘汰最冷条目，避免 `clear()` 把热点索引与冷门条目一起清空，稳态命中率与内存占用可预期。
- 单实例为主，进程内闸门零依赖；多实例全局并发上限 = 实例数 × 每实例许可数，需在反向代理限流。
- 代价：客户端需对 429 做退避重试（一次性 1w+ 并发需客户端限流或改走导入/任务队列）；单条索引超过 64 MiB 无法被缓存，每次读取回源构建（正常 crate 索引远小于该阈值）。
