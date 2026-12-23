# CrateStack

企业级 Rust 依赖仓库平台，提供私有 Cargo registry、rustup 镜像、上游代理与运维管理能力。

- 语言 / 工具链：Rust 2024 edition，要求 `rustc >= 1.94`（由 SeaORM 2 与 sqlx 0.9 决定）
- 服务端框架：axum 0.8 + tokio 1
- 数据访问：SeaORM 2，支持 SQLite（默认，本地单文件）与 PostgreSQL
- 管理端：仓库内 [web/](web/) 子项目，Vue 3.5 + TypeScript + Vite + Element Plus
- 文档入口：[docs/README.md](docs/README.md)
- 协作规范：[AGENTS.md](AGENTS.md)、[web/AGENTS.md](web/AGENTS.md)

## 能力域

| 能力 | 说明 |
| --- | --- |
| Cargo 仓库 | 私有 crate 发布、sparse index、下载、yank、owner 管理 |
| rustup 镜像 | dist / update 通道镜像、快照、多代理同步 |
| 代理缓存 | crates.io / rsproxy 等上游索引与制品缓存、stale-while-revalidate |
| 导入导出 | Cargo 仓库包、rustup 快照包的多卷导入导出 |
| 运维管理 | 任务队列、本地扫描、仪表盘、系统环境探测 |

## 当前状态

平台能力已覆盖 Cargo、rustup、代理缓存、导入导出与运维管理；架构基线见 [docs/decisions/0001-rust-architecture.md](docs/decisions/0001-rust-architecture.md)。

## 快速开始

~~~bash
cargo build --workspace
cargo run -p cratestack-server
~~~

### 运行测试

集成测试默认使用 PostgreSQL（每个用例独立 schema）；设置 `CRATESTACK_TEST_BACKEND=sqlite`（或把 `CRATESTACK_TEST_DATABASE_URL` 写成 `sqlite:` 前缀）时改为每个用例独立 SQLite 临时库文件：

~~~bash
# PostgreSQL
export CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres
export CRATESTACK_MIGRATIONS_DIR=$PWD/migrations
cargo test --workspace

# SQLite（每用例临时库，进程退出自动删除）
CRATESTACK_TEST_BACKEND=sqlite CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace
~~~

- `CRATESTACK_MIGRATIONS_DIR` 默认会从当前工作目录与 `CARGO_MANIFEST_DIR` 向上回溯查找
  `migrations/`；显式设置可避免多工作副本场景下定位歧义。
- 未配置数据库时集成测试会打印「跳过…」并计为通过。CI（`.github/workflows/ci.yml` 与
  `.github/workflows/release.yml`）同时运行 PostgreSQL 与 SQLite 两套全量测试，且必须设置
  `CRATESTACK_TEST_REQUIRE_DB=1`，此时无法连接或创建数据库会直接失败，避免假绿灯：

~~~bash
CRATESTACK_TEST_REQUIRE_DB=1 \
CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres \
CRATESTACK_MIGRATIONS_DIR=$PWD/migrations \
cargo test --workspace
~~~

### Web 管理端

管理端源码在 [web/](web/)，开发态通过 Vite 代理访问后端（后端不配置 CORS，必须走代理）：

~~~bash
cd web
npm ci
npm run dev     # http://localhost:8090，/dev-api 代理到 http://localhost:8080/api
~~~

生产构建与验证：

~~~bash
cd web
npm run build       # 产物在 web/dist
npm run test        # Vitest 单元测试
npm run check:bundle  # 校验入口与分包体积预算
npx vue-tsc --noEmit
~~~

`web/dist` 不随仓库提交。构建 `cratestack-server` 之前必须先执行 `npm run build --prefix web`：
`crates/cratestack-api/build.rs` 会把整个 `web/dist` 转成 `include_bytes!` 资源表打进二进制，
因此发行包只有一个可执行文件，启动后访问 `http://<host>:8080/` 即是管理界面
（`/api` 为接口、`/swagger-ui/` 为 Swagger UI），不需要额外的 Nginx 托管静态文件。
缺少 `web/dist` 时编译仍会成功，只是产物不含管理界面。

### 数据库

默认使用本地 SQLite（`config/default.toml` 与内置默认值都是 `sqlite://data/cratestack.db`），
首次启动自动创建数据库文件并执行 `migrations/sqlite/` 下的迁移，不需要预装 PostgreSQL：

~~~bash
cargo run -p cratestack-server
~~~

改用 PostgreSQL 时只需覆盖连接串（后端由 scheme 决定）：

~~~bash
CRATESTACK_DATABASE__URL=postgres://cratestack:cratestack@127.0.0.1:5432/cratestack cargo run -p cratestack-server
~~~

SQLite 是单进程后端；多实例、高并发发布与同步场景请用 PostgreSQL。

### 发行包

~~~bash
cargo build --release --locked -p cratestack-server
~~~

支持 Linux（glibc / musl，x86_64 与 aarch64）与 Windows（GNU，x64 与 ARM64）共 6 个目标。
可直接用仓库自带的 `tools/build.py` 构建，也可用 `scripts/package.sh` / `scripts/package.ps1`
配合 CI（`.github/workflows/release.yml`）产出发行包；详见
[docs/operations/packaging.md](docs/operations/packaging.md) 与 [tools/README.md](tools/README.md)。
