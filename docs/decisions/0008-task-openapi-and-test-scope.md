# ADR 0008：任务编排、OpenAPI 组件与测试基建的取舍

本文档回答什么：为什么本地扫描与分片上传**不**迁到 `JobTaskHandler` 骨架、为什么**不**引入 `#[derive(ToSchema)]`、为什么**不**设 benchmark、为什么保留若干进程级单例，以及为什么依赖里仍有重复版本。

- 状态：已接受
- 日期：2026-12-12

## 背景

对全仓做了一轮结构与质量整改，主要成果：

- 收敛错误响应，禁止把驱动与文件系统细节回吐客户端。
- 进程级 `OnceLock` 单例收编：代理限流器、活跃路径、重验证队列、上游预设注册表统一到 `crates/rsp-platform/src/proxy/runtime.rs`；网络探测缓存改为可注入的 `ProbeCache`。
- 抽出任务骨架 `crates/rsp-platform/src/job/task.rs`（`JobTaskHandler` + 自由函数），Cargo 散装 crate 导入、仓库包打包、Cargo 仓库导出、rustup 导出四个任务服务改为实现该契约。
- 拆分 11 个超过 1200 行的文件（含 `rsp-config` 的 `model`/`loader`、`rsp-cargo` 的 `import`/`bundle`/`chunk_upload`/`local_scan`、`rsp-rustup` 的 `bundle` 三个子模块、`rsp-api` 的 `routes/cargo` 与 `openapi/schema`）。
- 前端按域拆分 `web/src/api/types.ts`，两个导入导出页抽 composable（1437 → 565 行、1148 → 484 行）。
- 修正 OpenAPI 组件引用，使 58 个组件全部可从 `paths` 沿 `$ref` 到达，并新增可达性测试。
- 新增性质测试（`crates/*/tests/properties.rs` 共 32 个用例）。

整改过程中出现若干「看起来该做、实际不该做」的项，反复评估会浪费后续迭代时间，因此记录结论。

## 决策

### 1. 本地扫描与分片上传不迁到 `JobTaskHandler`

`crates/rsp-cargo/src/local_scan/runner.rs` 与 `crates/rsp-cargo/src/chunk_upload/mod.rs` 的任务生命周期与骨架语义不同：

- 本地扫描只接受 `Pending` 且 `JobType` 属于扫描三类的任务，进度起点是 1（不是骨架的 5），成功与否取决于扫描结果里 `failed > 0` 而非是否返回 `Err`，失败文案固定为「存在失败条目，请查看任务结果明细」。
- 分片上传的任务由**上传会话**驱动：任务 `request_json` 只有 `uploadId`，完成判定要读会话清单，`dispatch` 与 `remove_completing` 还有额外副作用。

强行统一需要给骨架加「是否允许启动」「成功判定」「额外副作用」三类钩子，骨架会变成参数化的分支集合，可读性反而下降。**结论**：这两个任务保持手写生命周期，骨架只承载纯 `job` 驱动的任务。

### 2. 不引入 `#[derive(ToSchema)]`

见 [../protocols/api.md](../protocols/api.md) 的「OpenAPI 文档」一节：视图 DTO 超过 200 个，大量是内部中间结构；手写 schema 让对外契约独立成层，DTO 重构不会静默改变文档。**替代方案**是可达性测试 `crates/rsp-api/tests/openapi.rs` 的 `openapi_schemas_are_reachable_from_paths`，它保证「注册了就一定被引用」，同时不把契约绑到 DTO 派生上。

### 3. 不设 benchmark 目标

仓库未依赖 `criterion`，CI 也没有性能基线比对，写出的基准无法断言回归，只会变成没人看的代码。需要衡量时用 `std::time::Instant` 在本地临时测量，结果作为排查依据而非门禁。性质测试改用**穷举小定义域**实现（离线环境无法新增 `proptest` 依赖），确定性执行且覆盖更全。

### 4. 保留的进程级单例

以下 `OnceLock` 是**正确语义**，不改造为 `AppState` 字段：

| 位置 | 保留理由 |
| --- | --- |
| `crates/rsp-platform/src/sha256_cache.rs` 的 `GLOBAL_MEMORY` | 缓存只用于加速，多实例共享同一份内存副本才能提高命中率；实例隔离会退化 |
| `crates/rsp-platform/src/admin/user.rs` 的 `DUMMY` | 时序攻击防护用的固定 dummy 哈希，必须全进程一致 |
| `crates/rsp-cargo/src/chunk_upload/mod.rs` 的 `COMPLETING` | 防同一上传会话并发提交，跨实例共享才有意义 |
| `crates/rsp-rustup/src/bundle/upload/mod.rs` 的 `COMPLETING` | 同上 |
| `crates/rsp-rustup/src/sync_task.rs` 的 `DOWNLOAD_SEMAPHORE` | 全局限流，进程内只应有一份配额 |
| `crates/rsp-cargo/src/chunk_upload/storage.rs` 的 `MANIFEST_LOCK` | 保护同一份 `manifest.json` 的读改写，临界区是微秒级 |
| 各文件的 `REGEX` | 编译期常量正则的惰性缓存，无状态 |

### 5. 依赖重复的处置边界

`sha2` 与 `hmac` 已统一到 0.11 / 0.13 世代。其余重复无法通过改本项目依赖消除：

| crate | 版本 | 来源 |
| --- | --- | --- |
| `zip` | 2.6.1 / 9.8.1 | 后者是 `utoipa-swagger-ui` 的 build-dependency |
| `base64` | 0.22.1 / 0.23.1 | `reqwest`/`sqlx-core` 与 `hyper-util`/`utoipa-swagger-ui` 各自锁定 |
| `syn` | 2.0 / 3.0 | 派生宏生态过渡期 |
| `rand`/`rand_core`/`getrandom` | 0.9/0.10、0.2/0.3/0.4 | 上游传递依赖 |
| `hashbrown`/`heck`/`zeroize` | 各两个版本 | 上游传递依赖 |

**结论**：只在「本项目直接声明且升级成本可控」时统一世代；上游锁定的一律不碰。

## 后果

- 正：后续迭代不必重新论证上述五项，避免反复试错；骨架保持单一职责，不为个别任务开分支。
- 正：进程级单例的保留理由有据可查，新人不会误把它们当作待清理的技术债。
- 负：本地扫描与分片上传的生命周期仍与骨架并行存在两套写法，改动进度语义时需同时看两处。

## 参考

- `crates/rsp-platform/src/job/task.rs`
- `crates/rsp-platform/src/proxy/runtime.rs`
- `crates/rsp-api/tests/openapi.rs`
- [../protocols/api.md](../protocols/api.md)
- [overview.md](../architecture/overview.md)
