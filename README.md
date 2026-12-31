# CrateStack

[English](README.en.md)

企业级 Rust 依赖仓库平台，提供私有 Cargo registry、rustup 镜像、上游代理、离线导入导出与运维管理能力。

- 工具链：Rust 2024 edition，要求 `rustc >= 1.94`，`rust-toolchain.toml` 固定 `1.99.0`
- 服务端：axum 0.8 + tokio 1 + SeaORM 2，默认 SQLite，可选 PostgreSQL
- 管理端：[web/](web/)，Vue 3.5 + TypeScript + Vite + Element Plus
- 文档入口：[docs/README.md](docs/README.md)
- 配置样例：[config/default.toml](config/default.toml)（英文注释版：[config/default.en.toml](config/default.en.toml)）
- 协作规范：[AGENTS.md](AGENTS.md)、[web/AGENTS.md](web/AGENTS.md)

## 能力域

| 能力 | 说明 |
| --- | --- |
| Cargo 仓库 | 私有 crate 发布、sparse index、下载、yank、owner 管理 |
| rustup 镜像 | dist / update 通道镜像、快照、多代理同步 |
| 代理缓存 | crates.io / rsproxy 等上游索引与制品缓存、stale-while-revalidate |
| 导入导出 | Cargo 仓库包、rustup 快照包的多卷导入导出 |
| 运维管理 | 任务队列、本地扫描、仪表盘、系统环境探测 |

## 项目背景与维护说明

 2022 年开始接触 Rust 后，一直觉得本地和内网环境下的开发体验不够友好。尤其是多人协作时，工具链、第三方依赖和索引同步往往各搞一套，缺少统一方案；现有工具大多偏向 Cargo 仓库管理，对 rustup 工具链和内网场景的支持都比较有限，因此我开始开发这个项目。

项目在 2025 年先实现过一版 Java 版本，但体验不够理想；现在借助 AI 完成了向 Rust 的全面迁移。目前大部分功能已经稳定，欢迎大家提交 Issue、PR 或参与共建。由于平时上班无法开发，我只能利用下班时间维护，响应和改动会比较慢，感谢理解。

> 说明：项目中的 `tools/` 与 Python 脚本首次运行需要自行准备代理访问外网，用于下载并缓存依赖；依赖缓存到本地后，后续执行不再需要代理。

## 快速开始

~~~bash
cargo build --workspace
cargo run -p cratestack-server
~~~

默认数据库为 SQLite（`sqlite://data/cratestack.db`），首次启动自动创建并执行 `migrations/sqlite/` 迁移。改用 PostgreSQL 覆盖连接串即可（后端由 scheme 决定）：

~~~bash
CRATESTACK_DATABASE__URL=postgres://cratestack:cratestack@127.0.0.1:5432/cratestack cargo run -p cratestack-server
~~~

SQLite 是单进程后端；多实例、高并发发布与同步场景请使用 PostgreSQL。

## 测试

集成测试默认使用 PostgreSQL（每个用例独立 schema）；设置 `CRATESTACK_TEST_BACKEND=sqlite` 时改为每用例独立 SQLite 临时库：

~~~bash
export CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres
export CRATESTACK_MIGRATIONS_DIR=$PWD/migrations
cargo test --workspace

# SQLite
CRATESTACK_TEST_BACKEND=sqlite CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace
~~~

- 未配置数据库时测试会打印「跳过…」并计为通过；CI（`.github/workflows/ci.yml`、`release.yml`）必须设置 `CRATESTACK_TEST_REQUIRE_DB=1`，无法连接时会直接失败。
- `CRATESTACK_MIGRATIONS_DIR` 默认从当前工作目录与 `CARGO_MANIFEST_DIR` 向上查找 `migrations/`，显式设置可避免多副本场景歧义。
- PostgreSQL 与 SQLite 在 CI 中全量运行；修改数据库迁移须在空库执行全部迁移并再执行一次确认幂等。

## Web 管理端

开发态通过 Vite 代理访问后端（后端不配置 CORS，必须走代理）：

~~~bash
cd web
npm ci
npm run dev     # 监听 http://localhost:8090，/dev-api 代理到 http://localhost:8080/api
~~~

生产构建与校验：

~~~bash
cd web
npm run build
npm run test
npm run check:bundle
npx vue-tsc --noEmit
~~~

`web/dist` 不随仓库提交。构建 `cratestack-server` 前应执行 `npm run build --prefix web`：`crates/cratestack-api/build.rs` 会把整个 `web/dist` 通过 `include_bytes!` 打进二进制，产物无需额外 Nginx 托管静态文件；缺少 `web/dist` 时仍可编译，只是不含管理界面。

## 发行包

支持 Linux（glibc / musl，x86_64 与 aarch64）与 Windows（GNU，x64 与 ARM64）共 6 个目标。可用 `tools/build.py` 或 `scripts/package.sh` / `scripts/package.ps1` 配合 `.github/workflows/release.yml` 产出，详见 [docs/operations/packaging.md](docs/operations/packaging.md) 与 [tools/README.md](tools/README.md)。

## 支持项目

说句实在话，本人只是个穷「吗喽」，背着房贷，快吃不起饭了，Token 也快烧不动了。如果你觉得 CrateStack 对你有帮助，欢迎扫码请作者喝杯咖啡；也欢迎直接提 Issue 或 PR 一起完善项目，感谢每一份支持！

| 微信支付 | 支付宝 |
| :---: | :---: |
| <img src="docs/assets/donation/wechat-pay.png" alt="微信支付收款码" width="260" /> | <img src="docs/assets/donation/alipay.jpg" alt="支付宝收款码" width="260" /> |

## 许可证

本项目基于 [MIT 许可证](LICENSE) 开源。
