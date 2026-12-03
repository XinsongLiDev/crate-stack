# 功能对照

## 本文档回答什么

Java 版每项能力在 Rust 版的状态，作为迁移进度唯一事实来源。

状态词定义见 [../README.md](../README.md#文档状态标记)。

## 基础设施

| 能力 | Java 位置 | Rust 目标 | 状态 |
| --- | --- | --- | --- |
| 统一响应 `ApiResult` | `rp-common/.../common/api/ApiResult.java` | `rsp-common` | 已对齐 |
| 分页 `PageResult` | `rp-common/.../common/api/PageResult.java` | `rsp-common` | 已对齐 |
| 错误码 291 条 | `rp-common/.../exception/ErrorCode.java` | `rsp-common::error` | 已对齐 |
| requestId 过滤 | `rp-common/.../common/web/RequestIdFilter.java` | `rsp-api` 中间件 | 已对齐 |
| 存储抽象 | `rp-infrastructure/.../storage/` | `rsp-infra::storage` | 已实现（本地 NIO 实现与校验、`ExportCapacityGuard` 容量保护、导出保留与导入 staging 定时清理） |
| 数据库实体 | `rp-infrastructure/.../entity/` | `rsp-infra::entity` | 已对齐（实体与后端无关，21 表列数由测试锁定） |
| 数据库后端 | 仅 PostgreSQL | `rsp-infra::db` | 已实现（PostgreSQL + SQLite 双后端，后端由 `database.url` scheme 决定；SQLite 静态内嵌、WAL、方言迁移见 `migrations/sqlite/`） |
| 多平台打包 | 仅 JVM 产物 | `scripts/` + `.github/workflows/release.yml` | 已实现（6 个目标三元组：Linux glibc / musl × x86_64 / aarch64，Windows GNU 系 × x64 / ARM64；`[profile.release]` 已配置、打包脚本与 release 工作流已提供、发行包与 `SHA256SUMS` 已实测产出） |
| 配置与 profile | `application*.yml` | `rsp-config` | 已对齐（proxy 段与 `[proxy.presets]` 外部 TOML 预设均已落地） |
| 任务队列（JobRunr） | `rp-platform` | `rsp-platform::job` | 已实现（`JobQueue` 进程内队列：并发上限、失败重试、启动恢复；不照搬 JobRunr 存储引擎） |

## 平台域

| 能力 | 端点 | 状态 |
| --- | --- | --- |
| 仓库 CRUD | `/api/repositories` | 已实现（7 个端点；导出导入见下一行） |
| 仓库配置导入导出 | `/api/repositories/{kind}/export\|import` | 已实现（Cargo 分支复用 Cargo 仓库 v2 离线包，rustup 分支复用 rustup 仓库 v2 离线包，导入统一返回 `RepositoryImportResponse`） |
| 代理仓库管理 | `/api/proxy-repositories` | 已实现 |
| 代理预设与发现 | `/api/proxy-repositories/presets\|discover` | 已实现（支持 `[proxy.presets]` 外部 TOML 整体替换内置预设） |
| 代理连通性测试 | `/api/proxy-repositories/{id}/test` | 已实现 |
| 任务查询与创建 | `/api/jobs` | 已实现（列表、详情、`POST /api/jobs/rustup-sync`） |
| 仪表盘 | `/api/dashboard` | 已实现 |
| 网络环境探测 | `/api/system/network-environment` | 已实现；探测结果按 `probe_cache_ttl_ms` 进程级缓存 + single-flight，超时取 `probe_timeout_ms`，auto 模式含 rustup 官方目录探测目标 |
| 管理端会话 | `/api/admin/session` | 已实现（含认证中间件） |
| 运行指标 | `/api/system/metrics` | Rust 侧新增（Java 无对应端点）；CPU / 内存 / 磁盘 / 负载由 `sysinfo` 后台按 `[metrics] sample_interval_ms` 采样，QPS / 错误率 / 耗时由中间件 60 秒滚动窗口统计，见 `docs/operations/monitoring.md` |
| 事件订阅（Webhook） | `/api/webhooks`、`/api/webhooks/{id}/deliveries` | 已实现（六端点；发布 / yank / unyank / owner 增删产生事件，HMAC-SHA256 签名投递，失败线性退避重试，`[webhook]` 段配置） |

## Cargo 域

| 能力 | 端点 | 状态 |
| --- | --- | --- |
| sparse index 读取 | `GET /api/cargo/{registry}/{*indexPath}` | 已实现（本地索引优先，合并代理索引缓存） |
| 通用文件响应 | 所有二进制下载 | 已实现（ETag/304、Range/206、416） |
| registry 配置 | `GET /api/cargo/{registry}/config.json` | 已实现 |
| crate 发布 | `PUT /api/cargo/{registry}/api/v1/crates/new` | 已实现（二进制长度前缀协议、包内 Cargo.toml 校验、artifact 登记、展示元数据入库、发布者登记） |
| crate 下载 | `GET .../api/v1/crates/{name}/{version}/download` | 已实现（本地文件流；支持 Range 与 ETag；本地缺失时回退代理下载；成功后异步累加 `downloads` 与 `last_downloaded_at`） |
| 版本列表 | `GET /api/cargo/{registry}/versions` | 已实现（keyword/page/size，按 updated_at 倒序，走 `crate-versions` 检索缓存；返回 `license`/`readme`/`homepage`/`repository`/`keywords`/`categories`/`publisher`/`downloads`/`lastDownloadedAt`） |
| cargo 检索 | `GET .../api/v1/crates`、`GET .../proxy-api/api/v1/crates` | 已实现（两阶段查询，代理检索只看 source=4，`cargo-search`/`cargo-proxy-search` 各 30 秒缓存） |
| yank / unyank | `DELETE\|PUT .../yank` | 已实现 |
| owner 管理 | `GET\|PUT\|DELETE .../owners` | 已实现 |
| 当前用户 | `GET .../api/v1/me` | 已实现 |
| Cargo 用户管理 | `/api/admin/cargo-users` | 已实现（八个端点，token 仅创建与重置返回） |
| Cargo token 认证 | `/api/cargo/*/**` | 已实现（403 + `WWW-Authenticate: Cargo login_url`） |
| 索引重建 | `POST /api/cargo/{registry}/indexes/rebuild` | 已实现（扫描磁盘补登记、校验修剪、staging 原子替换物理索引） |
| 代理索引 | `GET /api/cargo/{registry}/proxy/{*indexPath}` | 已实现（CARGO_INDEX 命名空间，超限按缺失处理） |
| 发布年龄过滤 | sparse index 合并时按 `pubtime` 过滤上游行 | 已实现（`cargo.governance.release_age_*`，默认关闭；本地发布与代理原文不受影响） |
| 代理 crate 下载 | `GET .../proxy-api/v1/crates/{name}/{version}/download` | 已实现（CARGO_CRATE 不可变缓存 + 领域表登记） |
| 仓库导出 | `GET /api/cargo-repositories/{registry}/export` | 已实现（v2 包格式，manifest + checksums + STORED crate） |
| 仓库导入 | `POST /api/cargo-repositories/{registry}/import` | 已实现（manifest-first 流式校验、批量事务、完整性报告） |
| 仓库打包 | `POST /api/cargo-repositories/{registry}/bundles/pack` | 已实现（多 `.crate` 直接打包为 v2 离线包） |
| 导出任务 | `/api/cargo-repositories/export-tasks` | 已实现（四端点，多仓库生成集合清单） |

## rustup 域

| 能力 | 端点 | 状态 |
| --- | --- | --- |
| dist 镜像 | `GET /api/rustup/dist/{*path}` | 已实现（本地提升 manifest 重写、上游 manifest 重写与 `.sha256` 生成、完整性索引校验、代理缓存与制品登记；客户端下载前缀按 `client_dist_server` → `public_base_url` → 请求头推断 → 本机地址解析） |
| update 镜像 | `GET /api/rustup/update/{*path}` | 已实现（`RustupUpdate` 命名空间缓存与制品登记） |
| 发布版本目录 | `/api/rustup/releases` | 已实现（列表/官方同步/内置目录导入，空目录自动兜底） |
| 快照管理 | `/api/rustup/snapshots` | 已实现（列表/详情/包文件/矩阵/选择项/强制删除） |
| 通道指针 | `/api/rustup/channels` | 已实现 |
| 同步任务 | `/api/rustup/sync-tasks` | 已实现（创建/列表/详情/文件/暂停/继续/停止/取消/重跑失败/删除；任务统计走脏标记周期批处理） |
| 实时状态流 | `GET /api/rustup/sync-tasks/{taskId}/live` | 已实现（进度百分比、可用动作、文件计数与分页文件） |
| 快照导出 | `/api/rustup-repositories/{code}/export*` | 已实现（v2 单卷 tar 与多卷分卷 + 集合清单，`downloadedOnly` 默认 true） |
| 快照导入 | `/api/rustup-repositories/{code}/import*` | 已实现（manifest-first 流式校验、blob 摘要与大小校验、快照/包文件/矩阵/目录/指针落库） |
| 多卷导入 | `.../import-multivolume-sessions` | 已实现（会话创建、分卷上传校验、跨卷元数据指纹一致性、过期会话定时清理） |
| 导出任务 | `/api/rustup/export-tasks` | 已实现（四端点，后台导出 + 产物下载 + 进度回报） |

## 运维能力

| 能力 | 端点 | 状态 |
| --- | --- | --- |
| 本地扫描配置 | `GET /api/local-scans/config` | 已实现（返回收件箱根、存储根、`fixedDelay` ISO-8601 时长与稳定期阈值） |
| 导入收件箱扫描 | `POST /api/local-scans/import-inbox` | 已实现（4 个子目录、稳定期等待、归档到 `processed/` 或 `failed/`；rustup 单文件与 v2 离线包经委托导入） |
| 元数据重建 | `POST /api/local-scans/rebuild-metadata` | 已实现（Cargo 制品路径/大小/摘要修复与版本补登记；rustup 包文件元数据、快照统计与 channel 指针恢复） |
| 存储对账 | `POST /api/local-scans/storage-reconcile` | 已实现（Cargo 与 rustup 存储补登记、manifest 快照重建、包文件关联与缺失记录清理；批量摘要走 `Sha256MtimeCache` 并行索引） |
| 扫描任务创建 | `POST /api/local-scans/tasks` | 已实现（任务类型 5/6/7，标题带「（预检）」标记） |
| 扫描任务查询 | `GET /api/local-scans/tasks/{jobId}` | 已实现 |
| 扫描任务取消 | `POST /api/local-scans/tasks/{jobId}/cancel` | 已实现（已终态直接返回，否则标记 `CANCELED`） |
| 分片上传 | `/api/chunk-uploads` | 已实现（会话清单 + 分片落盘 + `IMPORT` 任务合并导入，过期会话定时清理） |
| 制品检索 | `GET /api/artifacts` | 已实现（keyword/kind 过滤，按 `created_at` 倒序分页，`artifacts` 命名空间 30 秒缓存） |
| 制品下载 | `GET /api/artifacts/{id}/download` | 已实现（ETag/Range，文件缺失报 `ARTIFACT_FILE_NOT_FOUND`） |
| 健康检查 | `GET /api/health` | 已对齐 |
| OpenAPI 文档 | `GET /api/openapi.json` | 已实现（102 条路径、47 个组件 schema、20 个分组标签，路径与路由同源声明，覆盖全部对外端点） |
| Swagger UI | `GET /swagger-ui` | 已实现（内嵌静态资源，`vendored` 构建，可在线调试） |

## 不迁移

| 能力 | 原因 |
| --- | --- |
| Spring Boot Actuator | 由 `/api/health`、`/api/system/metrics` 与 `tracing` 日志替代，不引入 Micrometer / Prometheus 端点 |
| JobRunr 仪表盘 | 产品明确关闭；改由 `/api/jobs` 提供 |
| MyBatis-Flex / AutoTable | 由 SeaORM 实体与迁移替代 |