# 模块划分

## 本文档回答什么

Rust workspace 的 crate 边界、依赖方向与职责划分。

## 设计原则

- 依赖方向单一，禁止环依赖。
- 领域 crate 不感知 HTTP；HTTP 层只做协议转换与鉴权。
- 存储与数据库访问下沉到 `rsp-infra`，领域 crate 依赖抽象 trait。
- 每个 crate 必须有明确的职责边界，跨域协作走显式接口而非共享可变状态。

## crate 布局

| crate | 职责 |
| --- | --- |
| `rsp-common` | 统一响应、错误码、枚举协议、requestId、通用类型 |
| `rsp-config` | 配置结构、加载与校验、命令行覆盖、配置快照渲染、部署模式、默认值 |
| `rsp-infra` | 数据库（SeaORM）、文件存储、HTTP 客户端、代理抓取、缓存 |
| `rsp-platform` | 仓库、代理源、绑定关系、任务、仪表盘等平台级领域 |
| `rsp-cargo` | Cargo 域：索引、发布、下载、yank、owner、导入导出 |
| `rsp-rustup` | rustup 域：dist/update 镜像、快照、同步任务、导入导出 |
| `rsp-api` | axum 路由、中间件、提取器、错误映射、OpenAPI |
| `rsp-server` | 二进制入口：装配配置、日志、数据库、路由、后台任务 |

## 依赖方向

~~~text
rsp-server
  ├── rsp-api
  │     ├── rsp-cargo
  │     │     └── rsp-platform
  │     │           └── rsp-infra
  │     │                 └── rsp-common
  │     └── rsp-rustup
  │           └── rsp-platform
  └── rsp-config
~~~

约束：

- `rsp-common` 不依赖任何内部 crate。
- `rsp-infra` 只依赖 `rsp-common`；不得依赖 `rsp-platform` / `rsp-cargo` / `rsp-rustup`。
- `rsp-cargo` 与 `rsp-rustup` 互不依赖；共享能力放 `rsp-platform`。
- `rsp-api` 是唯一依赖 `axum` 的 crate（`rsp-server` 除外，用于启动监听）。

## 平台域模块现状

`rsp-platform` 按业务域分子模块，每个子模块包含 `model.rs`（DTO、枚举与字段规整）与 `service.rs`（业务编排）：

| 子模块 | 职责 | 状态 |
| --- | --- | --- |
| `repository` | 本地仓库 CRUD、代理聚合成员校验与配置聚合视图 | 已实现七个端点 |
| `proxy` | 代理仓库 CRUD、上游发现、预设、绑定、连通性探测；`endpoint.rs` 解析生效端点与缓存策略，`cache.rs` 维护 `proxy_cache_entry` 元数据，`fetch.rs` 负责回源、条件请求、重试与落盘；`concurrency.rs` 提供代理级与通道级下载并发限流及活跃缓存路径集合；`cleanup.rs` 实现过期、容量淘汰、孤儿文件与临时文件四步治理；`preset.rs` 提供编译期内置预设与外部 TOML 预设注册表，`revalidation.rs` 提供后台重新验证的有界执行器（`swr_max_concurrency` + `swr_queue_capacity`，队列满保留旧内容） | 已实现十三个端点、回源缓存层与缓存治理 |
| `dashboard` | 控制台概览统计（制品、版本、仓库、去重存储字节） | 已实现一个端点 |
| `storage_usage` | 本地存储占用统计，两种模式：`snapshot_fast()`（缺省、低 IO）只做一次 `statvfs` 取文件系统总容量/已用/可用，再用一条聚合 SQL 取各一级目录的登记字节，全程不遍历磁盘；`snapshot()`（`scan=true`）递归遍历 `storage.root` 下的 cargo / rustup / exports / imports / import-inbox / tmp 与日志目录，按文件系统元数据累加真实字节并给出 `unregisteredBytes` 差额。两者都把入口路径规范化为绝对路径；`StorageUsageCache` 只缓存深度扫描结果，有效期 `[storage].usage_cache_ttl_ms` | 已实现一个端点（`scan` 切换模式，`refresh` 只对深度扫描生效） |
| `environment` | 部署模式、网络环境判定与直传/在线能力校验；多目标并发探测，探测结果按 `[deployment] probe_cache_ttl_ms`（默认 300 秒，`0` 表示不缓存）进程级缓存并做 single-flight，过期后返回旧值并后台异步刷新（stale-while-revalidate），探测超时取 `probe_timeout_ms`（`0` 回退 5000 毫秒），auto 模式额外把 rustup 官方发布目录作为探测目标 | 已实现一个端点与三条能力校验 |
| `job` | 任务生命周期状态迁移（创建/运行/进度/成功/失败/取消/快照）、列表与详情查询，以及 `runner.rs` 的进程内队列（有界通道 + 固定 worker + 按 `JobType` 注册处理器 + 失败重试 + 启动恢复） | 已实现生命周期服务、三个端点与队列执行器 |
| `admin` | 管理端认证与账号体系：`admin/auth.rs` 负责凭据校验与无状态会话令牌签发（令牌只带角色编码，级别与权限在重放时重新解析），`admin/role.rs` 管理角色（角色 = 访问级别 + 权限集合，`permissions_json` 存权限 int code 数组），`admin/user.rs` 管理账号（口令 Argon2id PHC 串，`spawn_blocking` 计算） | 已实现 14 个端点与认证中间件 |
| `artifact` | 制品目录检索与下载准备 | 已实现两个端点 |
| `search` | 检索结果缓存 `SearchCache`：7 个命名空间、30 秒 TTL、单命名空间 512 条，供制品、Cargo 检索、版本列表与 rustup 快照读服务共享 | 已实现缓存本体，失效由 `rsp-api` 写路径触发 |
| `sha256_cache` | SHA-256 计算与 mtime 缓存 `Sha256MtimeCache`：`sha256(path, write_cache)` 按 mtime + size 双匹配复用摘要，`index_files_by_sha256` 提供并行索引（`-1` 按 CPU 推导、上限 32、文件数 < 10 走串行），`cleanup_expired` 清理 30 天未访问记录 | 已实现缓存本体，供 cargo 与 rustup 本地扫描、rustup 导出预取缓存文件摘要共用 |
| `webhook` | 供应链事件订阅：`model.rs` 定义 `WebhookEventType`（5 类事件）与 `WebhookDeliveryStatus`、订阅与投递视图；`sign.rs` 手写 HMAC-SHA256（RFC 2104，不引第三方依赖）；`cache.rs` 维护启用订阅列表的进程内快照（TTL 30 秒兜底、订阅增删改即时失效）；`service.rs` 负责订阅 CRUD、事件入队（命中缓存后一次 `insert_many` 批量落库）与到期记录投递（成功置 `SUCCEEDED`，失败按 `max_attempts` 线性退避重试） | 已实现六个端点与投递执行器 |
| `local_scan` | 本地扫描跨域委托协议：`RustupScanFileType`、`RustupScanSink`、`RustupImportOutcome` 与 `RustupScanDelegate`，使 `rsp-cargo` 驱动收件箱遍历、`rsp-rustup` 注入 rustup 步骤而互不依赖 | 已实现委托协议 |

Cargo 域独立在 `rsp-cargo`，内部按职责分文件：

| 文件 | 职责 |
| --- | --- |
| `crates/rsp-cargo/src/index.rs` | 索引路径与 crate 名称规整、`crateNameFromPath` 校验 |
| `crates/rsp-cargo/src/version.rs` | SemVer 校验、唯一键、registry 输出排序 |
| `crates/rsp-cargo/src/line.rs` | 实体到 `CargoIndexLine` 的构造与元数据 JSON 解析 |
| `crates/rsp-cargo/src/registry.rs` | registry 编码规整与 `public_base_url` 解析 |
| `crates/rsp-cargo/src/http_cache.rs` | 索引快照、ETag、`If-None-Match` / `If-Modified-Since` |
| `crates/rsp-cargo/src/service.rs` | 索引生成、5 秒进程内缓存（512 条 / 64 MiB 上限，按最近使用 LRU 淘汰）、上游索引注入点 |
| `crates/rsp-cargo/src/model.rs` | Cargo 原生协议 DTO（`config.json`、错误体、索引行、发布、owner、用户） |
| `crates/rsp-cargo/src/download.rs` | crate 版本查找（精确 + `semver_key`）与本地文件定位、yank 状态切换 |
| `crates/rsp-cargo/src/manifest.rs` | 读 crate 包内 `Cargo.toml`，产出依赖与 features 元数据 |
| `crates/rsp-cargo/src/publish.rs` | 发布二进制协议解析、包校验、落盘与 artifact 去重登记 |
| `crates/rsp-cargo/src/owner.rs` | crate owner 列表、增删、发布权限校验 |
| `crates/rsp-cargo/src/user.rs` | Cargo 用户管理与 token 摘要 |
| `crates/rsp-cargo/src/search.rs` | cargo 检索（两阶段查询）与版本列表分页 |
| `crates/rsp-cargo/src/rebuild.rs` | 磁盘清单扫描、版本校验修剪、物理索引原子重建 |
| `crates/rsp-cargo/src/proxy.rs` | 代理索引读取（`ProxyIndexProvider` 实现）与代理 crate 下载登记 |
| `crates/rsp-cargo/src/local_scan.rs` | 本地扫描编排（收件箱遍历、租约、对账与索引刷新 4 类入口）；实现分在 `local_scan/` 子模块：`api.rs`（对外入口与任务生命周期）、`runner.rs`（`run_task` 主循环、收件箱扫描与文件导入；`group_inbox_files` 把 rustup 多卷离线包按「清单 + 同前缀分卷」归为同一扫描单元，按单元截断、整组导入与归档）、`rebuild.rs`（元数据重建、存储对账、文件索引） |

rustup 域同样按职责分文件，其中同步任务是最大的单域：

| 文件 | 职责 |
| --- | --- |
| `crates/rsp-rustup/src/sync_task.rs` | 同步任务服务装配、常量与对外视图；实现分在 `sync_task/` 子模块：`query.rs`（创建、列表、详情、分页与代理快照解析）、`control.rs`（暂停/恢复/停止/取消/重试与任务状态机条件更新）、`runner.rs`（任务主循环、文件规划与入队）、`download.rs`（单文件下载、代理回退、校验与落盘） |

`rsp-api` 的 `routes/` 目录与 `rsp-platform` 子模块一一对应，路由只做参数提取与响应包装，
业务规则一律留在平台域，禁止在 handler 中直接写 SQL 或事务。

### `rsp-api` 内部结构

| 路径 | 职责 |
| --- | --- |
| `crates/rsp-api/src/router.rs` | 合并全部领域路由并套通用中间件与鉴权层 |
| `crates/rsp-api/src/routes/` | 22 个子模块，与领域一一对应，只做参数提取与响应包装 |
| `crates/rsp-api/src/auth.rs` | 管理端认证中间件：先按 `required_level`（「路径 + 方法」求出匿名 / 只读 / 运维 / 超级用户四级）判断是否放行，再按 `required_permission` 校验角色权限集合；已登记权限的路径以权限为准，未登记的路径回退到级别判定。鉴权结果写入请求扩展 |
| `crates/rsp-api/src/permission.rs` | 「路径 + 方法」到业务权限的映射表 `required_permission`；匿名路径与 cargo 协议路径返回 `None` |
| `crates/rsp-api/src/cargo_auth.rs` | Cargo 发布令牌认证中间件与 `PUBLIC_PATTERNS` |
| `crates/rsp-api/src/openapi/` | OpenAPI 3.1 文档与 Swagger UI，见 `docs/protocols/openapi.md` |
| `crates/rsp-api/src/background.rs` | 后台定时任务：分片上传清理、导出保留清理、导入 staging 清理、本地扫描调度、rustup 多卷清理、发布目录同步、代理缓存治理、SHA-256 缓存清理、rustup 同步任务统计刷新、Webhook 事件投递、网络环境探测预热 |
| `crates/rsp-api/src/local_scan_support.rs` | 本地扫描服务装配：注入 `rsp-rustup` 的 `RustupLocalScanService` 委托，供路由、后台调度与任务队列共用 |
| `crates/rsp-api/src/file_response.rs` | 二进制响应、ETag/304、Range/206/416 |

`openapi/` 内部再分四层：`document.rs` 装配元信息与安全方案，`documented.rs` 提供
`DocumentedRoutes` 让各路由模块的 `routes()` 一次声明路径与操作描述，`schema.rs` 注册组件，
`support.rs` 收敛重复构造；`routes.rs` 提供 `GET /api/openapi.json` 与 `/swagger-ui*` 静态资源。
该模块**不依赖任何业务 DTO 的 derive**，DTO 改动不会静默改变文档；路径清单也不再单独维护，
与 axum 路由同源，避免两份事实来源漂移。

## 目录约定

~~~text
rsp-manager/
  Cargo.toml            # workspace 根
  crates/
    rsp-common/
    rsp-config/
    rsp-infra/
    rsp-platform/
    rsp-cargo/
    rsp-rustup/
    rsp-api/
  apps/
    rsp-server/         # 二进制
  migrations/           # 迁移脚本，YYYYMMDDHHMMSS_name.sql
    sqlite/             # SQLite 方言迁移，版本号与上级一一对应
  docs/                 # 唯一事实来源
~~~

## 验证要求

- 修改 `rsp-common` 后必须运行 `cargo test --workspace`。
- 新增 crate 必须在本文档与本 crate 的 `README.md` 中登记职责。
- 出现环依赖时禁止用 trait 反向注入绕过，应重新划分边界。
