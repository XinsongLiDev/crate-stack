# ADR 0001：从 Java 迁移到 Rust

本文档回答什么：为什么从 Spring Boot 迁移到 Rust，以及迁移的总体策略与边界。


- 状态：已接受
- 日期：2026-11-28

## 背景

现有服务端为 Spring Boot 3.5 / JDK 21 实现，7 个 Maven 模块、552 个 Java 文件、约 4.8 万行主代码。
运行依赖 JVM 与较多第三方库，部署体积与启动开销偏大，且并发模型依赖虚拟线程。

## 决策

将服务端迁移为 Rust 实现，edition 2024：

- Web：axum 0.8 + tokio
- 数据：SeaORM 2，支持 PostgreSQL 与 SQLite 双后端（后端由 `database.url` 决定，见 ADR 0003）；
  真实 MSRV 由 SeaORM 2 与 sqlx 0.9 决定为 `rustc 1.94`，仓库 `rust-toolchain.toml` 锁定 1.99.0
- 错误：thiserror + 统一 `AppError`
- 文档：utoipa 生成 OpenAPI
- 日志：tracing

对外协议（HTTP 路径、响应结构、错误码、枚举 int code、存储路径语义、导入导出格式）保持逐字等价。

## 理由

- 单二进制交付，启动快、内存占用低，适合内网离线部署。
- tokio 的显式异步模型比虚拟线程更可控，便于约束阻塞调用。
- 类型系统与 `Result` 传播减少空指针与隐式异常路径。
- 与 Cargo / rustup 生态同语言，协议实现与测试工具链统一。

## 后果

正面：

- 部署产物从 JVM + jar 变为单文件，镜像体积显著下降。
- 编译期即可发现大部分错误路径遗漏。

负面：

- 需要重写全部 117 个端点与 282 条错误码，工作量集中在协议对齐。
- 双后端意味着每个新增迁移要写两份方言脚本，原生 SQL 必须经 `db.get_database_backend()` 取方言。
- 团队需要 Rust 异步与所有权经验。
- SeaORM 与 AutoTable 的迁移语义不同，需要显式迁移脚本。

## 替代方案

- 保留 Java 仅替换存储层：不解决部署与启动开销问题。
- 用 Kotlin 重写：仍依赖 JVM，收益有限。
