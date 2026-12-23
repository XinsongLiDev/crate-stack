# ADR 0001：Rust 服务端架构基线

## 本文档回答什么

CrateStack 服务端采用 Rust 实现的技术选型、分层边界与对外协议原则。

- 状态：已接受
- 日期：2026-11-28（2026-12-04 改写为 Rust 原生口径）

## 背景

服务端需要一个适合内网离线部署、单二进制交付、启动快且内存占用低的运行形态。
Cargo / rustup 仓库涉及大量文件流、并发下载与校验，异步模型需要显式、可约束。

## 决策

服务端使用 Rust edition 2024，技术基线如下：

- Web：axum 0.8 + tokio 1；仅 `cratestack-api` / `cratestack-server` 依赖 axum。
- 数据：SeaORM 2，支持 PostgreSQL 与 SQLite 双后端（后端由 `database.url` 的 scheme 决定，见 [../architecture/database.md](../architecture/database.md)）；
  MSRV 由 SeaORM 2 与 sqlx 0.9 决定为 `rustc 1.94`，仓库 `rust-toolchain.toml` 锁定 1.99.0。
- 错误：统一 `AppError`（`crates/cratestack-common/src/error/mod.rs`，手写 `Display`/`Error` impl），由 `cratestack-api` 实现 `IntoResponse` 响应映射；`thiserror` 只在 `cratestack-platform`、`cratestack-infra` 与 `cratestack-config` 的模块级错误类型上使用。
- 文档：utoipa 生成 OpenAPI。
- 日志：tracing，默认纯文本，可配置 JSON。
- 枚举：JSON、数据库与跨服务传输统一使用稳定 `int code`。
- 目录：数据库只保存相对路径；大文件经 `tmp/` 暂存与 SHA-256 校验后原子落盘。
- 部署：`deployment.mode` 用 `auto|intranet|internet|mixed` 表达运行边界，内网模式强制关闭在线能力。

对外协议（HTTP 路径、响应结构、错误码、枚举 int code、存储路径语义、导入导出格式）
以 `docs/protocols/` 为唯一事实来源；实现与文档不一致时同一修改内同步更新。

## 理由

- 单二进制交付，启动快、内存占用低，适合内网离线部署。
- tokio 的显式异步模型适合约束阻塞调用与共享状态边界。
- 类型系统与 `Result` 传播让错误路径在编译期即可被检查，减少隐式异常路径。
- 与 Cargo / rustup 生态同语言，协议实现与测试工具链统一。

## 后果

正面：

- 部署产物为单文件，镜像体积显著下降。
- 编译期即可发现大部分错误路径遗漏。
- 分层 crate 边界明确，领域逻辑不依赖 HTTP 框架。

负面：

- 双后端意味着每个新增迁移要写两份方言脚本，原生 SQL 必须经 `db.get_database_backend()` 取方言。
- 团队需要 Rust 异步与所有权经验。
- SeaORM 的迁移语义要求显式迁移脚本与幂等测试。

## 替代方案

- 继续使用 JVM 服务端：部署体积与启动开销不满足内网单机诉求。
- 仅替换存储层：无法解决运行模型与交付形态问题。
