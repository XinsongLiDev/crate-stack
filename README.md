# RSP Manager

企业级 Rust 依赖仓库平台，由 Java（Spring Boot 3.5 / JDK 21）实现迁移而来。

- 语言 / 工具链：Rust 2024 edition，要求 `rustc >= 1.94`（由 SeaORM 2 与 sqlx 0.9 决定）
- 服务端框架：axum 0.8 + tokio 1
- 数据访问：SeaORM 2，支持 PostgreSQL（默认）与 SQLite
- 文档入口：[docs/README.md](docs/README.md)
- 协作规范：[AGENTS.md](AGENTS.md)

## 能力域

| 能力 | 说明 |
| --- | --- |
| Cargo 仓库 | 私有 crate 发布、sparse index、下载、yank、owner 管理 |
| rustup 镜像 | dist / update 通道镜像、快照、多代理同步 |
| 代理缓存 | crates.io / rsproxy 等上游索引与制品缓存、stale-while-revalidate |
| 导入导出 | Cargo 仓库包、rustup 快照包的多卷导入导出 |
| 运维管理 | 任务队列、本地扫描、仪表盘、系统环境探测 |

## 当前状态

迁移进行中。阶段划分见 [docs/migration/roadmap.md](docs/migration/roadmap.md)，
功能对照见 [docs/migration/parity.md](docs/migration/parity.md)。

## 快速开始

~~~bash
cargo build --workspace
cargo test --workspace
cargo run -p rsp-server
~~~

### SQLite 单机模式

~~~bash
RSP_DATABASE__URL=sqlite://data/rsp.db cargo run -p rsp-server
~~~

首次启动自动创建数据库文件并执行 `migrations/sqlite/` 下的迁移。

### 发行包

~~~bash
cargo build --release --locked -p rsp-server
bash scripts/package.sh
~~~

支持 Linux x86_64 与 Windows 10/11 x64，详见 [docs/operations/packaging.md](docs/operations/packaging.md)。
