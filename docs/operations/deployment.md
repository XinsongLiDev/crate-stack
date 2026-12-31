# 部署与运维

## 本文档回答什么

Rust 版的进程拓扑、数据库后端、部署模式、启动检查项、优雅关闭、容量治理、运行指标口径、
日志配置与常见故障处置。

构建与发行包见 [packaging.md](packaging.md)；在 Nginx 等反向代理后面部署时，先按
[reverse-proxy.md](reverse-proxy.md) 改掉会截断大文件上传的默认值。

## 进程拓扑

当前只有一个进程形态：API 与后台任务（同步、扫描、清理、恢复）都在同一个 `cratestack-server`
进程内，入口见 `apps/cratestack-server/src/main.rs`（`register_handlers`、`recover_pending` 与各
`spawn_*` 调度器）。**`--worker-only` 拆分模式尚未实现**：命令行只支持 `--host`、
`--port`、`--mode`、`--print-config`、`--version`、`--help`，配置文件另由 `-c` /
`--config` 或 `CRATESTACK_CONFIG` 指定（见 [../protocols/config.md](../protocols/config.md)），传入
`--worker-only` 会因未知参数而启动失败。

需要横向扩展时的既定方向是多实例共享同一 PostgreSQL 与同一存储根，存储必须支持跨进程
原子重命名；SQLite 后端不支持跨进程共享（单写者 + 文件锁），任何多进程布局**必须**使用 PostgreSQL。

### 多实例部署的进程级约束

横向扩展为多实例前，必须确认以下状态只在单进程内生效、实例之间互不共享（完整清单见
[../architecture/overview.md](../architecture/overview.md)）：

- 代理运行时共享状态（`crates/cratestack-platform/src/proxy/runtime.rs` 的 `limiter`、`active_paths`、
  `revalidation_queue`、`presets` / `install_presets`、`probe_cache` 与共享 HTTP 客户端池）由 `AppState` 内的
  `ProxyRuntime` 持有并注入各服务；`AppState` 还持有 chunk/rustup 上传共享状态、rustup 下载限流器与 SHA-256 内存摘要缓存。
  这些状态仍是进程内单例（按应用实例划分），多实例之间不共享：
  `[proxy.concurrency]` 是单实例上限而非集群上限；缓存清理避让与 SWR 重验证只能看到本实例登记的活跃路径，
  因此同一存储根只应部署一个清理方。`AppState` 构建后修改代理配置需重启进程才生效。
- `[proxy.health]` 健康排序与熔断、`/api/cargo` 发布并发闸门（`42901`）、管理端登录失败限流（`42902`）、
  任务队列 worker 与租约续租/停机回收、运行指标累计、网络探测缓存都是进程内状态：各实例独立计数、各自恢复，
  重启后清零。
- 任务的 `lease_owner` 只允许本进程续租或退回自己持有的 `Running` 任务；某个实例崩溃后遗留的租约要等
  `job_queue.lease_ttl_ms` 过期才会被其他实例或下次启动回收。
- 本地扫描与导入收件箱读取的是各实例本机文件系统；共享存储根时应只由固定实例或外部调度触发扫描，
  避免多实例同时改动同一收件箱。
- 当前未引入 Redis、分布式锁等跨实例协调组件；需要集群级限流、登录锁定或熔断时，由外部网关或调度组件承担。

Web 管理端的构建产物在编译期内嵌进同一个二进制（见 [packaging.md](packaging.md)），
进程同时扮演静态资源服务器的角色：`/` 返回管理界面，`/assets/**` 返回带强缓存的资源，
未命中的前端路由回退到 `index.html`，`/api/**` 与 `/swagger-ui/**` 不回退。因此单机部署
只需一个可执行文件加一份配置，不需要 Nginx 托管静态文件；关闭该行为用
`[server] embed_web = false`（环境变量 `CRATESTACK_SERVER__EMBED_WEB=false`）。

## 数据库后端

| 后端 | 适用场景 | 关键约束 |
| --- | --- | --- |
| PostgreSQL | 生产、多进程、高并发同步与发布 | 需 14 及以上版本 |
| SQLite | 单机、内网小规模、开发与评测 | 单进程；`data/cratestack.db` 与 `-wal`、`-shm` 必须同目录；备份用 `VACUUM INTO` 或停写后复制 |

后端由 `database.url` 的 scheme 决定（`postgres://` / `sqlite://`），连接参数与方言差异见
[../architecture/database.md](../architecture/database.md)。SQLite 首次启动自动建库并执行
`migrations/sqlite/` 下的迁移，无需预置任何数据库组件。

## 部署模式

见 [../protocols/config.md](../protocols/config.md)。生产默认 `deployment.mode = intranet` 或显式 `mixed`，
禁止在无外网的生产环境使用 `internet`。

### 内网离线导入与索引验证

`intranet` 只关闭**出网**能力（在线 rustup 同步、上游代理抓取、网络探测、Cargo publish 单制品 HTTP 直传），
**不影响离线包导入与本地扫描导入**——离线包导入走管理端上传接口，本地扫描读的是本机落盘文件。
`/api/repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`
与 `/api/local-scans/**` 在各部署模式下均可用；被 `intranet` 拒绝的只有 Cargo publish（返回 `40002`）与在线同步/代理抓取。
完整离线链路：

1. 启动：`cargo run -p cratestack-server`（默认 `database.url = sqlite://data/cratestack.db`，首次启动自动建库并跑
   `migrations/sqlite/` 下全部迁移，不需要预置任何数据库组件）。
2. 投料：把 `.crate` 放进 `{storage.root}/import-inbox/cargo-crates/`，rustup 文件放进
   `rustup-files/`，离线包放进 `cargo-bundles/` 或 `rustup-snapshots/`。
3. 导入：`POST /api/local-scans/import-inbox`，body `{"dryRun": false}`（缺省是预检，不会真的导入）；
   或把 `local_scan.enabled` 置 true 交给定时扫描（默认周期 `fixed_delay_ms = 3600000`）。
4. 索引：导入成功即写入 `crate_version` 与 sparse 索引文件
   `{storage.root}/cargo/index/{registry}/{xx}/{yy}/{name}`，同时 `GET /api/cargo/{registry}/{prefix}/{name}`
   即时可读（索引是数据库现算 + 磁盘文件双份，请求路径不依赖重建）。
5. 消费：客户端把 `[source.crates-io]` 指向 `sparse+http://<host>:<port>/api/cargo/{registry}/` 即可解析下载。
6. 维护：`POST /api/local-scans/rebuild-metadata` 按数据库记录核对并修复已有元数据（不发现磁盘新增文件）；
   `POST /api/local-scans/storage-reconcile` 对账磁盘与登记表，会补登记纯磁盘新增的 crate/rustup 文件、按 manifest 重建快照，并在对应存储子根存在可索引文件时回收缺失记录；
   二者都支持 `dryRun`，且共用全局扫描租约；长耗时扫描改用 `POST /api/local-scans/tasks` 异步任务并在任务中心查看历史。接口细节见 [../protocols/api.md](../protocols/api.md) 的 LocalScanController 约定。

`GET /api/local-scans/config` 会回吐 `storageRootExists` / `hasCargoDir` / `hasRustupDir`，
为 false 时先按 `storage.root` 建好目录再扫描，否则重建与对账会返回 `40905`。

## 启动检查清单

1. 配置可解析：确认选中的配置文件（`-c` / `--config` > `CRATESTACK_CONFIG` > `config/default.toml`）与
   `CRATESTACK_*` 环境变量、命令行覆盖项合并无冲突；可用 `cratestack-server --print-config` 打印生效配置
   （口令脱敏）后退出，不启动服务。启动日志会打印实际选中的配置来源。
2. 数据库连通：连接池在 `acquire_timeout` 内取到连接，迁移版本已是最新。
3. 存储根可写：创建 `tmp/` 并做一次写-读-删探针。
4. 目录就绪：`cargo/`、`rustup/`、`imports/`、`exports/`、`tmp/` 存在。
5. 内置代理与默认仓库就绪：启动日志出现 `内置代理与默认仓库已补齐`（全新库首次启动为
   `proxies=13 repositories=2 bindings=26`，已配置过的库只补缺失项）。这一步失败不会中止启动，
   日志为 `内置代理与默认仓库补齐失败，可稍后在管理端手工创建`，此时需手工建代理与绑定。
6. 端口可绑定：`server.host:server.port` 未被占用。
7. 模式一致性：`intranet` 下确认在线开关全部为 false。
8. 管理界面可达：`embed_web = true` 时 `curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8080/`
   应为 `200`；返回 `404` 说明该二进制编译时缺少 `web/dist`（构建顺序见
   [packaging.md](packaging.md)），返回 `401` 说明认证白名单被改坏。

任一项失败必须启动中止并输出可定位的错误，禁止降级启动。

## 健康检查与运行指标

| 端点 | 回答什么问题 | 鉴权 |
| --- | --- | --- |
| `GET /api/health` | 进程活着吗（存活探针） | 匿名 |
| `GET /api/health/ready` | 数据库与存储现在可用吗（就绪探针） | 匿名 |
| `GET /api/system/metrics` | 现在忙不忙、错得多不多、机器还有多少余量 | 需 `[admin.auth]` 凭据 |
| `GET /api/system/memory` | 进程自身内存是否异常增长（RSS、峰值、检索缓存条目数） | 需 `[admin.auth]` 凭据 |
| `GET /api/dashboard` | 仓库里有多少制品、占了多少字节（业务统计，不是磁盘用量；存储字节按 `[storage].usage_cache_ttl_ms` 缓存） | 需 `[admin.auth]` 凭据 |

`/api/health` 只回答进程存活，不访问数据库与存储，成功返回 `200` 且 `data.status = "ok"`，任何依赖故障都不影响它。

`/api/health/ready` 回答服务就绪：执行数据库 `SELECT 1`（超时 2 秒）并验证存储根目录可写；全部通过返回 `200` 且 `data.status = "ready"`、`data.checks = { database: "ok", storage: "ok" }`，任一失败返回 `503` 错误码 `50302`（`ServiceNotReady`）且响应体仍是统一错误模型。就绪探针不得替代存活探针；不要在这两个端点做重查询。

`GET /api/system/memory` 的 Linux `/proc/self/status` 读取与 Windows `GetProcessMemoryInfo` 调用都在 `spawn_blocking` 阻塞线程池执行，不占用 async 运行时线程；采集任务异常退出时返回错误码 `50001`（HTTP 500）。

字段级定义见 [../protocols/api.md](../protocols/api.md) 的 SystemEnvironmentController 一节，
下面只讲口径与运维用法。

### 请求侧指标（中间件实时累加）

由 `crates/cratestack-api/src/metrics.rs` 的 `MetricsLayer` 统计，位于中间件链最外层，因此能覆盖
正常业务响应、未匹配路由的 404、方法不允许的 405、认证拒绝的 401、单请求超时
（`server.request_timeout_ms`）产生的 408（错误码 `40801`，不是 504）与 panic 兜底产生的 500。

滚动窗口固定 60 秒（`WINDOW_SECONDS = 60`），按秒分桶，窗口滑动时淘汰过期桶，内存占用与请求量无关。

- **本次调用自身不计入统计**：快照在响应发出之前生成，读接口返回的 `windowRequests` / `totalRequests`
  是「不含本次」的值，只有 `inFlight` 包含本次。探测脚本要把这次请求算进去需打两轮。
- `qps` 在进程运行不足 60 秒时按实际运行秒数折算（`elapsed.clamp(1, 60)`）。
- 错误率分母是窗口内请求数；累计错误率用 `totalErrors / totalRequests`。

### 主机侧指标（后台周期采样）

由 `crates/cratestack-infra/src/metrics.rs` 的 `HostSampler` 采集（`sysinfo` 0.40，只启用 `system` 与 `disk`
两个 feature），由 `spawn_metrics_sampler` 后台循环驱动，周期取 `[metrics] sample_interval_ms`，默认 5000 毫秒。

1. **接口不触发实时采集**。请求只读最近一次快照，`sampledAt` 就是那次采样的时间；长时间不前进说明
   后台采样循环已停（进程正在关闭，或 `spawn_blocking` 线程池被长期占满）。
2. **CPU 使用率需要两次采样**。`global_cpu_usage()` 是自上次刷新以来的平均值，
   `MINIMUM_CPU_UPDATE_INTERVAL` 为 200 毫秒，因此配置校验强制 `sample_interval_ms >= 200`。
   启动时的首次采样读到的是自进程启动以来的平均值，第二个周期起才是真实瞬时值。
3. **采样是阻塞调用**，读取 `/proc/meminfo`、枚举挂载点都会阻塞，必须放在
   `tokio::task::spawn_blocking` 中（AGENTS.md 第 4 节）。
4. **`memory` 是整机内存，不是进程内存**；进程内存看 `GET /api/system/memory`。
5. **`disks` 按挂载点全量枚举**，容器里通常能看到宿主机全部挂载点；某次采样失败时为空数组而不是 null。
6. **`available = false`** 表示 sysinfo 初始化失败（极少数平台或受限容器），此时 `cpu` / `memory` / `host`
   各数值为 0、`disks` 为空，请求侧指标仍然可用。

### 接入外部监控

本项目没有 `/metrics` Prometheus 抓取端点，也不引入 Prometheus / OpenTelemetry 依赖。
需要长期存储或告警时，用外部采集器定时拉 `GET /api/system/metrics` 再转成自己的时序格式：

```bash
# 管理端只认同源会话 Cookie：先登录换 Cookie，再带 Cookie 拉指标。
curl -s -c /tmp/cratestack.cookie -H "Content-Type: application/json" \
  -d '{"username":"root","password":"<口令>"}' \
  http://cratestack.example.com/api/admin/session >/dev/null
curl -s -b /tmp/cratestack.cookie http://cratestack.example.com/api/system/metrics \
  | jq '.data | {qps: .requests.qps, errorRate: .requests.windowErrorRatePercent, cpu: .cpu.usagePercent}'
```

采集间隔建议与 `sample_interval_ms` 同量级或更大（默认 5 秒）：主机读数本来只有 5 秒粒度。

已知边界：**没有历史留存**（累计值进程重启后归零）、**累计计数是进程级**（多副本各算各的）、
**没有按路径维度的拆分**（定位慢接口看访问日志的 `latency_ms`）、**磁盘指标只覆盖容量**（无 IOPS、
吞吐、inode）、**没有网络指标**（`network` feature 未启用，会显著增大依赖树）。

## 优雅关闭

- 收到 `SIGTERM` / `Ctrl-C` 后停止接收新请求，并按 `server.shutdown_timeout_ms`（默认 30000）拆分关闭预算：前半段并行取消后台维护循环并优雅关闭任务队列，后半段等待在途请求完成；任一阶段超时则强制退出，避免长连接悬挂。
- 后台维护循环通过取消令牌在下一个周期边界退出；任务队列关闭后拒绝新提交，等待在途任务至多半个关闭预算，超时后中止 worker，并把本进程持有、仍为 `Running` 的任务退回 `Pending`、清空租约与持有者、回退领取时自增的 `attempts`（停机中断不计作失败尝试），随后由下次启动的 `recover_pending` 重新投递。`RustupSync` 的真实状态在 `rustup_sync_task` 表，停机时重置为 `Pending` 并重置活动文件，启动时由同步任务恢复流程重新投递；启动恢复还会收敛 lookback 窗口内遗留的 `STOPPING`/`CANCELING` 任务（重置活动文件并刷新计数为 `STOPPED`/`CANCELED`），不重投队列。`job` 表的 `RustupSync` 行只是镜像，不参与通用恢复。
- 正在写入的临时文件保留在 `tmp/`，由启动清理逻辑处理。

## 容量与清理

| 资源 | 控制手段 |
| --- | --- |
| 导出产物 | `export_retention.ttl_ms` + `export_capacity` 三重保护（最小剩余空间、安全系数、并发数） |
| 代理缓存 | `proxy.cache.cleanup_delay_ms` 周期任务：`expired_retention_ms` 过期淘汰、`max_total_bytes` + `eviction_target_percent` 容量淘汰、`orphan_retention_ms` 孤儿文件回收（`rustup/update-cache/dist/**`、`client-manifests` 与正在下载的路径受保护） |
| 导入暂存 | `import_staging.ttl_ms` |
| 分片上传 | `chunk_upload.session_ttl_ms` |
| 临时文件 | `proxy.cache.tmp_retention_ms`（`tmp/` 内 `upload-` 前缀超过保留期删除） |

磁盘剩余空间低于 `export_capacity.min_free_bytes` 时，导出任务必须拒绝创建并返回明确错误码。

代理下载并发由 `proxy.concurrency` 控制：`cargo` / `rustup` 两个通道各自限额，缺省继承 `max`（默认 128）；单个代理仓库还受端点 `maxConcurrentDownloads` 约束。取名额的顺序固定为**先全局能力信号量、后单代理名额**，等待全局名额时不会占用任何单代理配额；等待名额被取消时已取得的许可随 future 释放，并返回 `50005`；等待总时长超过 `acquire_timeout_ms`（默认 30000）同样释放等待状态并返回 `40801`。限流器是进程级单例，多实例部署时每个实例各有一份配额。

## rustup 拉取预检与缓存裁剪

- 拉取前预检：`POST /api/rustup/metadata-check`，请求体 `{"channel": "stable", "proxySelectionMode": 1}` 或 `{"version": "1.79.0", "proxySelectionMode": 2, "proxyRepositoryIds": [3, 7]}`。服务端并发对每个候选代理拉取一次 `channel-rust-<channel>.toml`（或指定版本 manifest）并解析（单个探测由端点 `response_timeout_ms` 与 `read_timeout_ms` 的较小值兜底，不叠加 `server.request_timeout_ms`），逐条返回 `success`、`statusCode`、`elapsedMillis`、`version`、`fileCount`、`matrixEntryCount`、`message`；`statusCode` 是上游 HTTP 状态码（无符号整数，直接来自 `reqwest::StatusCode::as_u16()`，拿不到响应时为 `null`），排障时按它区分 404（上游无该版本）、403（凭据/限流）与 5xx（上游故障）。任一代理成功即 `anySuccess = true`，单个代理失败不中断其余探测。预检只读上游、不落快照，可反复执行。
- 代理顺序即时生效：`ProxyService::effective_endpoints` 每次按 `priority ASC, id ASC` 查库且无进程级缓存，前端在「仓库与成员」调整成员顺序后，下一个新建任务与下一次预检立即按新顺序拉取；已建任务在创建时把顺序快照进 `rustup_sync_task_proxy`，改序不回溯历史任务。
- 重试语义：rustup 同步任务的文件下载按轮次遍历候选端点（按 `[proxy.health]` 健康状态重排顺序），同一轮内每个端点只尝试一次，任何失败立即切换到下一个端点；一轮内可用端点全部失败后按剩余端点的最短退避等待再进入下一轮，最多执行 `max(retryCount + 1)` 轮（`retryCount` 默认 1，即每个端点最多尝试 2 次）。某端点返回 404（`ArtifactFileNotFound`）后，本次文件下载的后续轮次不再请求该端点；全部端点失败才判定该文件失败并保留 `.part` 供下次续传。公开代理抓取路径（Cargo 代理与 rustup 冷请求回源）采用同一轮次策略：同一轮内每个端点只尝试一次，任何失败立即切换到下一个端点，一轮内所有可用端点都失败后才按最短 `retryBackoffMs` 等待进入下一轮；遇到 404（`ArtifactFileNotFound`）记录负缓存并在本次请求后续轮次跳过该端点；端点健康状态在进程内共享，连续失败达到 `failure_threshold` 后在 `cooldown_ms` 内跳过，冷却到期仅放行一次探测，成功恢复、失败延长冷却（最长基础冷却的 8 倍）。404 结果同时进入进程内负缓存（`[proxy.health].not_found_ttl_ms`，默认 `300000` 毫秒，0 禁用），后续请求在有效期内跳过相同端点与路径，成功响应或过期后恢复回源；流式下载还受慢源保护约束（`slow_source_min_bytes_per_second` 默认 `32768`，`slow_source_window_ms` 默认 `30000`，`slow_source_initial_window_ms` 默认 `10000`），窗口平均吞吐低于下限即中止当前端点并切换下一个代理；健康排序综合 EWMA 延迟、实测吞吐（响应体至少 64 KiB 才采样）与慢源失败惩罚。
- 已完成补拉：同步任务进入终态（`STOPPED`/`SUCCESS`/`PARTIAL_FAILED`/`FAILED`/`CANCELED`）后可通过 `POST /api/rustup/sync-tasks/{taskId}/supplement` 或 Web 同步任务页「补拉」追加平台与组件；新任务锁定源任务 `resolvedVersion`、合并既有平台与组件范围并复用源代理快照（未显式传入代理时），已缓存的 dist 文件直接跳过，仅下载新增范围。同一快照的 `rustup_package_file.selected` 在补拉规划后覆盖为源范围与新增范围的并集。失败态快照同样支持补拉与补齐，补齐成功后按选中文件重算状态恢复为 `SUCCESS`。
- 缓存查看、发现与裁剪：`GET /api/rustup/cache` 分页列出统一合并视图——`proxy_cache_entry` 中 rustup 三个命名空间（`4` dist、`5` update、`6` manifest）、已下载的快照包文件与本地 `rustup/dist-cache/dist` 下的 manifest，按规范化 `storage_path` 去重（快照包文件 > 代理缓存 > 本地 manifest），返回 `summary.totalEntries` / `summary.totalBytes`，支持按 `source`、`version`、`platform`、`component`、`fileType` 筛选；`GET /api/rustup/cache/discovery` 直接解析本地已缓存 manifest（不含 `client-manifests`）列出全部可拉取文件及本地缓存状态，条目给出 `downloadUrl` 与 `pullUrl`，无需先创建同步任务；`GET /api/rustup/cache/entries/{source}/{id}/download` 下载合并视图条目，`GET /api/rustup/cache/manifests/download?path=...` 下载本地 manifest，均支持 `ETag` 与 `Range`。`POST /api/rustup/cache/trim` 只裁剪 `proxy_cache_entry`（`source = 1`），支持 `entryIds` 精确删除（单次上限 500 条）或按 `proxyRepositoryId` / `namespace` / `before` 批量裁剪，`dryRun = true` 不删除任何文件但返回真实计划统计（`deletedEntries` 为将删除条数、`bytesFreed` 为将释放字节数），计划与实际执行共用 `classify_trim_entries` 的同一份判据。仍被快照引用、正在下载（`active_paths`）或位于 `rustup/update-cache/dist/**` 引导目录的文件一律保留，结果体现在 `retainedEntries`。
- 冷请求回源：客户端请求本地从未拉取过的 dist / update 文件时，`RustupProxyService` 直接走上游 `fetch_object` 拉取并写入代理缓存，随后再请求即命中本地缓存；不需要预先建同步任务。代理拉取 dist manifest 时会立即导入缓存 manifest 生成/补齐快照目录并失效 rustup 检索缓存，已拉取的包文件自动关联到对应快照并计入已选/已下载；manifest 已缓存但包文件缺失时可在快照页或缓存发现页发起补拉补齐。同一缓存键的并发回源由 single-flight 去重：只有一个发起者执行上游抓取，其余请求只等待「结果可用」而不阻塞在抓取锁上；登记表只在登记与清理时短暂加锁，抓取与落盘全程在锁外进行，发起者失败或取消时登记会被清理并唤醒等待者。
- rustup 同步下载的并发上限取 `rustup_download.max_concurrent_downloads`（默认 12，非正值回退 4），按配置值缓存信号量实例：运行期修改配置后，新值对新开始的文件任务立即生效，旧上限的在途任务释放后自然收尾。文件入队后不会预先全部进入信号量等待队列，而是由调度器先取得并发许可、再按 `updated_at DESC, id ASC` 条件领取 `QUEUED` 文件并更新为 `RUNNING`；没有可用许可时 500 毫秒后重派，释放许可后立即派发下一个。运行中手动 `retry-failed` 会把失败文件重排为 `PENDING` 并刷新 `updated_at`，因此优先于尚未开始的普通队列文件执行。

## 容器内完全冷启动验证

用于复现「本机没有任何缓存」的冷启动场景：每轮先清空本机 `data/`（含归档目录与本地 SQLite 文件）、
启动全新的 CrateStack 服务，再在没有预装 Rust 的容器内从本机服务拉取 rustup 引导、工具链与全部 Cargo 依赖并编译，
最后在容器内起一个全新的后台服务并跑全量集成测试。

- 镜像：`docker build -f docker/Dockerfile.verify -t cratestack-verify:base .`（仅含 curl、git、编译工具链与 `xz-utils`，不含 Rust）。
- 编排：`bash docker/verify/run-cold-round.sh sqlite` 或 `bash docker/verify/run-cold-round.sh postgres`。
  脚本依次清理并重建 `data/`、编译 release 版 `cratestack-server`、以 `CRATESTACK_SERVER__PORT`（默认 `18090`）
  和 `CRATESTACK_SERVER__PUBLIC_BASE_URL=http://172.17.0.1:18090` 启动本机服务，断言冷态（`/api/repositories` 仅 `hosted`、`rustup`，
  `/api/cargo/hosted/api/v1/crates`、`/api/rustup/snapshots`、`/api/rustup/channels`、`/api/jobs`、`/api/rustup/cache` 均无数据，
  `data/` 下除 `cratestack.db`、`cratestack.db-wal`、`cratestack.db-shm` 外没有其它文件，日志含「数据库迁移完成」且「已应用迁移」计数等于 `migrations/sqlite/*.sql` 文件数），
  再在容器内执行 `docker/verify/verify.sh` 全流程，结束后清理服务和新增库。
- 参数：`CRATESTACK_SERVICE_BASE`（默认 `http://172.17.0.1:18090`，容器访问宿主机不能用 `localhost` 或 `127.0.0.1`，且不能带路径）、
  `VERIFY_GIT_URL`（默认取 `git remote origin`，`localhost` / `127.0.0.1` 自动改写为 `172.17.0.1`）、`VERIFY_GIT_BRANCH`（默认 `main`）、
  `VERIFY_RUST_VERSION`（默认 `1.99.0`）、`VERIFY_TARGET`（默认 `x86_64-unknown-linux-musl`）、`VERIFY_IMAGE`（默认 `cratestack-verify:base`）。
  PostgreSQL 轮另需 `VERIFY_PG_ADMIN_URL`（建库/删库用的超管连接串）与 `VERIFY_PG_URL_BASE`（应用连接串，不含数据库名，
  脚本自动创建 `cratestack_cold_host_*` 与 `cratestack_cold_verify_*` 两个全新库，结束后删除）；
  `VERIFY_PG_URL_BASE` 的主机若是 `localhost` / `127.0.0.1` / `::1`，传给容器时自动改写为 docker bridge 网关
  （宿主机 PostgreSQL 供容器访问），宿主机本地服务仍用原始地址。

~~~bash
# SQLite 轮
bash docker/verify/run-cold-round.sh sqlite

# PostgreSQL 轮（密码里的 @、*、& 等字符需按 RFC 3986 百分号编码）
VERIFY_PG_ADMIN_URL='postgres://postgres:<password>@127.0.0.1:5432/postgres' \
VERIFY_PG_URL_BASE='postgres://<user>:<password>@127.0.0.1:5432' \
bash docker/verify/run-cold-round.sh postgres
~~~

容器内步骤（`docker/verify/verify.sh`）：0 断言镜像无 Rust/Cargo/rustup；1 从 `$CRATESTACK_SERVICE_BASE/api/rustup/update` 下载
`rustup-init` 并以 `--default-toolchain none` 安装；2 用 `rustup toolchain install` 与 `rustup target add` 从本机服务安装工具链、组件与目标平台；
3 把 `$CARGO_HOME/config.toml` 的 `crates-io` 替换为本机 sparse registry `$CRATESTACK_SERVICE_BASE/api/cargo/hosted/`；
4 `cargo fetch --locked`；5 `cargo build --workspace --locked --offline`；6 起全新 debug 后端并断言迁移与默认仓库；
7 以 `CRATESTACK_TEST_REQUIRE_DB=1` 跑 `cargo test --workspace --locked --offline --no-fail-fast`。
宿主机服务不覆盖 `server.request_timeout_ms`（保留默认 `30000`），以复现冷缓存首次回源大文件的超时场景。

### 冷启动缓存补录与指定 stable

数据库丢失但 `storage.root` 缓存目录保留（或离线导入到全新服务）时，按以下顺序恢复业务；全部验证命令均可直接复制执行：

1. **缓存补录**：服务以 `deployment.mode = "intranet"` 启动空库后，先执行 `POST /api/local-scans/storage-reconcile`（请求体 `{"dryRun":false}`）。它会扫描 `cargo/` 与 `rustup/dist-cache/`、`rustup/uploads/`，补登记 Cargo 版本/制品、rustup 快照与包文件（精确版本、滚动 channel 与日期化 manifest 分别按 `1.99.0`、`stable`、`stable-YYYY-MM-DD` 身份写入 `requested_version`，日期化 channel 的 `version_key` 同样取日期身份）；部署 mode 为 `intranet` 时 `GET /api/rustup/dist/channel-rust-stable.toml` 仍返回 `404`/`40402`，因为自动恢复滚动通道只针对 `stable`/`beta`/`nightly` 同步快照，手动提升的精确版本快照（`channel = version`、`requestedVersion = 1.99.0`）不会被自动提升。
2. **显式提升 stable**：读取 `GET /api/rustup/snapshots` 获得快照 `id` 与 `syncMode`。对 `syncMode = 2`（SELECTED）的快照执行 `POST /api/rustup/channels/{snapshotId}/promote`，请求体 `{"channel":"stable","scopeKind":1,"description":"cold-reconcile-promote-selected"}`；`scopeKind` 缺省为 `0`（FULL），会校验全部 `available = true` 包文件（包含未下载、未选中的元数据行），未缓存时返回 `409`/`40901`「rustup 快照不完整：…」。`scopeKind = 1` 只校验 `selected = true` 的缓存文件与最小安装闭包并生成 `rustup/channel-scopes/{snapshotId}-<sha256前16位>.toml` 派生清单，随后 `channel-rust-stable.toml` 返回 200。
3. **离线包导入**：无 `channel-pointers` 的 rustup v2 tar 导入时，在 `selection` 中传 `{"promoteChannels":["stable"]}` 可在导入完成后自动提升 stable（响应 `promotedChannels` 列出成功通道）；但若 tar 自身包含 `channel-pointers.jsonl`（导出默认 `includeChannelPointers` 为真），导入会按包内指针落库，此时 `promoteChannels` 因已存在同版本指针而跳过（`promotedChannels = []`），stable 仍指向包内指针。需要「导入后重新提升并保证范围正确」时，导出方应使用 `includeChannelPointers = false`，或导入后再显式调用 promote。
4. **Web 默认提升范围**：快照页与通道页的提升对话框按所选快照 `syncMode` 自动预设范围——`syncMode = 2` 默认「同步选中范围」`scopeKind = 1`，其余默认「完整快照」`scopeKind = 0`，用户仍可手动切换；前端默认值由 `web/src/utils/rustup.ts` 的 `defaultPromoteScopeKind` 计算。

冷启动验证步骤示例（假设服务在 `http://127.0.0.1:18090`）：

~~~bash
curl -sS -X POST http://127.0.0.1:18090/api/local-scans/storage-reconcile \
  -H 'Content-Type: application/json' -d '{"dryRun":false}'
curl -sS -X POST http://127.0.0.1:18090/api/rustup/channels/1/promote \
  -H 'Content-Type: application/json' \
  -d '{"channel":"stable","scopeKind":1,"description":"cold-reconcile-promote-selected"}'
curl -sSI http://127.0.0.1:18090/api/rustup/dist/channel-rust-stable.toml
~~~

注意：`syncMode = 2` 快照若曾对多个 target 误选 `rust` 汇总包，`derive_scope` 只从 `package_name = "rust"` 的包文件推导 `host_triples` 并把 `rust` 从 `components` 剔除，避免补拉为所有目标平台额外选 0 字节的 `rust` 包；若选中范围只有 `rust` 包，则 `components` 回退为 `["rust"]`，避免空数组被解释为不限制组件。该修复在 `crates/cratestack-rustup/src/snapshot_scope.rs` 的 `derive_scope`。

## 常见故障

| 现象 | 排查方向 |
| --- | --- |
| 启动即退出 | 配置解析错误、数据库不可达、存储根不可写 |
| 启动报 `AddrInUse` | 错误信息已给出实际监听地址与配置来源；用 `--port` / `CRATESTACK_SERVER__PORT` 覆盖，Linux 用 `ss -ltnp`、Windows 用 `netstat -ano` 定位占用进程 |
| 配置未生效 | 用 `--print-config` 或启动日志的「配置加载完成 source=…」确认选中哪份文件；`--config` 与 `CRATESTACK_CONFIG` 同时存在时以命令行为准；未写的键取内置默认值，属预期 |
| `/api/health` 503 | 连接池耗尽或数据库宕机 |
| Cargo 拉取 404 | registry 未注册、index 未生成、crate 名称大小写不一致 |
| rustup 更新失败 | dist 缓存缺失、上游不可达、模式为 intranet 但未预置快照 |
| 同步任务卡在 RUNNING | Worker 未启动、文件级租约未释放、上游超时 |
| rustup 大文件下载失败（已下载 0 B、SHA-256 校验失败、504 Gateway Timeout） | 上游链路在大包传输中途被掐断。端点用 readTimeoutMs / downloadIdleTimeoutMs（空闲计时，默认 60000）判定超时，不用 responseTimeoutMs；downloadTotalTimeoutMs 默认为 0（不限制单文件总时长，仅靠 downloadIdleTimeoutMs 的空闲超时兜底）。传输中断时保留 tmp/rustup-download/{taskId}/{runToken}/{fileTaskId}.part 供下次续传，只有长度已对但摘要不符才丢弃重下。持续失败时调大这两个超时、保持或提高 retryCount（默认 1，即每个代理最多尝试 2 次，失败后自动切换到下一个代理），或换用带宽更好的代理仓库 |
| 磁盘持续增长 | 导出未清理、代理缓存未淘汰、孤儿文件未对账 |
| `sampledAt` 长时间不前进 | 后台采样循环停止：进程正在关闭或 `spawn_blocking` 线程池被占满 |

## 日志

- 输出格式由 `[logging].format` 控制：`plain`（默认，纯文本）或 `json`（结构化 JSON，字段至少含 `timestamp`、`level`、`target`、`request_id`、`message`）。该设置同时作用于 stdout 与文件日志，可由 `CRATESTACK_LOGGING__FORMAT` 覆盖。
- 每个请求输出一条访问日志（`tower_http::trace::TraceLayer`，`INFO` 级别），含 `method`、`uri`、`status`、`latency`。
- 请求超过 `server.request_timeout_ms` 时返回 `408` + `40801`，并输出 `warn` 级别日志「请求处理超时」。
- 时间戳与文件日期时区由 `[logging].timezone` 控制，默认 `Asia/Shanghai`（北京时间，UTC+08:00），可由 `CRATESTACK_LOGGING__TIMEZONE` 覆盖；支持 IANA 时区名（自动处理夏令时）、`UTC`、`local` 与固定偏移 `±HH:MM` / `±HHMM`。时间戳输出带偏移的 RFC 3339，文件按配置时区的自然日切分。
- 文件日志与滚动由 `[logging]` 配置段控制，默认写入 `./logs/cratestack-YYYY-MM-DD[.N].log`：单文件超过 `max_file_size`（默认 50MiB）时滚动序号，跨天生成新文件；超过 `archive_after_days`（默认 15 天）的非空日志打包为 `.gz` 并保留原修改时间，空文件不归档；目录总量超过 `max_total_size`（默认 1GiB）时按时间升序删除最旧文件、同刻优先删除压缩包。`file_enabled = false` 可关闭文件日志，`console_enabled`（默认 `true`）控制是否同时输出到 stdout，两者相互独立、可任意组合（容器部署关闭文件日志、只保留 `docker logs` 是常见用法），都为 `false` 时不输出任何日志。stdout 通道保留 ANSI 颜色（`NO_COLOR` 环境变量可关闭），文件通道始终为纯文本（独立的字段格式器 + `with_ansi(false)`）；`GET /api/system/logs/{file_name}` 直接按 UTF-8 有损解码返回，不再做转义剥离。`cleanup_interval_ms`（默认 1 小时）必须在 0 以上。文件日志采用独立后台线程异步写盘：tracing 事件在调用线程上只做格式化并按行入队（有界队列 16384 行，写满时丢弃并计数并记一条 `warn`），写盘、滚动与每批 flush 由 `cratestack-log-writer` 线程完成，不阻塞 async 线程；进程退出前释放全部前端句柄后写线程会把余下缓冲 flush 落盘。字节配置支持自适应单位，详见 [../protocols/config.md](../protocols/config.md)。
- 禁止输出 token、密码、Cookie 原文；敏感字段统一脱敏为 `***`。
