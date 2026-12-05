# ADR 0004：Cargo 发布并发准入与索引缓存失效

本文档回答什么：Cargo publish 的并发准入策略、错误码与稀疏索引缓存失效粒度决策。

- 状态：已接受
- 日期：2026-12-05

## 背景

场景一：同一 crate 的不同版本并发发布。数据库唯一索引 `uk_crate_version_registry_name_semver` 保证版本唯一，首次发布 concurrent owner 登记已用 `ON CONFLICT DO NOTHING` 做幂等，artifact 登记也已用 `ON CONFLICT DO NOTHING` 处理重复 sha256，正确性有保障。

场景二：一次性并发提交 1w+ crate。每个 publish 请求需要多次数据库往返（认证、权限、查重、事务写入）和两次阻塞线程池任务（解压 Cargo.toml、落盘 SHA-256），而数据库连接池默认只有 20 条连接、获取超时 3 秒。无准入控制时，第 21 个并发请求开始排队，超时后返回 500；批量发布还会让原 registry 级索引缓存失效反复清空整个 registry 的缓存，命中率坍塌。

## 决策

1. 在 `AppState` 加进程级 `Arc<Semaphore>`，许可数为 `database.max_connections` 的 60%（向下取整，至少 1），默认 20 连接时为 12。publish handler 在解析请求体前尝试获取许可，获取不到立即返回 HTTP 429 与错误码 `CARGO_PUBLISH_CONCURRENCY_LIMIT`。
2. 该闸门为进程级，多实例部署时每个实例独立计数；不引入分布式限流组件。
3. sparse index 缓存失效改为按 crate 精确失效：新增 `invalidate_crate(registry, crate)`，只删除 `{registry}:{index_path}` 条目；publish 与 yank 走精确失效，只有索引重建仍全量失效。
4. 新增稳定错误码 `CARGO_PUBLISH_CONCURRENCY_LIMIT`（429），同步 `docs/protocols/errors.md` 与 `crates/rsp-common/src/error/code.rs` 的目录测试。

## 理由

- 失败快速返回 429 而不是等 3 秒超时后返回 500：客户端可据此退避重试，服务端也不会把连接池打满。
- 留 40% 连接给读请求与后台任务：批量发布期间索引、检索与下载不应被完全饿死。
- 精确失效保留其他 crate 刚缓存的索引：批量发布时每个请求只让一个 key 短暂失效，避免缓存命中率坍塌与 DB 查询翻倍。
- 不引入分布式限流：当前部署形态以单实例为主，进程内闸门零依赖；多实例只需在前面挂具备限流能力的反代。

## 后果

正面：

- 大批量并发发布超过阈值时稳定返回 429，不再产生连接超时级联 500。
- 索引缓存命中率不再被 publishes 成片打断。

负面：

- 客户端需要对 429 做退避重试；一次性 1w+ 并发不会全部成功，需要客户端限流或改走导入/任务队列路径。
- 多实例部署的全局并发上限等于实例数 × 每实例许可数，需要运维侧按实例数配置反代限流。
