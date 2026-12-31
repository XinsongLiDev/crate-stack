# 系统概览与模块划分

## 本文档回答什么

CrateStack 是什么、边界在哪里、由哪些运行时组件构成，以及 Rust workspace 的 crate 边界、依赖方向与职责划分。

## 定位

企业级 Rust 依赖仓库平台，在离线或受限网络环境中提供：

- 私有 Cargo registry：crate 发布、sparse index、下载、yank、owner 管理
- rustup 工具链镜像：dist / update 双通道，快照化版本管理
- 上游代理缓存：crates.io、rsproxy、tuna 等源的索引与制品缓存
- 仓库导入导出：Cargo 仓库包、rustup 快照包，支持多卷
- 运维能力：任务队列、本地扫描、存储对账、仪表盘、网络环境探测、运行指标（CPU/内存/磁盘/负载 + QPS/错误率/耗时）

## 能力边界

- 只提供 Rust 生态（Cargo + rustup）仓库能力，不承载其他包管理器。
- 大文件不入库：数据库只保存元数据、状态、摘要、路径、任务与审计。
- Cargo 与 rustup 是两条独立协议链路，禁止为了统一展示而混淆服务端协议语义。
- 存储优先本地 NIO 文件系统；对象存储通过 `StorageService` 抽象后续扩展。
- 管理端为 REST + JSON；文件下载直接返回二进制流。

## 运行拓扑

~~~text
cargo / rustup ──▶ HTTP 边缘（axum）──▶ /api/cargo/{registry}/...
                                      ├──▶ /api/rustup/dist|update/...
                                      └──▶ 管理 API
        ┌──────────────┬──────────────┐
     Cargo 域       rustup 域        管理域
        └──────────────┴───────┬──────┘
                               ▼
                 SQLite / PostgreSQL（元数据）+ 本地文件系统（制品）
~~~

后台 Worker 与 API 运行在同一 `cratestack-server` 进程内（`--worker-only` 拆分尚未实现，见 [../operations/deployment.md](../operations/deployment.md)）。多实例部署时各实例共享同一数据库与存储根，通过任务表协作，不依赖进程内共享状态。

代理运行期共享状态由 `AppState` 内的 `ProxyRuntime` 持有并注入（`crates/cratestack-platform/src/proxy/runtime.rs`）：`limiter`（Cargo / rustup 下载限流器，按协议/端点类型/上游根隔离）、`endpoint_plans`（生效端点计划缓存，代理仓库/绑定/仓库配置写操作立即失效）、`active_paths`（正在写入的缓存路径集合）、`revalidation_queue`（SWR 重验证队列）、`flights`（同路径回源 single-flight）、`pending_registrations`（后台 crate 领域登记去重集合）、`presets` / `install_presets`（上游预设注册表）、`probe_cache`（网络探测缓存），以及 `crates/cratestack-platform/src/proxy/http_client.rs` 的共享 `reqwest::Client` 池（按端点超时 / 重定向 / TLS / UA / HTTP 代理等连接选项分组，不含上游根 URL，Cargo 与 rustup 同步、代理请求共用同一连接池与 TLS 会话）。`AppState` 同时持有 chunk upload 共享锁（`ChunkUploadSharedState`）、rustup 多卷上传完成集合（`RustupUploadSharedState`）、rustup 下载信号量（`RustupDownloadLimiter`）与 SHA-256 内存摘要缓存（`Sha256MemoryCache`），经服务构造器的 `with_*` 方法注入；同一进程内的多应用实例各自独立、互不共享。

多实例部署时**每个实例各持一份配额与集合，互不共享**：下载并发上限是单实例上限而非集群上限，缓存清理避让只能看到本实例登记的活跃路径（同一存储根只应有一个清理方）。需要跨实例一致的限流必须放到数据库或外部协调组件。`[proxy.concurrency]`、`[proxy.cache]` 等配置在 `AppState` 构建后不再重读，运行期修改需重启进程；`rustup_download.max_concurrent_downloads` 例外，按配置值缓存信号量实例，运行期改值对新任务立即生效。

## 部署模式

由配置 `deployment.mode` 控制，配置层约束见 [../protocols/config.md](../protocols/config.md#profile-语义)。模式决定五个能力开关的默认值：

| 模式 | 语义 | 开关处理 |
| --- | --- | --- |
| `intranet` | 硬边界：禁直传（Cargo publish 单制品 HTTP 直传）、禁在线 rustup、禁代理抓取、禁网络探测；离线包导入与本地扫描导入不受影响 | `direct_upload_enabled`、`online_rustup_enabled`、`cargo_proxy_fetch_enabled`、`network_probe_enabled` 强制为 false，即使单项配置为 true；`offline_lock` 不被改写（它表达「连探测都不做」，需要时单独显式开启） |
| `internet` | 允许访问上游，代理缓存与在线同步可用 | 全部默认开启 |
| `mixed` | 内外网混合，按开关逐项启用 | 不强制覆盖，逐项配置生效 |
| `auto` | 运行时探测上游可达性后落到上述三种之一 | 探测结果按 `deployment.probe_cache_ttl_ms`（默认 300000 毫秒）缓存，过期后 stale-while-revalidate 重探测；全部可达 → `internet`，全部不可达 → `intranet`，部分可达 → `mixed`；未启用 `network_probe_enabled` 或没有可探测上游时落到 `unknown`（按内网安全策略处理） |

### 内网离线导入

`intranet` 模式关掉的是**出网**能力，不是**本地文件入库**能力。`deployment.direct_upload_enabled` 只约束 Cargo publish 这一条单制品 HTTP 直传路径（`PUT /api/cargo/{registry}/api/v1/crates/new`，失败返回 400 错误码 `40002`）；离线包导入（`/api/repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`）与本地扫描（`/api/local-scans/**`）都不受该开关约束，因此 `intranet` 下仍可完整导入导出。离线导入：把 `.crate` 放进 `{storage.root}/import-inbox/cargo-crates/`、把 rustup 文件放进 `rustup-files/`，调用 `POST /api/local-scans/import-inbox`（或开启 `local_scan.enabled` 定时扫描）即可入库，随后 Cargo 客户端可直接从 `/api/cargo/{registry}/` 稀疏索引解析与下载。实测链路见 [../operations/deployment.md](../operations/deployment.md#内网离线导入与索引验证)。

## 非目标

- 不做通用制品仓库（Maven / npm / PyPI）。
- 不做 Cargo 依赖解析器，依赖信息以客户端上传的索引行为准。
- 不做独立桌面 GUI 客户端；管理界面是仓库内 `web/` 子项目（Vue 3 + Element Plus），构建产物由反向代理与 API 同源托管。

## crate 布局

| crate | 职责 |
| --- | --- |
| `cratestack-common` | 统一响应、错误码、枚举协议、requestId、统一时间源（`cratestack_common::time::now`）、通用类型 |
| `cratestack-config` | 配置结构、加载与校验、命令行覆盖、配置快照渲染、部署模式、默认值 |
| `cratestack-infra` | 数据库（SeaORM）、文件存储、HTTP 客户端、代理抓取、缓存 |
| `cratestack-platform` | 仓库、代理源、绑定关系、任务、仪表盘等平台级领域 |
| `cratestack-cargo` | Cargo 域：索引、发布、下载、yank、owner、导入导出 |
| `cratestack-rustup` | rustup 域：dist/update 镜像、快照、同步任务、导入导出 |
| `cratestack-api` | axum 路由、中间件、提取器、错误映射、OpenAPI |
| `cratestack-server` | 二进制入口：装配配置、日志、数据库、路由、后台任务 |

## 依赖方向

~~~text
cratestack-server → cratestack-api → {cratestack-cargo, cratestack-rustup} → cratestack-platform → cratestack-infra → cratestack-common
cratestack-server → cratestack-config
~~~

约束：

- 依赖方向单一，禁止环依赖；出现环依赖时禁止用 trait 反向注入绕过，应重新划分边界。`cratestack-common` 不依赖任何内部 crate。
- `cratestack-infra` 只依赖 `cratestack-common` 与 `cratestack-config`（后者仅用于读取字段定义，如日志与容量阈值），不得依赖 `cratestack-platform` / `cratestack-cargo` / `cratestack-rustup`。
- `cratestack-cargo` 与 `cratestack-rustup` 互不依赖；共享能力放 `cratestack-platform`。
- 领域 crate 不感知 HTTP；`cratestack-api` 是唯一依赖 `axum` 的 crate（`cratestack-server` 除外，用于启动监听），HTTP 层只做协议转换与鉴权。
- 存储与数据库连接由 `cratestack-infra` 统一提供（`LocalStorage`、`DatabaseConnection`、迁移与实体）；跨域复用的判定规则（唯一键冲突、容量闸门）也下沉到 `cratestack-infra`。每个 crate 必须有明确职责边界，跨域协作走显式接口而非共享可变状态。

## 域模块索引

只列职责，不列端点数量与内部文件名——端点清单见 [../protocols/api.md](../protocols/api.md)，唯一事实来源是路由 handler 上的 `#[utoipa::path]` 声明。

`cratestack-platform` 按业务域分子模块，每个子模块通常是 `model.rs`（DTO、枚举与字段规整）+ `service.rs`（业务编排）：

| 子模块 | 职责 |
| --- | --- |
| `repository` | 本地仓库 CRUD、代理聚合成员校验与配置聚合视图 |
| `proxy` | 代理仓库 CRUD、上游发现、预设、绑定、连通性探测、回源缓存、缓存治理与后台重验证 |
| `dashboard` | 控制台概览统计（制品、版本、仓库、去重存储字节；存储字节按 `[storage].usage_cache_ttl_ms` 缓存） |
| `storage_usage` | 低 IO 模式只做 `statvfs` + 一条聚合 SQL；深度扫描遍历目录给出 `unregisteredBytes` |
| `environment` | 部署模式、网络环境判定与直传/在线能力校验；探测结果进程级缓存并做 single-flight 与 stale-while-revalidate |
| `job` | 任务生命周期状态迁移、列表与详情查询；进程内队列（有界通道 + 固定 worker + 按 `JobType` 注册处理器 + 业务失败退避重试 + 启动恢复）；`task` 子模块提供 `JobTaskHandler` 契约与通用骨架 |
| `admin` | 管理端认证、无状态会话令牌签发、角色与账号管理（协议见 [../protocols/auth.md](../protocols/auth.md)） |
| `artifact` | 制品目录检索与下载准备 |
| `search` | 检索结果缓存 `SearchCache<T>`：7 个类型化实例、各 30 秒 TTL、每实例 512 条，LRU 容量淘汰由 `moka` 承担，TTL 以写入时刻显式判定，失效由 `cratestack-api` 写路径触发 |
| `sha256_cache` | SHA-256 计算与 mtime 缓存 `Sha256MtimeCache`，含并行索引与 30 天过期清理 |
| `webhook` | 供应链事件订阅：事件类型与投递状态、`hmac` crate 的 HMAC-SHA256 签名、订阅缓存、到期投递与退避重试 |
| `local_scan` | 本地扫描跨域委托协议，使 `cratestack-cargo` 驱动收件箱遍历、`cratestack-rustup` 注入 rustup 步骤而互不依赖 |
| `seed` | 启动期播种：按内置预设补齐代理仓库、默认本地仓库与绑定，已存在的配置不覆盖 |

`cratestack-cargo` 与 `cratestack-rustup` 内部按职责分文件；`cratestack-rustup` 的同步任务按 `sync_task/` 子模块拆为查询、控制、主循环与下载。

「Rust 版本」口径（滚动 channel `stable`/`beta`/`nightly`、日期化 channel `stable-2024-01-01`、精确版本 `1.99.0` 与 `1.99.0-nightly`，允许字符集 `[0-9A-Za-z._+-]`，大小写不敏感并统一小写化）**只有一份实现**，在 `crates/cratestack-rustup/src/version.rs`：`normalize_version`、`is_valid_version`、`extract_version` 以及 `is_rolling_channel` / `is_dated_channel` / `is_exact_version` / `ROLLING_CHANNELS`。`path.rs` 的 manifest 身份解析与 `manifest.rs` 的 manifest 正文解析都调用该模块，禁止再各自维护正则或字符集副本。同域辅助也各只有一份：`normalize_hash` 在 `crates/cratestack-rustup/src/digest.rs`，`trim_to_none` 与 `normalize_keyword` 在 `crates/cratestack-rustup/src/path.rs`，发布目录短版本补 `.0` 的 `normalize_short_version` 在 `version.rs`；`release_service`、`snapshot_service`、`snapshot_sync`、`local_scan`、`bundle` 一律导入上述实现，每次调用保留各自的日志文案、错误码与错误处理语义。

`cratestack-api` 的 `routes/` 目录与 `cratestack-platform` 子模块一一对应，路由只做参数提取与响应包装，业务规则一律留在平台域，禁止在 handler 中直接写 SQL 或事务。

### `cratestack-api` 内部结构

- `crates/cratestack-api/src/`：`router.rs` 合并全部领域路由并套通用中间件与鉴权层；`auth.rs` 管理端认证中间件（级别闸门 + 权限集合双条件，结果写入请求扩展）；`permission.rs` 映射表 `required_permission`（匿名路径与 cargo 协议路径返回 `None`）；`cargo_auth.rs` Cargo 发布令牌认证与 `PUBLIC_PATTERNS`；`local_scan_support.rs` 注入 `RustupLocalScanService` 委托；`http_util.rs` 提供 `header_str` 与 `public_base_url` / `inferred_base_url` / `fallback_base_url`（对外地址推导唯一入口，底层调 `cratestack-cargo` 的 `resolve_public_base_url`）；`web_assets.rs` 托管内嵌 Web 管理端（静态资源、强 ETag/304、单页应用回退，资源表由 `build.rs` 在编译期从 `web/dist` 生成）。
- `crates/cratestack-api/src/background.rs`：后台定时任务——分片上传清理、导出保留清理、导入 staging 清理、本地扫描调度、rustup 多卷清理、官方发布目录同步、代理缓存治理、SHA-256 缓存清理、rustup 同步任务统计刷新、Webhook 事件投递、网络环境探测预热、运行指标采样；循环定时器统一通过 `new_ticker` 使用 `MissedTickBehavior::Delay`，上一轮耗时超过周期时不连续补跑。
- `crates/cratestack-api/src/file_response.rs`：二进制响应、ETag/304、Range/206/416；`file_response_with_cache` 是全部下载类端点的唯一出口。
- `crates/cratestack-api/src/openapi/`：OpenAPI 3.1 与 Swagger UI（`GET /api/openapi.json`、`/swagger-ui*`），见 [../protocols/api.md](../protocols/api.md) 的「OpenAPI 文档」一节。组件由各 crate 的 DTO 通过 `#[derive(ToSchema)]` 派生并在 `schema/mod.rs` 用 `register::<T>()` 注册；`cratestack-platform` / `cratestack-cargo` / `cratestack-rustup` 的 `utoipa` 为可选依赖，DTO 以 `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]` 声明，`cratestack-api` 依赖时启用各自 `openapi` feature（见 `docs/decisions/0008-task-openapi-and-test-scope.md`）；路径清单与 axum 路由同源，组件契约漂移由 `crates/cratestack-api/tests/openapi.rs` 的 `$ref` 可解析性与可达性断言兜底。

## 目录约定

~~~text
cratestack/
  crates/{cratestack-common,cratestack-config,cratestack-infra,cratestack-platform,cratestack-cargo,cratestack-rustup,cratestack-api}/
  apps/cratestack-server/    # 二进制
  migrations/                # 迁移脚本，YYYYMMDDHHMMSS_name.sql
    sqlite/                  # SQLite 方言迁移，版本号与上级一一对应
  docs/                      # 唯一事实来源
~~~

## 验证要求

- 修改 `cratestack-common` 后必须运行 `cargo test --workspace`。
- 新增 crate 必须在本文档与本 crate 的 `README.md` 中登记职责。
- 性质测试统一放在各 crate 的 `tests/properties.rs`，**不引入 proptest / quickcheck**：离线环境无法新增依赖，改为穷举小定义域（分页参数、crate 名、版本号、归档格式、路径规整的候选集）逐个断言不变量，确定性执行且比随机采样覆盖更全。用 `cargo test -p cratestack-common -p cratestack-cargo -p cratestack-rustup --test properties` 运行。
- 基准（benchmark）只在本地跑，**不进入 CI**：`crates/cratestack-cargo/benches/hot_paths.rs` 与 `crates/cratestack-rustup/benches/hot_paths.rs` 覆盖索引路径推导、版本约束匹配、`Cargo.toml` 解析、多卷规划、rustup 路径规整与 manifest 身份解析等逐请求热路径，用 `cargo bench -p cratestack-cargo` / `cargo bench -p cratestack-rustup` 运行。**不引入 criterion**（会拉 plotters 与 rayon），基准主体直接用 `std::time::Instant` 计时、`std::hint::black_box` 防优化，零新增依赖；每个基准先跑迭代数 1/10 的预热再正式计时，输出 `ns/op` 与 `ops/s`；绝对值不可跨机器比较，只对比同一台机器改动前后的数值；CI 不跑基准（没有历史基线时无法断言回归）。
