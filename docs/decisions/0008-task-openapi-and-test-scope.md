# ADR 0008：任务编排、OpenAPI 组件与测试基建的取舍

本文档回答什么：为什么本地扫描与分片上传不迁到 `JobTaskHandler`、为什么 OpenAPI 组件统一用 `#[derive(ToSchema)]` 派生、为什么基准只在本地跑而不进 CI、为什么保留若干进程级单例，以及为什么依赖里仍有重复版本。

- 状态：已接受 | 日期：2026-12-12

## 1. 本地扫描与分片上传不迁到 `JobTaskHandler`

- 本地扫描（`crates/cratestack-cargo/src/local_scan/runner.rs`）只接受 `Pending` 且 `JobType` 属于扫描三类的任务，进度起点为 1（骨架为 5），成功与否取决于结果 `failed > 0` 而非返回 `Err`，失败文案固定为「存在失败条目，请查看任务结果明细」；分片上传（`crates/cratestack-cargo/src/chunk_upload/mod.rs`）由**上传会话**驱动，任务 `request_json` 只有 `uploadId`，完成判定要读会话清单，`dispatch` 与 `remove_completing` 有额外副作用。
- 强行统一需给骨架加「是否允许启动」「成功判定」「额外副作用」三类钩子，骨架会退化为分支集合。**结论**：两者保持手写生命周期，骨架（`crates/cratestack-platform/src/job/task.rs`）只承载纯 `job` 驱动的任务。

## 2. OpenAPI 组件由 DTO 派生并按 feature 隔离

- 对外 DTO 使用 `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`，不再手写 schema 或 `use utoipa::ToSchema;`；`cratestack-platform`、`cratestack-cargo`、`cratestack-rustup` 的 `utoipa` 为可选依赖，默认不启用，各自声明 `openapi = ["dep:utoipa"]`；`cratestack-api` 对三者启用 `features = ["openapi"]`，由 `openapi/schema/mod.rs` 的 `components()` 以 `register::<T>()` 注册。
- 各域请求体改用 `json_body(reference("DTO 名称"), required)`；无对应 Rust 结构的健康检查响应（`routes/system.rs`）保留内联手写 schema；`CargoRepositoryExportSelection` 等内部中间结构不派生不注册。领域层不依赖 axum，schema 字段名、可选性与 `required` 由同一结构定义保证。
- `crates/cratestack-api/tests/openapi.rs` 的 `openapi_references_are_resolvable`、`openapi_schemas_are_reachable_from_paths`、`openapi_document_exposes_all_paths` 固定可解析性、可达性与路径/操作/schema 计数。代价：启用 `openapi` 构建 API 时领域 crate 仍编译 `utoipa`，新增 DTO 需写 `cfg_attr`。

## 3. 基准只在本地跑，不设 CI 门禁

- 不引入 `criterion`、不放进 CI：无历史基线时基准无法断言回归。`crates/cratestack-cargo/benches/hot_paths.rs` 与 `crates/cratestack-rustup/benches/hot_paths.rs` 用 `std::time::Instant` + `std::hint::black_box`，零新增依赖（`criterion` 会拉入 plotters 与 rayon）；两 crate 的 `Cargo.toml` 各声明 `[[bench]]`（`name = "hot_paths"`、`harness = false`）。
- 覆盖逐请求热路径：sparse index 路径推导与反解、`semver` 约束匹配、`Cargo.toml` 解析、多卷规划、rustup 代理路径规整与 manifest 身份解析；输出 `ns/op` 与 `ops/s`，**绝对值不可跨机器比较**。性质测试用穷举小定义域实现，不引入 `proptest`。

## 4. 进程级状态边界（2026-12-27 修订）

为避免同一进程内多应用实例（集成测试各自数据库 schema）互相污染，原 `OnceLock` 单例改为由 `AppState` 或服务状态对象持有、经构造器 `with_*` 注入；领域服务单独构造时默认创建私有实例。状态仍在进程内、多实例间不共享，跨实例一致的限流仍需数据库或外部协调组件。

| 状态 | 当前归属 | 说明 |
| --- | --- | --- |
| `Sha256MemoryCache`（原 `GLOBAL_MEMORY`） | `AppState::sha256_memory` / `Sha256MtimeCache::with_memory_cache` | 同一应用实例内共享内存摘要缓存，不同实例隔离 |
| `DUMMY`（`crates/cratestack-platform/src/admin/user.rs`）、`LEASE_OWNER`（`crates/cratestack-platform/src/job/lifecycle.rs`） | `LazyLock<String>` 进程常量 | 时序攻击防护的固定 dummy 哈希；进程租约身份（测试用 `with_lease_owner` 隔离） |
| `ChunkUploadSharedState`（原 `COMPLETING` 与 `MANIFEST_LOCK`） | `AppState::chunk_upload_state` / `ChunkUploadService::with_shared_state` | 保护同一上传会话的并发提交与 `manifest.json` 读改写 |
| `RustupUploadSharedState`（原 `COMPLETING`） | `AppState::rustup_upload_state` / `RustupMultiVolumeUploadService::with_shared_state` | rustup 多卷上传完成集合 |
| `RustupDownloadLimiter`（原 `DOWNLOAD_SEMAPHORES`） | `AppState::rustup_download_limiter` / `RustupSyncTaskService::with_download_limiter` | 按 `rustup_download.max_concurrent_downloads` 缓存信号量；同一并发上限在应用实例内共享一份配额，配置改值后新上限立即对新任务生效（旧上限的在途任务做完为止） |
| `ProxyRuntime`（原 `limiter` / `active_paths` / `revalidation_queue` / `presets`） | `AppState::proxy_runtime` | 含限流器、活跃路径、重验证队列、上游预设、`probe_cache` 与共享 HTTP 客户端池；领域服务经注入共享同一实例 |

## 5. 依赖重复的处置边界

`sha2` 与 `hmac` 已统一到 0.11 / 0.13 世代；`zip` 已从 2.6.1 升到 9.8.1（与 `utoipa-swagger-ui` 的 build-dependency 同世代），`crates/cratestack-cargo/Cargo.toml` 只启用 `deflate-flate2`（复用工作区已有的 `flate2` 与 `miniz_oxide` 后端），不把 `zopfli` 拉进运行时依赖树。其余重复为上游锁定：`base64` 0.22.1/0.23.1（`reqwest`/`sqlx-core` 与 `hyper-util`/`utoipa-swagger-ui`）、`syn` 2.0/3.0、`rand`/`rand_core`/`getrandom` 0.9/0.10 与 0.2/0.3/0.4、`hashbrown`/`heck`/`zeroize` 各两个版本。**结论**：只在「本项目直接声明且升级成本可控」时统一世代，上游锁定的一律不碰。

## 后果与参考

- 正：上述五项不必反复论证；骨架保持单一职责；OpenAPI 组件全部由 DTO 派生（含 platform 与请求 DTO），新增字段只改一处，契约变更由集成测试显式暴露；进程级单例的保留理由有据可查。
- 负：本地扫描与分片上传仍是与骨架并行的第二套生命周期写法，改进度语义需同时看两处；`utoipa` 仅在启用 `openapi` feature 的构建中存在。
- 参考：`crates/cratestack-platform/src/job/task.rs`、`crates/cratestack-platform/src/proxy/runtime.rs`、`crates/cratestack-api/tests/openapi.rs`、[../protocols/api.md](../protocols/api.md)、[../architecture/overview.md](../architecture/overview.md)。
