# 部署与运维

## 本文档回答什么

Rust 版的部署模式、进程拓扑、启动检查项与常见故障处置。

## 进程拓扑

| 进程 | 职责 | 是否必需 |
| --- | --- | --- |
| `rsp-server` | HTTP API + 内嵌 Worker（同一进程） | 是 |

当前只有一个进程形态：API 与后台任务（同步、扫描、清理、恢复）都在同一个 `rsp-server`
进程内，入口见 `apps/rsp-server/src/main.rs`（`register_handlers`、`recover_pending` 与各
`spawn_*` 调度器）。**`--worker-only` 拆分模式尚未实现**：命令行只支持 `--host`、
`--port`、`--mode`、`--print-config`、`--version`、`--help`，配置文件另由 `-c` / `--conf` /
`--config` 或 `RSP_CONFIG` 指定（见 [../protocols/config.md](../protocols/config.md)），传入
`--worker-only` 会因未知参数而启动失败。

需要横向扩展时的既定方向是多实例共享同一 PostgreSQL 与同一存储根，存储必须支持跨进程原子
重命名；SQLite 后端不支持跨进程共享（单写者 + 文件锁），任何多进程布局**必须**使用 PostgreSQL。
构建与发行包见 [packaging.md](packaging.md)；在 Nginx 等反向代理后面部署时，先按
[reverse-proxy.md](reverse-proxy.md) 改掉会截断大文件上传的默认值。

## 数据库后端

| 后端 | 适用场景 | 关键约束 |
| --- | --- | --- |
| PostgreSQL | 生产、多进程、高并发同步与发布 | 需 14 及以上版本 |
| SQLite | 单机、内网小规模、开发与评测 | 单进程；`data/rsp.db` 与 `-wal`、`-shm` 必须同目录；备份用 `VACUUM INTO` 或停写后复制 |

后端由 `database.url` 的 scheme 决定（`postgres://` / `sqlite://`），连接参数与方言差异见
[../architecture/database.md](../architecture/database.md)。SQLite 首次启动自动建库并执行
`migrations/sqlite/` 下的迁移，无需预置任何数据库组件。

## 部署模式

见 [../protocols/config.md](../protocols/config.md)。生产默认 `deployment.mode = intranet` 或显式 `mixed`，
禁止在无外网的生产环境使用 `internet`。

## 启动检查清单

1. 配置可解析：确认选中的配置文件（`-c` / `--conf` / `--config` > `RSP_CONFIG` > `config/default.toml`）与
   `RSP_*` 环境变量、命令行覆盖项合并无冲突；可用 `rsp-server --print-config` 打印生效配置
   （口令脱敏）后退出，不启动服务。启动日志会打印实际选中的配置来源。
2. 数据库连通：连接池在 `acquire_timeout` 内取到连接，迁移版本已是最新。
3. 存储根可写：创建 `tmp/` 并做一次写-读-删探针。
4. 目录就绪：`cargo/`、`rustup/`、`imports/`、`exports/`、`tmp/` 存在。
5. 端口可绑定：`server.host:server.port` 未被占用。
6. 模式一致性：`intranet` 下确认在线开关全部为 false。

任一项失败必须启动中止并输出可定位的错误，禁止降级启动。

## 健康检查

- `GET /api/health` 返回进程存活与依赖状态。
- 数据库不可用时返回 `503`，响应体仍使用统一错误模型。
- 不得在该端点做重查询；只做轻量 ping。

## 优雅关闭

- 收到 `SIGTERM` / `Ctrl-C` 后停止接收新请求，并按 `server.shutdown_timeout_ms`（默认 30000）拆分关闭预算：前半段取消后台维护循环并中止任务队列 worker，后半段等待在途请求完成；任一阶段超时则强制退出，避免长连接悬挂。
- 后台维护循环通过取消令牌在下一个周期边界退出；任务队列 worker 被中止，尚未完成的数据库任务由启动时的 `recover_pending` 重新投递，重启后从检查点续跑。
- 正在写入的临时文件保留在 `tmp/`，由启动清理逻辑处理。

## 容量与清理

| 资源 | 控制手段 |
| --- | --- |
| 导出产物 | `export_retention.ttl_ms` + `export_capacity` 三重保护（最小剩余空间、安全系数、并发数） |
| 代理缓存 | `proxy.cache.cleanup_delay_ms` 周期任务：`orphan_retention_ms` 过期淘汰、`max_total_bytes` + `eviction_target_percent` 容量淘汰、孤儿文件回收（`rustup/update-cache/dist/**`、`client-manifests` 与正在下载的路径受保护） |
| 导入暂存 | `import_staging.ttl_ms` |
| 分片上传 | `chunk_upload.session_ttl_ms` |
| 临时文件 | `proxy.cache.tmp_retention_ms`（`tmp/` 内 `upload-` 前缀超过保留期删除） |

磁盘剩余空间低于 `export_capacity.min_free_bytes` 时，导出任务必须拒绝创建并返回明确错误码。

代理下载并发由 `proxy.concurrency` 控制：`cargo` / `rustup` 两个通道各自限额，缺省继承 `max`（默认 64）；单个代理仓库还受端点 `maxConcurrentDownloads` 约束。等待名额被取消时返回 `PROXY_FETCH_INTERRUPTED`。

## 常见故障

| 现象 | 排查方向 |
| --- | --- |
| 启动即退出 | 配置解析错误、数据库不可达、存储根不可写 |
| 启动报 `AddrInUse` | 错误信息已给出实际监听地址与配置来源；用 `--port` / `RSP_SERVER__PORT` 覆盖，用 `ss -ltnp` 定位占用进程 |
| 配置未生效 | 用 `--print-config` 或启动日志的「配置加载完成 source=…」确认选中哪份文件；`--config` 与 `RSP_CONFIG` 同时存在时以命令行为准；未写的键取内置默认值，属预期 |
| `/api/health` 503 | 连接池耗尽或数据库宕机 |
| Cargo 拉取 404 | registry 未注册、index 未生成、crate 名称大小写不一致 |
| rustup 更新失败 | dist 缓存缺失、上游不可达、模式为 intranet 但未预置快照 |
| 同步任务卡在 RUNNING | Worker 未启动、文件级租约未释放、上游超时 |
| 磁盘持续增长 | 导出未清理、代理缓存未淘汰、孤儿文件未对账 |

## 日志

- 输出格式由 `[logging].format` 控制：`plain`（默认，纯文本，便于人工阅读）或 `json`（结构化 JSON，便于采集平台解析，字段至少含 `timestamp`、`level`、`target`、`request_id`、`message`）。该设置同时作用于 stdout 与文件日志，可由 `RSP_LOGGING__FORMAT` 覆盖。
- 每个请求输出一条访问日志（`tower_http::trace::TraceLayer`，`INFO` 级别），含 `method`、`uri`、`status`、`latency`。
- 请求超过 `server.request_timeout_ms` 时返回 `408` + `REQUEST_TIMEOUT`，并输出 `warn` 级别日志「请求处理超时」。
- 时间戳与文件日期时区由 `[logging].timezone` 控制，默认 `Asia/Shanghai`（北京时间，UTC+08:00），可由 `RSP_LOGGING__TIMEZONE` 覆盖；支持 IANA 时区名（自动处理夏令时）、`UTC`、`local` 与固定偏移 `±HH:MM` / `±HHMM`。时间戳输出带偏移的 RFC 3339，文件按配置时区的自然日切分。
- 文件日志与滚动由 `[logging]` 配置段控制，默认写入 `./logs/rsp-YYYY-MM-DD[.N].log`：单文件超过 `max_file_size`（默认 50MiB）时滚动序号，跨天生成新文件；超过 `archive_after_days`（默认 15 天）的非空日志打包为 `.gz` 并保留原修改时间，空文件不归档；目录总量超过 `max_total_size`（默认 1GiB）时按时间升序删除最旧文件、同刻优先删除压缩包。`file_enabled = false` 可关闭文件日志，`console_enabled`（默认 `true`）控制是否同时输出到 stdout，两者相互独立、可任意组合（容器部署关闭文件日志、只保留 `docker logs` 是常见用法），都为 `false` 时不输出任何日志。stdout 通道保留 ANSI 颜色（`NO_COLOR` 环境变量可关闭），文件通道始终为纯文本；`GET /api/system/logs/{file_name}` 读取时会再剥离一次 ANSI 转义，兼容早期版本写入的历史文件。`cleanup_interval_ms`（默认 1 小时）必须在 0 以上。字节配置支持自适应单位，详见 [../protocols/config.md](../protocols/config.md)。
- 禁止输出 token、密码、Cookie 原文。
- 敏感字段统一脱敏为 `***`。
