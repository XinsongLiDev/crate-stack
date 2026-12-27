# ADR 0008：任务编排、OpenAPI 组件与测试基建的取舍

本文档回答什么：为什么本地扫描与分片上传**不**迁到 `JobTaskHandler` 骨架、为什么 OpenAPI 组件统一改为 `#[derive(ToSchema)]` 派生（以及此前为何手写、为何领域层曾例外手写后又撤销）、为什么基准只在本地跑而不进 CI、为什么保留若干进程级单例，以及为什么依赖里仍有重复版本。

- 状态：已接受
- 日期：2026-12-12

## 背景

对全仓做了一轮结构与质量整改，主要成果：

- 收敛错误响应，禁止把驱动与文件系统细节回吐客户端。
- 进程级 `OnceLock` 单例收编：代理限流器、活跃路径、重验证队列、上游预设注册表统一到 `crates/cratestack-platform/src/proxy/runtime.rs`；网络探测缓存改为可注入的 `ProbeCache`。
- 抽出任务骨架 `crates/cratestack-platform/src/job/task.rs`（`JobTaskHandler` + 自由函数），Cargo 散装 crate 导入、仓库包打包、Cargo 仓库导出、rustup 导出四个任务服务改为实现该契约。
- 拆分 11 个超过 1200 行的文件（含 `cratestack-config` 的 `model`/`loader`、`cratestack-cargo` 的 `import`/`bundle`/`chunk_upload`/`local_scan`、`cratestack-rustup` 的 `bundle` 三个子模块、`cratestack-api` 的 `routes/cargo` 与 `openapi/schema`）。
- 前端按域拆分 `web/src/api/types.ts`，两个导入导出页抽 composable（1437 → 565 行、1148 → 484 行）。
- 修正 OpenAPI 组件引用，使全部组件都能从 `paths` 沿 `$ref` 到达，并新增可达性测试。
- 新增性质测试（`crates/*/tests/properties.rs` 共 32 个用例）。

整改过程中出现若干「看起来该做、实际不该做」的项，反复评估会浪费后续迭代时间，因此记录结论。

## 决策

### 1. 本地扫描与分片上传不迁到 `JobTaskHandler`

`crates/cratestack-cargo/src/local_scan/runner.rs` 与 `crates/cratestack-cargo/src/chunk_upload/mod.rs` 的任务生命周期与骨架语义不同：

- 本地扫描只接受 `Pending` 且 `JobType` 属于扫描三类的任务，进度起点是 1（不是骨架的 5），成功与否取决于扫描结果里 `failed > 0` 而非是否返回 `Err`，失败文案固定为「存在失败条目，请查看任务结果明细」。
- 分片上传的任务由**上传会话**驱动：任务 `request_json` 只有 `uploadId`，完成判定要读会话清单，`dispatch` 与 `remove_completing` 还有额外副作用。

强行统一需要给骨架加「是否允许启动」「成功判定」「额外副作用」三类钩子，骨架会变成参数化的分支集合，可读性反而下降。**结论**：这两个任务保持手写生命周期，骨架只承载纯 `job` 驱动的任务。

### 2. OpenAPI 组件改为 `#[derive(ToSchema)]` 派生（2026-12-12 修订）

**原决策**：手写 schema，理由是「视图 DTO 超过 200 个、大量是内部中间结构，手写让对外契约独立成层，
DTO 重构不会静默改变文档」。

**修订理由**：手写清单在实践中是纯负担——每加一个字段要在两处改，漏改只能等
`openapi_references_are_resolvable` 或人工比对文档才发现；58 个 schema 的字段名、可选性、
必填列表全靠人工与 `serde` 属性保持一致，已经出现过漂移。DTO 的 `#[serde(rename_all = "camelCase")]`
本身就是对外契约声明，再抄一份不产生额外约束，只产生额外维护成本。

**上一版决策（下方 2026-12-15 修订已收窄其适用范围）**：被文档引用的 DTO 一律 `#[derive(ToSchema)]`，`crates/cratestack-api/src/openapi/schema/mod.rs`
只用 `register::<T>()`（内部 `schema_from::<T>()`）注册，嵌套类型由 `T::schemas()` 递归收集。当时组件数 87
（64 个对外视图 + 23 个被引用的嵌套结构）。「独立成层」的诉求改由测试承担：
`openapi_schemas_are_reachable_from_paths` 保证注册的组件都被引用，
`openapi_document_exposes_all_paths` 固定路径数与组件数，任何契约变更都会显式失败。

**代价**：DTO 加字段即等于改文档，需要靠 code review 判断该字段是否该对外暴露；
不需要对外暴露的中间结构**不加**派生即可，这一点与原决策的效果一致。

**2026-12-15 修订（领域层不再派生）**：上一版把派生用到了 `cratestack-platform`，使领域 crate 反向依赖
Web 框架生态的 `utoipa`，违反依赖方向（`cratestack-api → cratestack-platform`，领域层不应知道 HTTP 契约）。
当时决策：

- `crates/cratestack-platform` **不依赖 `utoipa`**，其 21 个领域视图（`JobView`、`RepositoryView`、
  `ProxyRepositoryView`、`ProxyBindingView`、`AdminSessionView`、`ArtifactView`、`DashboardView`、
  `NetworkEnvironmentView`、`StorageUsageView`、`WebhookEndpointView` 等）的 schema 由
  `crates/cratestack-api/src/openapi/schema/platform.rs` 手写构造器描述，在 `components()` 里用
  `builder.schema(名称, 构造器)` 注册。
- `cratestack-common`、`cratestack-infra`、`cratestack-cargo`、`cratestack-rustup`、`crates/cratestack-api` 的视图继续 `#[derive(ToSchema)]`，
  仍用 `register::<T>()` 注册。这些 crate 都在 `cratestack-api` 之下（或是它自身），
  `utoipa` 依赖不构成反向依赖。
- 组件总数与名称不变（当时 87 个），改造前后对 `/api-docs/openapi.json` 做过逐字段比对：
  21 个手写组件与派生结果完全一致。漂移风险由同一组集成测试兜底
  （`openapi_references_are_resolvable`、`openapi_schemas_are_reachable_from_paths`）以及
  「手写 schema 必须与同名结构体的 `serde` 输出对齐」的代码评审约定承担。

**2026-12-20 修订（撤销领域层例外）**：手写 `platform.rs` 继续维护 738 行、21 个视图与
路由请求体，字段漂移和双份维护的成本已经超过依赖方向上的顾虑。现决策：

- `cratestack-platform` 增加 `utoipa` 依赖并撤销上述例外：21 个领域视图与 Admin/Webhook/仓库/代理的
  请求 DTO 全部 `#[derive(ToSchema)]`，`crates/cratestack-api/src/openapi/schema/platform.rs` 删除。
  `utoipa` 只提供派生宏与 schema 数据类型，不引入 Web 框架依赖。
- 各域路由的请求体构造从手写 `obj()` 改为 `json_body(reference("DTO 名称"), required)`；
  Cargo/rustup 的请求 DTO 同步派生 `ToSchema` 并注册。仅无对应 Rust 结构的健康检查响应
  （`routes/system.rs`）保留内联手写 schema。
- 组件总数由 91 个变为 122 个（新增 31 个请求 DTO 相关组件；`CargoRepositoryExportSelection`
  等内部中间结构仍不派生也不注册）。`crates/cratestack-api/tests/openapi.rs` 与
  `docs/protocols/api.md` 的计数同步更新（另含此前已加入的 `POST /api/rustup/sync-tasks/{task_id}/supplement`，
  路径 128、操作 158）。
- 正：领域层不承载 HTTP 路由的定位不变，但 schema 的字段名、可选性、`required` 与 `serde` 由同一份
  结构定义保证；新增请求 DTO 只需派生与注册两行。
- 负：`cratestack-platform` 的依赖树增加 `utoipa`（仅宏与 schema 数据模型）。

**2026-12-27 修订（schema 派生按 feature 隔离）**：领域 crate 默认不再编译 `utoipa`，OpenAPI 派生由显式 feature 开启：

- `cratestack-platform`、`cratestack-cargo`、`cratestack-rustup` 的 `utoipa` 改为可选依赖，默认 feature 不启用；
  三个 crate 各自声明 `openapi = ["dep:utoipa"]`。
- 所有对外 DTO 使用 `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`，源文件不再写
  `use utoipa::ToSchema;`。
- `cratestack-api` 对三个域 crate 的依赖启用 `features = ["openapi"]`；只有构建 API 及其依赖图时
  才派生和注册 schema 组件，域 crate 独立构建、单元测试和基准不解析 `utoipa`。
- 正：默认构建隔离接口文档生态依赖，契约仍由同一结构定义保证；`crates/cratestack-api/tests/openapi.rs`
  全部通过。
- 负：构建 `cratestack-api` 时领域 crate 仍会启用 `utoipa`；新增 DTO 需写 `cfg_attr` 而不是裸 `derive`。

### 3. 基准只在本地跑，不设 CI 门禁

**原决策（保留）**：不引入 `criterion`，不把基准放进 CI。没有历史基线时基准无法断言回归，写出的基准只会变成没人看的代码、并且拖慢质量门。

**2026-12-12 补充**：基准本身要有，只是不进门禁。`crates/cratestack-cargo/benches/hot_paths.rs` 与 `crates/cratestack-rustup/benches/hot_paths.rs` 用 `std::time::Instant` 计时、`std::hint::black_box` 防优化，零新增依赖（`criterion` 默认拉 plotters + rayon，对「同机前后对比」这个唯一用途是纯负担）。两个 crate 的 `Cargo.toml` 各声明一个 `[[bench]]` 目标（`name = "hot_paths"`、`harness = false`），因为基准自己实现 `main`。

覆盖范围是逐请求热路径：sparse index 路径推导与反解、`semver` 约束匹配、`Cargo.toml` 解析、多卷规划、rustup 代理路径规整与 manifest 身份解析。输出 `ns/op` 与 `ops/s`，**绝对值不可跨机器比较**。

性质测试仍用**穷举小定义域**实现（不引入 `proptest`），确定性执行且覆盖更全。

### 4. 进程级状态边界（2026-12-27 修订）

**原决策（保留）**：早期以下可变状态使用 `OnceLock` 作为进程级单例，理由是领域层拿不到 `AppState`、单进程内共享一份即可。

**2026-12-27 修订**：为避免同一进程内的多应用实例（集成测试各自数据库 schema）互相污染，并把共享状态边界收敛到应用入口，已改为由 `AppState` 或服务状态对象持有，通过构造器 `with_*` 注入；领域服务单独构造时默认创建私有实例。仍在进程内、多实例之间不共享；跨实例一致的限流仍需数据库或外部协调组件。

| 状态 | 当前归属 | 说明 |
| --- | --- | --- |
| `Sha256MemoryCache`（原 `GLOBAL_MEMORY`） | `AppState::sha256_memory` / `Sha256MtimeCache::with_memory_cache` | 同一应用实例内共享内存摘要缓存；不同应用实例隔离 |
| `DUMMY`（`crates/cratestack-platform/src/admin/user.rs`） | `LazyLock<String>` 进程常量 | 时序攻击防护用的固定 dummy 哈希，仍全进程一致 |
| `ChunkUploadSharedState`（原 `COMPLETING` 与 `MANIFEST_LOCK`） | `AppState::chunk_upload_state` / `ChunkUploadService::with_shared_state` | 保护同一上传会话的并发提交与 `manifest.json` 读改写 |
| `RustupUploadSharedState`（原 `COMPLETING`） | `AppState::rustup_upload_state` / `RustupMultiVolumeUploadService::with_shared_state` | rustup 多卷上传完成集合 |
| `RustupDownloadLimiter`（原 `DOWNLOAD_SEMAPHORES`） | `AppState::rustup_download_limiter` / `RustupSyncTaskService::with_download_limiter` | 按 `rustup_download.max_concurrent_downloads` 的值缓存信号量；同一并发上限在应用实例内共享一份配额，配置改值后新上限立即对新任务生效（旧上限的在途任务做完为止） |
| `ProxyRuntime`（原 `limiter` / `active_paths` / `revalidation_queue` / `presets`） | `AppState::proxy_runtime` | 领域服务通过注入共享同一实例；另包含 `probe_cache` 与共享 HTTP 客户端池 |
| `LEASE_OWNER`（`crates/cratestack-platform/src/job/lifecycle.rs`） | `LazyLock<String>` 进程常量 | 进程租约身份，测试用 `with_lease_owner` 隔离 |
| 各文件的 `REGEX` | `LazyLock` / `OnceLock` 常量 | 编译期常量正则的惰性缓存，无状态 |

### 5. 依赖重复的处置边界

`sha2` 与 `hmac` 已统一到 0.11 / 0.13 世代；`zip` 已从 2.6.1 升到 9.8.1，与 `utoipa-swagger-ui` 的 build-dependency 同世代，且 `crates/cratestack-cargo/Cargo.toml` 只启用 `deflate-flate2`（复用工作区已有的 `flate2` 与 `miniz_oxide` 后端），不再把 `zopfli` 拉进运行时依赖树。

其余重复无法通过改本项目依赖消除：

| crate | 版本 | 来源 |
| --- | --- | --- |
| `base64` | 0.22.1 / 0.23.1 | `reqwest`/`sqlx-core` 与 `hyper-util`/`utoipa-swagger-ui` 各自锁定 |
| `syn` | 2.0 / 3.0 | 派生宏生态过渡期 |
| `rand`/`rand_core`/`getrandom` | 0.9/0.10、0.2/0.3/0.4 | 上游传递依赖 |
| `hashbrown`/`heck`/`zeroize` | 各两个版本 | 上游传递依赖 |

**结论**：只在「本项目直接声明且升级成本可控」时统一世代；上游锁定的一律不碰。

## 后果

- 正：后续迭代不必重新论证上述五项，避免反复试错；骨架保持单一职责，不为个别任务开分支。
- 正：OpenAPI 组件全部由 DTO 派生（含 platform / 请求 DTO），新增字段只改一处，契约变更会由集成测试显式暴露。
- 正：进程级单例的保留理由有据可查，新人不会误把它们当作待清理的技术债。
- 负：本地扫描与分片上传的生命周期仍与骨架并行存在两套写法，改动进度语义时需同时看两处。
- 负：`utoipa` 仅在启用 `openapi` feature 的构建中存在（2026-12-27 起）；打开该 feature 时领域 crate 仍会编译 `utoipa` 派生，领域层模型因此保留 schema 相关代码。

## 参考

- `crates/cratestack-platform/src/job/task.rs`
- `crates/cratestack-platform/src/proxy/runtime.rs`
- `crates/cratestack-api/tests/openapi.rs`
- [../protocols/api.md](../protocols/api.md)
- [overview.md](../architecture/overview.md)
