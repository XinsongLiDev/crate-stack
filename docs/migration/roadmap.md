# 迁移路线

## 本文档回答什么

Java → Rust 迁移的阶段划分、每阶段交付物与验收标准，以及阶段间的依赖顺序。

## 原则

- **文档先行**：任何阶段的实现开始前，对应协议与结构文档必须先落地。
- **行为等价优先于结构等价**：允许内部重构，但对外协议（路径、字段、错误码、枚举值）必须逐字对齐。
- **可运行优先**：每个阶段结束时 `cargo build` + `cargo test` 必须通过，主干始终可启动。
- **一次一个域**：不同时推进 Cargo 域与 rustup 域，避免半成品交叉依赖。

## 阶段

### 阶段 0：文档与仓库基线（已完成）

交付：

- `docs/` 全量文档体系（本目录 + architecture + protocols + operations）
- `AGENTS.md` 补全项目定位、技术栈、模块划分、文档规范、git 提交规则
- `.gitignore`、`README.md`
- `git init` 与首次提交

验收：

- `docs/README.md` 中每个链接可打开
- 错误码目录 282 条、枚举表、端点清单与 Java 源一致
- git 历史存在且提交信息符合规范

### 阶段 1：workspace 骨架（已完成）

交付：

- Cargo workspace：`rsp-common`、`rsp-config`、`rsp-infra`、`rsp-platform`、`rsp-cargo`、`rsp-rustup`、`rsp-api`、`rsp-server`（`apps/rsp-server`）
- `rust-toolchain.toml` 固定 1.99.0 工具链，`Cargo.toml` 声明 `edition = 2024` / `rust-version = 1.94`
- 配置加载（默认值 → `config/default.toml` → `RSP_` 环境变量）、tracing 日志初始化、SIGINT/SIGTERM 优雅关闭

验收：

- `cargo build --workspace` 通过
- `cargo run -p rsp-server` 可启动并输出结构化日志
- `cargo clippy --workspace -- -D warnings` 无告警

### 阶段 2：基础协议层（已完成）

交付：

- `ApiResult` / `PageResult` 与序列化行为（空值省略）
- `ErrorCode` 282 条枚举 + `AppError` + `IntoResponse`
- requestId 中间件、访问日志、CORS、统一 panic 捕获
- `/api/health`、`/api/dashboard`

验收：

- 任意错误路径响应包含 `requestId`、稳定错误码与正确 HTTP 状态
- 单元测试覆盖 `AppError` → 状态码映射

### 阶段 3：数据层（已完成）

交付：

- SeaORM 实体与迁移，覆盖 21 张表与全部索引
- 连接池、事务封装、健康检查

验收：

- 空库执行迁移后与 [../architecture/data-model.md](../architecture/data-model.md) 完全一致
- 重复执行迁移幂等

### 阶段 4：平台域（已交付）

交付：仓库 CRUD、代理仓库与绑定、代理预设、网络探测、任务队列。

已完成：

1. 仓库 CRUD 七个端点（列表、配置列表、配置详情、创建、创建配置、更新配置、删除配置），
   代码见 `crates/rsp-platform/src/repository/` 与 `crates/rsp-api/src/routes/repository.rs`，
   集成测试 `crates/rsp-api/tests/repository.rs` 覆盖 10 条成功与错误路径。
2. 代理仓库域十三项能力（列表、创建、更新、删除、上游发现、预设、全量连通性测试、单仓库连通性测试、
   绑定列表/分页列表、创建绑定、更新绑定、删除绑定），
   代码见 `crates/rsp-platform/src/proxy/` 与 `crates/rsp-api/src/routes/proxy.rs`，
   集成测试 `crates/rsp-api/tests/proxy.rs` 覆盖 11 条成功与错误路径。

3. 仪表盘统计与网络环境判定两个端点（`GET /api/dashboard`、`GET /api/system/network-environment`），
   代码见 `crates/rsp-platform/src/dashboard.rs`、`crates/rsp-platform/src/environment/` 与 `crates/rsp-api/src/routes/system.rs`，
   集成测试 `crates/rsp-api/tests/system.rs` 覆盖 7 条成功与错误路径。

4. 任务查询两个端点（`GET /api/jobs`、`GET /api/jobs/{jobId}`）与管理端会话三个端点
   （`GET|POST|DELETE /api/admin/session`）加管理端认证中间件，
   代码见 `crates/rsp-platform/src/job/`、`crates/rsp-platform/src/admin/`、
   `crates/rsp-api/src/routes/job.rs`、`crates/rsp-api/src/routes/admin.rs` 与 `crates/rsp-api/src/auth.rs`，
   集成测试 `crates/rsp-api/tests/job.rs` 覆盖 14 条成功与错误路径。

5. 进程内任务队列执行器与 `POST /api/jobs/rustup-sync`：
   - 队列代码见 `crates/rsp-platform/src/job/runner.rs`（`JobQueue`/`JobTask`/`JobHandler`），
     处理器注册见 `crates/rsp-api/src/job_handlers.rs`，
     配置段 `[job_queue]` 见 `crates/rsp-config/src/model.rs`。
   - 五个后台入口接入队列：仓库离线包导入（`JobType::Import`）、本地扫描三类
     （`LocalImportScan`/`MetadataRebuild`/`StorageReconcile`）、Cargo 仓库导出
     （`CargoExport`）、rustup 仓库导出（`Export`）、rustup 同步（`RustupSync`）。
   - `POST /api/jobs/rustup-sync` 复用 rustup 同步任务服务并返回通用任务记录，
     语义与 Java 版 `JobServiceImpl#createRustupSync` 一致。
   - 测试：`crates/rsp-platform/tests/job_queue.rs` 覆盖 4 条队列行为，
     `crates/rsp-api/tests/job.rs` 新增 3 条端点用例。

6. 代理镜像预设外部文件覆盖：`[proxy.presets] external_path` 指向的 TOML 文件存在时整体替换内置预设，
   不存在时回退 `crates/rsp-platform/src/proxy/preset.rs` 的 11 条内置预设；
   加载与校验见 `ProxyPresetRegistry`（`crates/rsp-platform/src/proxy/preset.rs`），
   启动注入见 `crates/rsp-api/src/proxy_presets.rs`，样例见 `config/proxy-upstream-presets.example.toml`，
   集成测试 `crates/rsp-api/tests/proxy.rs` 新增 4 条用例。

阶段 4 已全部交付。

### 阶段 5：Cargo 域（已交付）

交付：sparse index、发布、下载、yank/unyank、owner、代理索引与制品缓存、导入导出。

已完成：

1. `[cargo.auth]` / `[cargo.import]` / `[cargo.merge]` / `[cargo.governance]` 四个配置段，代码见 `crates/rsp-config/src/model.rs`。
2. Cargo 协议基础层：索引路径解析（`crates/rsp-cargo/src/index.rs`）、SemVer 校验与排序
   （`crates/rsp-cargo/src/version.rs`）、索引行构造（`crates/rsp-cargo/src/line.rs`）、
   registry 编码与对外地址解析（`crates/rsp-cargo/src/registry.rs`）、
   条件请求与 ETag（`crates/rsp-cargo/src/http_cache.rs`）、
   索引快照生成与 5 秒进程内缓存（`crates/rsp-cargo/src/service.rs`）。
3. 两个 Cargo 原生协议端点：`GET /api/cargo/{registry}/config.json` 与
   `GET /api/cargo/{registry}/{*indexPath}`，代码见 `crates/rsp-api/src/routes/cargo.rs`，
   集成测试 `crates/rsp-api/tests/cargo.rs` 覆盖 7 条成功与错误路径。
4. crate 下载与 yank/unyank：`crates/rsp-cargo/src/download.rs` 提供版本查找与文件定位，
   `crates/rsp-api/src/file_response.rs` 提供 ETag/304/Range/416 通用文件响应，
   路由见 `crates/rsp-api/src/routes/cargo.rs`；`crates/rsp-api/tests/cargo.rs` 追加 7 条测试。

5. crate 发布与 owner 管理：`crates/rsp-cargo/src/publish.rs`（二进制长度前缀解析、
   `crates/rsp-cargo/src/manifest.rs` 读包内 Cargo.toml、发布告警、artifact 去重登记）、
   `crates/rsp-cargo/src/owner.rs`，路由见 `crates/rsp-api/src/routes/cargo.rs`。
6. Cargo 用户与 token 认证：`crates/rsp-cargo/src/user.rs` 提供八个管理端点，
   `crates/rsp-api/src/cargo_auth.rs` 中间件校验 `Authorization` 并写 `WWW-Authenticate`，
   `crates/rsp-api/tests/cargo_publish.rs` 覆盖 12 条成功与错误路径。

7. 索引重建：`crates/rsp-cargo/src/rebuild.rs` 扫描 `cargo/{registry}/uploads`、`cargo/hosted/{registry}`、
   `cargo/mirror/{registry}`、`cargo/proxy-cache/{registry}/crates` 与 imports 目录，补登记 artifact 与版本、
   校验并修剪失效版本，再用 staging 目录原子替换 `cargo/index/{registry}`；路由见
   `crates/rsp-api/src/routes/cargo.rs`，集成测试 `crates/rsp-api/tests/cargo_rebuild.rs` 覆盖 5 条路径。

8. 代理索引与代理 crate 下载：`crates/rsp-platform/src/proxy/endpoint.rs`（生效端点与缓存策略）、
   `crates/rsp-platform/src/proxy/cache.rs`（缓存元数据）、`crates/rsp-platform/src/proxy/fetch.rs`
   （回源、条件请求、重试、落盘）与 `crates/rsp-cargo/src/proxy.rs`；路由见
   `crates/rsp-api/src/routes/cargo.rs`，集成测试 `crates/rsp-api/tests/cargo_proxy.rs` 覆盖 4 条路径。

9. 仓库导入导出与导出任务：`crates/rsp-cargo/src/bundle.rs`（v2 离线包打包与导出）、
   `crates/rsp-cargo/src/import.rs`（manifest-first 流式导入与完整性报告）、
   `crates/rsp-cargo/src/export_task.rs`（异步导出任务与集合清单）、
   `crates/rsp-platform/src/artifact.rs`（制品检索与下载）；路由见
   `crates/rsp-api/src/routes/cargo_repository.rs` 与 `crates/rsp-api/src/routes/artifact.rs`。

阶段 5 已全部交付。

### 阶段 6：rustup 域（已完成）

交付：dist/update 镜像、发布版本目录、快照、同步任务、多卷导入导出。

已完成：

1. dist 与 update 代理通道（`crates/rsp-rustup/src/proxy.rs`、`client_manifest.rs`、`registry.rs`），
   含本地提升 manifest 重写、`.sha256` 生成与完整性索引校验。
2. 发布版本目录（`crates/rsp-rustup/src/release_service.rs`）与内置目录兜底、定时同步。
3. 快照管理（`crates/rsp-rustup/src/snapshot_service.rs`）与 channel 指针（`channel_service.rs`）。
4. 同步任务编排与文件下载（`crates/rsp-rustup/src/sync_task.rs` 及其 `sync_task/` 子模块、`snapshot_sync.rs`）。
5. v2 仓库离线包：`crates/rsp-rustup/src/bundle/` 的 `planner.rs`（选材）、`exporter.rs`（单卷与多卷 tar）、
   `importer.rs`（流式解析、blob 摘要校验、事务落库）、`upload.rs`（多卷上传会话与过期清理）。
6. 异步导出任务（`crates/rsp-rustup/src/export_task.rs`），复用 `JobType::Export = 4`。

验收：`crates/rsp-api/tests/` 下 rustup 相关集成测试覆盖 dist/update、发布目录、快照、channel、
同步任务、仓库离线包与导出任务的成功与错误路径。

### 阶段 7：运维能力（已交付）

交付：本地扫描、存储对账、分片上传、导出容量保护、仪表盘统计、OpenAPI 文档。

已完成：

1. 本地扫描、存储对账与分片上传：`crates/rsp-cargo/src/local_scan.rs` 及其 `local_scan/` 子模块、
   `crates/rsp-cargo/src/chunk_upload.rs`，路由见 `crates/rsp-api/src/routes/local_scan.rs`
   与 `crates/rsp-api/src/routes/chunk_upload.rs`。
   rustup 分支由 `crates/rsp-rustup/src/local_scan.rs` 通过
   `crates/rsp-platform/src/local_scan.rs` 的 `RustupScanDelegate` 注入，装配点见
   `crates/rsp-api/src/local_scan_support.rs`，集成测试 `crates/rsp-api/tests/local_scan_rustup.rs`
   覆盖收件箱 rustup 单文件导入、manifest 快照重建与 channel 指针恢复、存储对账三条链路。
2. 导出容量保护：`crates/rsp-infra/src/storage/capacity.rs` 的 `ExportCapacityGuard`
   限制并发导出并校验可用空间，Cargo 与 rustup 导出服务在写文件前申请租约；
   集成测试 `crates/rsp-api/tests/export_capacity.rs` 覆盖空间不足与并发占满两条错误路径。
3. 文件保留清理：`crates/rsp-infra/src/storage/retention.rs` 按集合整组清理过期导出，
   并清理 `imports/`、`rustup/imports/staging/`、`cargo/*/imports/staging/` 的超期文件；
   定时任务见 `crates/rsp-api/src/background.rs` 的 `spawn_export_retention_cleanup`
   与 `spawn_import_staging_cleanup`。

4. OpenAPI 文档与在线调试：`crates/rsp-api/src/openapi/`（`document.rs`、`documented.rs`、`schema.rs`、
   `support.rs`、`routes.rs`）声明 101 条路径与 46 个组件 schema，路径与 axum 路由同源，不再单独维护路径清单，
   暴露 `GET /api/openapi.json` 与 `/swagger-ui*`；集成测试 `crates/rsp-api/tests/openapi.rs` 覆盖
   路径完整性、`$ref` 可解析、标签与服务地址、Swagger UI 首页/静态资源/未命中 404。
   协议说明见 `docs/protocols/openapi.md`。

5. 检索结果缓存：`crates/rsp-platform/src/search.rs` 的 `SearchCache` 提供 7 个命名空间、
   30 秒 TTL、单命名空间 512 条上限；制品检索、Cargo 检索与代理检索、版本列表、
   rustup 快照列表/包文件/矩阵读服务接入，写路径与任务处理器在成功后显式失效。
   失效接线见 `crates/rsp-api/src/search_cache.rs`，集成测试 `crates/rsp-api/tests/search_cache.rs`
   覆盖命中、命名空间隔离与三条自动失效路径。协议说明见 `docs/protocols/api.md` 的
   「检索结果缓存实现约定」。

阶段 7 已全部交付。

### 阶段 8：数据库双后端（已交付）

交付：SQLite 支持、方言迁移脚本、跨平台可用空间探测。

已完成：

1. 后端选择：`rsp_infra::db::connect` 按 `database.url` 的 scheme 分派 PostgreSQL 与 SQLite；
   SQLite 设置 `create_if_missing`、`journal_mode=WAL`、`synchronous=NORMAL`、`foreign_keys=ON`、
   `busy_timeout=acquire_timeout_ms`，`min_connections` 规整为 1。协议见 `docs/architecture/database.md`。
2. 方言迁移脚本：`migrations/sqlite/20260101000000_init_schema.sql`，19 张表与 60 条索引与 PostgreSQL 版一一对应（另加 crate 元数据扩展与 Webhook 订阅两份迁移）；
   执行器按顶层 `;` 拆分语句，`rsp_schema_migrations` 与业务表同库。
3. 消除 PostgreSQL 专属：`rsp_infra::db::placeholder_of` 与 `supports_row_lock` 收敛方言判断；
   仪表盘 SUM 聚合显式 `CAST(... AS BIGINT)`；Cargo 检索计数改用后端占位符；
   4 处 `lock_exclusive()` 在 SQLite 下跳过 `FOR UPDATE`。
4. 跨平台：`crates/rsp-infra/src/storage/capacity.rs` 的 `usable_space` 目前只有 Unix
   （`libc::statvfs`）分支，非 Unix 回退为「不做可用空间校验」（返回 `i64::MAX`）。
   Windows 的 `GetDiskFreeSpaceExW` 分支尚未实现，属待补项。

验收：`crates/rsp-infra/tests/sqlite_migrations.rs` 覆盖建表与幂等；
`crates/rsp-api/tests/sqlite_backend.rs` 覆盖健康检查、仓库 CRUD、仪表盘统计、Cargo 检索与 channel 提升；
PostgreSQL 全量回归保持通过。

### 阶段 9：多平台打包（已完成）

目标：release profile、构建脚本、CI 矩阵、发行包布局。

现状：

1. `Cargo.toml` 的 `[profile.release]` **已配置**：`opt-level=3`、`lto="thin"`、`codegen-units=4`、
   `strip="symbols"`。**故意不设 `panic="abort"`**，因为 `CatchPanicLayer` 依赖 unwind 兜住请求级 panic。
2. 打包脚本 `scripts/package.sh`（bash）与 `scripts/package.ps1`（PowerShell）**已提供**，
   产出 `dist/` 下的发行目录、`tar.gz` / `zip` 与 `SHA256SUMS`。
3. CI `.github/workflows/release.yml` **已提供**，四个作业：`check`（含 PostgreSQL service 与
   `RSP_TEST_REQUIRE_DB=1`）、`build-linux`（4 个目标）、`build-windows`（2 个目标）、`publish`。
4. 发行覆盖 6 个目标三元组：`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、
   `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`x86_64-pc-windows-gnu`、
   `aarch64-pc-windows-gnullvm`。Windows ARM64 **没有** GNU 目标，只能用 `gnullvm`（LLVM 工具链）。
5. 已验证事实：Linux 四个产物的最高 `GLIBC_*` 符号版本为 2.30；Linux 四产物均在本机实跑并通过
   `GET /api/health` 与端到端「发布 → 下载」校验（aarch64 经 `qemu-aarch64`）；两个 Windows 产物的
   导入表只含 Windows 自带系统 DLL（ARM64 已静态化 CRT 与 `libunwind`，不再依赖 `libunwind.dll`）。

剩余工作：补 `--version`/`--print-config` 参数，使产物自检可以按 `--version` 执行；
Windows 产物需在真实 Win10 / Win11 与 Windows ARM64 设备上补一次人工实跑（当前只有 PE 静态论证）。

## 阶段验收通则

每个阶段必须同时满足：

1. `cargo build --workspace` 与 `cargo test --workspace` 通过。
2. `cargo clippy --workspace -- -D warnings` 与 `cargo fmt --check` 通过。
3. 新增或修改的协议已在 `docs/` 同步，`migration/parity.md` 状态列已更新。
4. 该阶段涉及的端点至少有一个集成测试覆盖成功路径与一个错误路径。

## 风险

| 风险 | 影响 | 缓解 |
| --- | --- | --- |
| rustup 同步状态机复杂（10 种状态、6 种动作） | 迁移后行为漂移 | 先写状态迁移表与测试，再实现 |
| 代理缓存 SWR 与容量淘汰 | 缓存一致性 | 已实现 SWR、四步缓存治理与下载并发限流，并有 `crates/rsp-platform/tests/proxy_cleanup.rs` 覆盖 |
| 导入导出格式兼容 | 存量包不可用 | 以 Java 版产物做黄金样本回归 |
| 大文件流式处理 | 内存占用 | 全程流式，禁止 `read_to_end` |