# ADR 0003：数据库双后端与多平台打包

本文档回答什么：数据库双后端与多平台打包的架构决策和约束。


- 状态：已接受
- 日期：2026-11-29

## 背景

Java 版只支持 PostgreSQL，部署时必须额外准备数据库实例。内网单机场景（离线仓库、评测环境、
个人开发机）不需要独立数据库服务，多一个组件就多一处运维负担。同时，原交付形态只有源码与 `cargo run`，
Windows 客户端环境（Win10 / Win11）缺少可执行产物。

## 决策

1. 数据库支持 PostgreSQL 与 SQLite 双后端，**后端由 `database.url` 的 scheme 决定**：
   `postgres://` / `postgresql://` 走 PostgreSQL，`sqlite:` / `sqlite://` 走 SQLite。不新增 `backend` 配置键。
2. SQLite 通过 `sqlx` 的 `sqlite-bundled` 静态内嵌，`create_if_missing`、`journal_mode=WAL`、
   `synchronous=NORMAL`、`foreign_keys=ON`、`busy_timeout=acquire_timeout_ms` 在连接时固定设置。
3. 迁移脚本按方言分目录：`migrations/`（PostgreSQL）与 `migrations/sqlite/`（SQLite），版本号必须一一对应。
4. 发行包覆盖 6 个目标三元组：`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、
   `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`x86_64-pc-windows-gnu`、
   `aarch64-pc-windows-gnullvm`。Windows 10 与 Windows 11 共用同一份产物（最低 Win10 1809），
   不为两个版本分别编译。Windows ARM64 没有 GNU 目标，只能用 `gnullvm` 变体，其工具链是 LLVM 而非
   GNU `gcc`，但 ABI 与运行库边界仍是 MinGW-w64 一套。Linux 的 glibc 与 musl 两种 ABI 都出，
   musl 产物静态链接，可跑在任意发行版上。

## 理由

- 后端由 URL 决定：少一个配置键就少一处可能冲突的事实来源；切换后端只改一行配置。
- SQLite 用 `bundled`：目标机不需要安装 SQLite，产物仍是自包含单文件，符合内网离线部署诉求。
- 迁移分目录而非运行时改写 SQL：方言差异（自增、时间、布尔、占位符）在 SQL 文本层面不可靠地自动转换，
  显式两份可读、可 diff、可直接在 `sqlite3` CLI 里验证。
- Windows 只出一个产物：Windows 10 与 11 的内核与 CRT 兼容边界一致，分别编译只会制造两份行为待验证的二进制。

## 后果

正面：

- 单机部署零外部依赖：一个可执行文件 + 一个 `.db` 文件即可运行。
- Windows 与 Linux 产物同源同版本，行为差异被压到平台层（路径分隔符、可用空间探测）。

负面：

- 每个新增迁移必须提交两份方言脚本，且版本号必须一致（启动时校验）。
- SQLite 不支持 `SELECT ... FOR UPDATE`，行级锁降级为依赖单写者事务；将来引入多进程
  （`--worker-only` 拆分部署，尚未实现）时必须使用 PostgreSQL。
- 原生 SQL 禁止硬编码 `DbBackend::Postgres`，聚合必须显式 `CAST(... AS BIGINT)`。
- CI 需要 Windows runner，单次发布构建时间约翻倍。

## 替代方案

- 只做 SQLite：无法支撑多进程与高并发同步任务，且丢弃存量 PostgreSQL 部署。
- 用 ORM 自动生成两种方言：SeaORM 的 schema builder 不覆盖既有索引命名与 `IF NOT EXISTS` 语义，
  会与 Java 版的索引名产生偏差。
- Windows 分别编译 Win10 / Win11 两份：收益为零，验证成本翻倍。
- 用 `cargo-zigbuild` 交叉编译替代 Windows runner：实测不可用，zig 的 `dlltool` 生成的 import lib 与
  MinGW-w64 布局不符，链接期报 `unable to find dynamic system library "libpthread.a"`；Windows x64 必须用
  真 MinGW-w64 `gcc` 与 `dlltool`。正式产物一律来自 CI。
- 只出 `x86_64-unknown-linux-gnu`：无法覆盖 musl 发行版（Alpine）与 ARM64 主机，且 glibc 下限被构建主机的
  glibc 版本抬到 2.30；补 musl 与 aarch64 后这两个限制同时消失。