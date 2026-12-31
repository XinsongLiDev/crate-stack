# CrateStack 协作规范

本文件约束在本仓库内的一切修改。进入子目录工作时，同时遵守根目录本文件与目标目录内的 `AGENTS.md`。

## 1. 项目定位

CrateStack 是企业级 Rust 依赖仓库平台，提供：

- 私有 Cargo registry：crate 发布、sparse index、下载、yank、owner 管理
- rustup 工具链镜像：dist / update 双通道、快照、多代理同步
- 上游代理缓存：crates.io / rsproxy / tuna 等源的索引与制品缓存
- 仓库导入导出：Cargo 仓库包、rustup 快照包，支持多卷
- 运维能力：任务队列、本地扫描、存储对账、仪表盘、网络环境探测

能力边界、运行拓扑与部署模式见 `docs/architecture/overview.md`。

## 2. 技术栈

| 维度 | 选型 | 约束 |
| --- | --- | --- |
| 语言 | Rust edition 2024 | 最低 `rustc 1.94`（由 SeaORM 2 与 sqlx 0.9 决定），由 `rust-toolchain.toml` 固定 1.99.0 |
| Web | axum 0.8 + tokio 1 | 仅 `cratestack-api` / `cratestack-server` 依赖 axum |
| 数据 | SeaORM 2 + PostgreSQL | 迁移文件在 `migrations/` |
| 错误 | thiserror 2 | 统一 `AppError`，实现 `IntoResponse` |
| 序列化 | serde 1 + serde_json | 空值省略 |
| 日志 | tracing + tracing-subscriber | 默认纯文本（`plain`），可配 `json`；禁止 `println!` |
| 接口文档 | utoipa | OpenAPI 可网页查看且可测试 |
| 命令行 | clap 4（derive） | 仅 `apps/cratestack-server` 解析启动参数，定义在 `src/cli.rs` |
| 时间 | chrono | 一律 RFC 3339；日志时区由 `[logging].timezone` 配置，默认北京时间 |

升级主版本（axum / tokio / SeaORM）必须先写 ADR，并同步 `docs/`。

Rust 代码写法统一遵循 `docs/development/rust-coding-standards.md`，覆盖命名与格式化、数据类型与字符串、错误处理、公共 API 与宏、内存与并发、异步性能、依赖与弃用 API、类型安全、序列化兼容、测试和 feature flag；该文档与下文异步纪律、SQLx 专项规则、错误处理与校验并行生效，更具体条款优先。

## 3. 模块划分

~~~text
crates/
  cratestack-common/     统一响应、错误码、枚举协议、requestId
  cratestack-config/     配置结构、加载与校验
  cratestack-infra/      数据库、存储、HTTP 客户端、代理抓取、缓存
  cratestack-platform/   仓库、代理源、绑定、任务、仪表盘
  cratestack-cargo/      Cargo 域
  cratestack-rustup/     rustup 域
  cratestack-api/        axum 路由、中间件、错误映射、OpenAPI
apps/
  cratestack-server/     二进制入口
~~~

依赖方向（禁止反向、禁止环依赖）：

```text
cratestack-server → cratestack-api → {cratestack-cargo, cratestack-rustup} → cratestack-platform → cratestack-infra → cratestack-common
cratestack-server → cratestack-config
```

- `cratestack-cargo` 与 `cratestack-rustup` 互不依赖，共享能力下沉到 `cratestack-platform`。
- 新增 crate 必须同步更新 `docs/architecture/overview.md` 的 crate 布局与依赖方向。

## 4. 异步纪律（最高频出错点）

- 禁止阻塞 async 线程：`async fn` 中严禁直接调用 `std::fs`、同步 HTTP 客户端、`std::thread::sleep`。必须使用时包裹在 `tokio::task::spawn_blocking` 中。
- 禁止跨 `.await` 持锁：`std::sync::MutexGuard` 不得跨越 `.await` 点。需要异步锁时用 `tokio::sync::Mutex`，并尽量缩短临界区。
- 共享状态注入：必须通过 `axum::extract::State<Arc<AppState>>`。`static mut` 一律禁止。

## 5. SQLx 专项规则

- 查询构造：当前使用 SeaORM/SeaQuery 动态构造并参数化，禁止字符串拼接构造 SQL。若未来切回 sqlx 原生查询，则优先使用 `sqlx::query!` / `sqlx::query_as!` 宏与参数占位符（`$1`, `$2`），杜绝 SQL 注入风险。
- 连接池配置：`PgPoolOptions::new().max_connections(20).acquire_timeout(Duration::from_secs(3))`。禁止每个请求新建连接。
- 迁移文件：放在 `migrations/`，命名格式 `YYYYMMDDHHMMSS_name.sql`。禁止直接手动修改数据库结构。
- 离线缓存（`.sqlx/`，当前未启用）：仅当启用 sqlx 编译期宏时，CI 或无数据库沙盒才依赖 `.sqlx/`，此时必须提交缓存到版本控制；`cargo sqlx prepare` 后若不一致，重新 prepare 一次，第二次仍不一致则停止并输出 schema 差异报告。禁止删除缓存绕过 CI。当前启用 SeaORM 动态查询时无需该缓存。
- 提取器顺序：消费 Body 的提取器（如 `Json<T>`）必须是 handler 的最后一个参数，否则编译失败。

## 6. 错误处理与校验

- 禁止 `unwrap()` / `expect()`：运行时路径（非测试、非 main 启动期）严禁使用。必须用 `?` 将错误传播到 `AppError`。
- 统一错误类型：`crates/cratestack-common/src/error/mod.rs` 使用 `thiserror` 定义 `AppError`，由 `cratestack-api` 映射为恰当的 HTTP 状态码（400/401/403/404/500 等）与结构化 JSON 响应体。禁止将 `sqlx::Error` 直接暴露给客户端。
- 输入校验强制：所有请求体必须经过 `serde` + 领域构造函数校验（`validator` crate 为可选增强）。禁止信任未校验的输入直接入库。
- 日志：使用 `tracing`，禁止 `println!` / `eprintln!` 输出业务日志。

## 7. Axum 0.8+ 陷阱

- 路由语法：路径参数必须是 `{id}`，旧的 `:id` 语法会在 Router 构建时 panic。
- CORS：默认关闭，通过 `[server.cors].allowed_origins` 显式白名单 `allow_origin` 开启；生产环境禁止通配符与 `CorsLayer::permissive()`。

## 8. AI 循环防范（防死循环条款）

- 编译修复级联：修复借用检查/生命周期错误时，若修改 1 个文件引发 3 个以上其他文件的新错误，立即停止。输出完整依赖链（A → B → C），请求人工审核后再继续。
- 禁止：用 `.clone()` 满天飞或 `Arc<Mutex<>>` 一把梭来“压制”借用检查器错误。
- 依赖安装循环：`cargo fetch` / `cargo add` 失败后最多重试 2 次，第 3 次停止并报告。禁止在循环中反复升降 crate 版本碰撞兼容组合。
- clippy 抑制滥用：禁止 `#![allow(clippy::all)]` 或批量 `#[allow]` 让 lint 静默。单个豁免必须逐条写明注释理由。

## 9. 协议与接口约束

- 管理端 API 使用 REST + JSON，普通响应统一为 `{code, message, requestId, timestamp, data}`：成功 `code = "OK"`、`message = "操作成功"`；失败时 `code` 取稳定错误码，`data` 省略。完整约定见 `docs/protocols/http.md`。
- 分页统一为 `{items, page, size, total, hasNext}`，`page` 从 1 开始。
- GUI、Web 与服务端优先使用 REST + JSON + 流式文件上传下载。
- 全接口 Swagger 可网页查看且可测试。
- 文件下载接口直接返回二进制流，不包普通 JSON 返回结构；需设置 `Content-Length` / `ETag` / `Last-Modified`，必要时支持 Range。
- 错误响应使用统一错误模型，必须包含稳定错误码和 requestId；错误码清单见 `docs/protocols/errors.md`。
- Cargo 协议路径（`/api/cargo/{registry}/...`）返回 Cargo 原生格式，错误使用 `{"errors":[{"detail":"..."}]}`，禁止套统一响应包装。
- 枚举在 JSON、数据库、跨服务传输中一律使用稳定 `int code`，禁止持久化枚举名称。

## 10. 文档规范

- `docs/` 是唯一事实来源；代码与文档不一致时，同一修改内必须同步，禁止只改代码。
- 文档以中文正文为源（`docs/`、`README.md`、`web/README.md`、`tools/README.md`），英文镜像位于 `docs/en/`、`README.en.md`、`web/README.en.md`、`tools/README.en.md`；代码标识符、路径、配置键保持原文；事实变更时同一修改内同步中英两份。
- 每篇文档开头必须有「本文档回答什么」段落（英文镜像为 `What this document answers`）。
- 涉及路径、配置键、错误码、枚举值必须给出**精确值**，禁止「大概」「若干」。
- 新增或修改公共协议、目录结构、导入导出格式、兼容性决策时，必须同步：
  1. 对应 `docs/protocols/` 或 `docs/architecture/` 文档
  2. 影响面较大时新增 `docs/decisions/NNNN-标题.md` ADR
- 文档中的命令必须可直接复制执行，且与仓库当前结构一致。
- 禁止在文档中写入真实密钥、token、生产地址与个人绝对路径。
- 文档索引维护在 `docs/README.md`（英文镜像 `docs/en/README.md`），新增文档必须登记。

## 11. Git 提交规则

### 11.1 格式

```text
<type>(<scope>): <中文描述>
```

- `type` 取 `feat|fix|refactor|perf|test|docs|build|ci|chore|style`。
- `scope` 不固定，按实际改动模块填写，使用小写短横线或单词，例如 `gui`、`cargo`、`rustup`、`proxy`、`api`、`db`、`docs`、`common`。跨模块改动可用 `core` 或 `workspace`。
- 描述使用**中文**，动词开头，简明说明做了什么，不超过 50 字，句末不加句号。
- 示例：

```text
feat(gui): 增加仓库导入导出向导
fix(cargo): 修正稀疏索引路径大小写归一化
refactor(rustup): 拆分同步任务状态机
docs(docs): 补充错误码目录与枚举对照
chore(workspace): 初始化 Cargo workspace 骨架
```

### 11.2 约束

- 一个提交只做一件事；格式化改动与逻辑改动分开提交。
- 禁止 `update`、`fix bug`、`修改` 这类无信息量的描述。
- 提交前必须通过 `cargo fmt --check` 与 `cargo clippy --workspace -- -D warnings`。
- 禁止提交密钥、构建产物、`data/`、`target/`、`*.crate` 等（见 `.gitignore`）。
- 禁止 `git commit --amend` 修改已推送的提交；禁止对共享分支 `git push --force`。
- 分支命名：`feat/<scope>-<简述>`、`fix/<scope>-<简述>`。

### 11.3 正文（可选）

描述不足以说明动机时，空一行后写正文：

- 说明「为什么改」而非「改了什么」。
- 关联问题编号或 ADR，例如 `Refs: docs/decisions/0001-rust-architecture.md`。

## 12. 通用工程与数据约定

- 不提交密钥、token、证书私钥、真实生产配置和本地绝对路径。
- 不提交构建产物、依赖缓存、临时导入导出包和大文件仓库数据。
- 不新增 deprecated API 调用；发现相关旧用法时，应在同一修改范围内替换。
- 新增公共协议、目录结构、导入导出格式或兼容性决策时，必须在 `docs/` 中补充说明。
- 修改已有文件前先阅读当前实现，保留用户或其他任务已有改动。
- 运行态数据目录建议如下，实际部署路径通过配置控制：

```text
data/
  cargo/
    hosted/
    mirror/
    proxy-cache/
    index/
  rustup/
    dist-cache/
    update-cache/
  imports/
  exports/
  tmp/
```

- 大文件不入库：数据库只保存元数据、状态、摘要、路径、任务与审计记录。
- 文件写入必须经 `tmp/` 暂存并校验 SHA-256 后原子重命名。
- 数据库只保存相对路径，禁止绝对路径。

## 13. 验证要求

- 代码修改：`cargo build --workspace`、`cargo test --workspace`、`cargo clippy --workspace -- -D warnings`、`cargo fmt --check`。
- 涉及数据库：空库执行全部迁移，再执行一次确认幂等。
- 集成测试必须真实执行：设置 `CRATESTACK_TEST_REQUIRE_DB=1`、`CRATESTACK_TEST_DATABASE_URL` 与 `CRATESTACK_MIGRATIONS_DIR=$PWD/migrations`。
  数据库不可用时测试会打印「跳过…」并计为通过，只有 `CRATESTACK_TEST_REQUIRE_DB=1` 才能让这种情况失败。
- 涉及协议：新增端点必须有成功路径与错误路径的集成测试。
- 文档修改：保证命令、目录、配置键与当前实现一致，且 `docs/README.md` 链接可达。
