# 配置项

## 本文档回答什么

Rust 版配置结构、键名、默认值、校验规则与部署模式语义。

## 为什么是单一配置结构

全部配置集中在 `cratestack-config` 的 `Config` 结构体，TOML 表达、键名 snake_case，不再有多份环境 profile 文件。单一结构体可在启动期一次性 `normalize` + `validate`，任何非法值都让进程立即失败，避免「配置存在但从未生效」直到请求路径才暴露；部署模式收敛为 `deployment.mode` 一个键，`intranet` 硬边界由加载后的代码强制，不依赖运维逐个关闭开关。

## 加载顺序

1. 内置默认值（`Config::default()`）。
2. 外部配置文件：`-c` / `--config <路径>` > `CRATESTACK_CONFIG=<路径>` > 相对进程工作目录的 `config/default.toml`；三者只取一份，不做整文件合并。
3. 环境变量覆盖：前缀 `CRATESTACK_`，`__` 表示层级（如 `CRATESTACK_SERVER__PORT=9090`），只覆盖「可用环境变量清单」中列出的 144 个键，其余键写环境变量会被静默忽略。
4. 命令行覆盖（`--host`、`--port`、`--mode`）。

后者覆盖前者；同一键在命令行与环境变量同时给出时以命令行为准。`-c` / `CRATESTACK_CONFIG` 指定的路径不存在时启动失败；默认路径不存在时静默回退内置默认值。启动日志与 `--print-config` 打印实际来源（如 `环境变量 CRATESTACK_CONFIG=/etc/cratestack/config.toml`）。外部配置文件是部分配置：只写要改的键，未出现的键取内置默认值，合并按层级递归进行；已知键写错类型或字段名拼错会因 `deny_unknown_fields` 启动失败。示例：

~~~toml
[server]
port = 18111

[database]
max_connections = 33
~~~

命令行参数由 `apps/cratestack-server/src/cli.rs` 用 clap derive 定义，`--key value` 与 `--key=value` 等价：

| 参数 | 取值 | 作用 |
| --- | --- | --- |
| `-c`、`--config <路径>` | 文件路径 | 指定外部配置文件，替代默认路径；路径必须存在，文件可只写部分键 |
| `--host <地址>` | IPv4 / IPv6 / 主机名 | 覆盖 `server.host` |
| `--port <端口>` | 1-65535 | 覆盖 `server.port` |
| `--mode <模式>` | `auto` / `intranet` / `internet` / `mixed` | 覆盖 `deployment.mode` |
| `--print-config` | 无 | 打印生效配置（TOML，口令字段替换为 `***`）后退出，不启动服务 |
| `--version`、`-V` | 无 | 打印 `cratestack-server <版本>` 后退出 |
| `--help`、`-h` | 无 | 打印用法后退出 |

退出码：`--help` / `--version` 返回 0（标准输出）；未知参数、缺少取值、取值非法（如 `--port 0`、`--mode offline`）返回 2（标准错误，附用法）；配置加载或校验失败、端口被占用返回 1（标准错误，附配置来源）。加载失败必须启动即退出，禁止带病启动。启动失败示例：

~~~text
监听 0.0.0.0:8080 失败：端口已被占用
配置来源：config/default.toml（默认路径）+ CRATESTACK_ 环境变量
可用 --port <端口> 或 CRATESTACK_SERVER__PORT=<端口> 覆盖，也可用 --host 换绑地址
排查占用进程：ss -ltnp 'sport = :8080'
指定外部配置文件：-c <路径> 或 CRATESTACK_CONFIG=<路径>
~~~

Windows 上最后一条提示替换为 `netstat -ano | findstr :8080`，并附带 PowerShell `Get-NetTCPConnection -LocalPort 8080 | Select-Object OwningProcess`。

## 可用环境变量清单

环境变量覆盖由 `crates/cratestack-config/src/loader/env.rs` 的 `apply_env` 显式实现：描述表（环境变量名、目标字段、解析函数）逐条登记要覆盖的键，统一由泛型 `apply_env_value` 完成「取环境变量 → 去除首尾空白并判空 → 解析 → 赋值」。**只覆盖下表中的 144 个键**（`apply_env` 中登记的环境变量名去重计数，与下表一一对应）；未列出的配置键（例如 `proxy.presets.external_path`、`rustup_release_sync.bundled_catalog_path`、`cargo.auth.update_last_used_time`、`cargo.auth.verbose_error`）只能通过配置文件修改，写成环境变量会被静默忽略。值为空白字符串时按未设置处理，数字/布尔解析失败启动即退出，错误信息包含完整环境变量名与实际取值。

| 配置段 | 环境变量 |
| --- | --- |
| `server`（HTTP 服务） | `CRATESTACK_SERVER__HOST` · `CRATESTACK_SERVER__PORT` · `CRATESTACK_SERVER__PUBLIC_BASE_URL` · `CRATESTACK_SERVER__REQUEST_BODY_LIMIT_BYTES` · `CRATESTACK_SERVER__REQUEST_TIMEOUT_MS` · `CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS` · `CRATESTACK_SERVER__FORWARD_HEADERS` · `CRATESTACK_SERVER__SHUTDOWN_TIMEOUT_MS` · `CRATESTACK_SERVER__EMBED_WEB` |
| `search`（检索） | `CRATESTACK_SEARCH__CACHE_MAX_ENTRIES` |
| `metrics`（主机指标） | `CRATESTACK_METRICS__SAMPLE_INTERVAL_MS` |
| `logging`（日志） | `CRATESTACK_LOGGING__FILE_ENABLED` · `CRATESTACK_LOGGING__CONSOLE_ENABLED` · `CRATESTACK_LOGGING__FORMAT` · `CRATESTACK_LOGGING__TIMEZONE` · `CRATESTACK_LOGGING__DIRECTORY` · `CRATESTACK_LOGGING__MAX_FILE_SIZE` · `CRATESTACK_LOGGING__ARCHIVE_AFTER_DAYS` · `CRATESTACK_LOGGING__MAX_TOTAL_SIZE` · `CRATESTACK_LOGGING__CLEANUP_INTERVAL_MS` |
| `database`（数据库） | `CRATESTACK_DATABASE__URL` · `CRATESTACK_DATABASE__USERNAME` · `CRATESTACK_DATABASE__PASSWORD` · `CRATESTACK_DATABASE__MAX_CONNECTIONS` · `CRATESTACK_DATABASE__MIN_CONNECTIONS` · `CRATESTACK_DATABASE__ACQUIRE_TIMEOUT_MS` |
| `storage`（存储） | `CRATESTACK_STORAGE__ROOT` · `CRATESTACK_STORAGE__USAGE_CACHE_TTL_MS` |
| `deployment`（部署模式） | `CRATESTACK_DEPLOYMENT__MODE` · `CRATESTACK_DEPLOYMENT__OFFLINE_LOCK` · `CRATESTACK_DEPLOYMENT__DIRECT_UPLOAD_ENABLED` · `CRATESTACK_DEPLOYMENT__ONLINE_RUSTUP_ENABLED` · `CRATESTACK_DEPLOYMENT__CARGO_PROXY_FETCH_ENABLED` · `CRATESTACK_DEPLOYMENT__NETWORK_PROBE_ENABLED` · `CRATESTACK_DEPLOYMENT__PROBE_TIMEOUT_MS` · `CRATESTACK_DEPLOYMENT__PROBE_CACHE_TTL_MS` |
| `admin`（管理端鉴权） | `CRATESTACK_ADMIN__AUTH__ENABLED` · `CRATESTACK_ADMIN__AUTH__USERNAME` · `CRATESTACK_ADMIN__AUTH__PASSWORD` · `CRATESTACK_ADMIN__AUTH__USERS` · `CRATESTACK_ADMIN__AUTH__COOKIE_NAME` · `CRATESTACK_ADMIN__AUTH__SESSION_SECRET` · `CRATESTACK_ADMIN__AUTH__SESSION_TTL_MS` · `CRATESTACK_ADMIN__AUTH__COOKIE_SECURE` · `CRATESTACK_ADMIN__AUTH__VERBOSE_ERROR` |
| `cargo`（Cargo 域） | `CRATESTACK_CARGO__AUTH__ENABLED` · `CRATESTACK_CARGO__AUTH__LOGIN_URL` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_ENABLED` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_MAX_BYTES` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_FIRST` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_WAIT_MS` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_ENABLED` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_MIN_MINUTES` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_FILTER_ENABLED` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_ALLOWED` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_EXEMPT_CRATES` · `CRATESTACK_CARGO__IMPORT__ALLOW_PARTIAL` · `CRATESTACK_CARGO__IMPORT__BATCH_SIZE` |
| `webhook`（Webhook） | `CRATESTACK_WEBHOOK__ENABLED` · `CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS` · `CRATESTACK_WEBHOOK__TIMEOUT_MS` · `CRATESTACK_WEBHOOK__MAX_ATTEMPTS` · `CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS` · `CRATESTACK_WEBHOOK__DELIVERY_RETENTION_MS` |
| `proxy`（上游代理与缓存） | `CRATESTACK_PROXY__CONCURRENCY__MAX` · `CRATESTACK_PROXY__CONCURRENCY__CARGO` · `CRATESTACK_PROXY__CONCURRENCY__RUSTUP` · `CRATESTACK_PROXY__CONCURRENCY__ACQUIRE_TIMEOUT_MS` · `CRATESTACK_PROXY__FETCH__ENDPOINT_PLAN_CACHE_TTL_MS` · `CRATESTACK_PROXY__FETCH__HEDGE_ENABLED` · `CRATESTACK_PROXY__FETCH__HEDGE_DELAY_MS` · `CRATESTACK_PROXY__CARGO__UPSTREAM_INDEX` · `CRATESTACK_PROXY__CARGO__UPSTREAM_CRATES` · `CRATESTACK_PROXY__RUSTUP__DIST_SERVER` · `CRATESTACK_PROXY__RUSTUP__UPDATE_ROOT` · `CRATESTACK_PROXY__CACHE__CARGO_INDEX_TTL_MS` · `CRATESTACK_PROXY__CACHE__CARGO_INDEX_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__GENERIC_TTL_MS` · `CRATESTACK_PROXY__CACHE__GENERIC_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__CLEANUP_DELAY_MS` · `CRATESTACK_PROXY__CACHE__EXPIRED_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__ORPHAN_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__TMP_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__MAX_TOTAL_BYTES` · `CRATESTACK_PROXY__CACHE__EVICTION_TARGET_PERCENT` · `CRATESTACK_PROXY__CACHE__MAX_TEXT_BYTES` · `CRATESTACK_PROXY__CACHE__LAST_ACCESS_UPDATE_INTERVAL_MS` · `CRATESTACK_PROXY__CACHE__STALE_WHILE_REVALIDATE` · `CRATESTACK_PROXY__CACHE__SWR_MAX_CONCURRENCY` · `CRATESTACK_PROXY__CACHE__SWR_QUEUE_CAPACITY` · `CRATESTACK_PROXY__HEALTH__ENABLED` · `CRATESTACK_PROXY__HEALTH__FAILURE_THRESHOLD` · `CRATESTACK_PROXY__HEALTH__COOLDOWN_MS` · `CRATESTACK_PROXY__HEALTH__PROBE_INTERVAL_MS` · `CRATESTACK_PROXY__HEALTH__EWMA_ALPHA` · `CRATESTACK_PROXY__HEALTH__NOT_FOUND_TTL_MS` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_MIN_BYTES_PER_SECOND` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_WINDOW_MS` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_INITIAL_WINDOW_MS` · `CRATESTACK_PROXY__RUSTUP__CLIENT_DIST_SERVER` |
| `chunk_upload`（分片上传） | `CRATESTACK_CHUNK_UPLOAD__SESSION_TTL_MS` · `CRATESTACK_CHUNK_UPLOAD__CLEANUP_DELAY_MS` · `CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE` · `CRATESTACK_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS` |
| `export_retention`（导出保留） | `CRATESTACK_EXPORT_RETENTION__TTL_MS` · `CRATESTACK_EXPORT_RETENTION__CLEANUP_DELAY_MS` · `CRATESTACK_EXPORT_RETENTION__MAX_TOTAL_BYTES` |
| `export_capacity`（导出容量） | `CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES` · `CRATESTACK_EXPORT_CAPACITY__SAFETY_FACTOR` · `CRATESTACK_EXPORT_CAPACITY__MAX_CONCURRENT_JOBS` |
| `import_staging`（导入暂存） | `CRATESTACK_IMPORT_STAGING__TTL_MS` · `CRATESTACK_IMPORT_STAGING__CLEANUP_DELAY_MS` |
| `import_capacity`（导入容量） | `CRATESTACK_IMPORT_CAPACITY__ENABLED` · `CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES` · `CRATESTACK_IMPORT_CAPACITY__SAFETY_FACTOR` |
| `job_queue`（任务队列） | `CRATESTACK_JOB_QUEUE__ENABLED` · `CRATESTACK_JOB_QUEUE__WORKER_COUNT` · `CRATESTACK_JOB_QUEUE__QUEUE_CAPACITY` · `CRATESTACK_JOB_QUEUE__RETRY_COUNT` · `CRATESTACK_JOB_QUEUE__RETRY_BACKOFF_MS` · `CRATESTACK_JOB_QUEUE__LEASE_TTL_MS` · `CRATESTACK_JOB_QUEUE__RECOVER_PENDING_ON_STARTUP` · `CRATESTACK_JOB_QUEUE__RECOVER_LOOKBACK_MS` |
| `local_scan`（本地扫描） | `CRATESTACK_LOCAL_SCAN__ENABLED` · `CRATESTACK_LOCAL_SCAN__SYNC_REQUEST_TIMEOUT_MS` · `CRATESTACK_LOCAL_SCAN__IMPORT_INBOX_ROOT` · `CRATESTACK_LOCAL_SCAN__FIXED_DELAY_MS` · `CRATESTACK_LOCAL_SCAN__STABLE_QUIET_PERIOD_MS` · `CRATESTACK_LOCAL_SCAN__MAX_FILES_PER_RUN` · `CRATESTACK_LOCAL_SCAN__LEASE_TTL_MS` · `CRATESTACK_LOCAL_SCAN__BATCH_UPDATE_SIZE` |
| `rustup_download`（rustup 下载） | `CRATESTACK_RUSTUP_DOWNLOAD__MAX_CONCURRENT_DOWNLOADS` |
| `rustup_sync`（rustup 同步统计） | `CRATESTACK_RUSTUP_SYNC__COUNTER_REFRESH_DELAY_MS` |
| `rustup_release_sync`（rustup 版本目录同步） | `CRATESTACK_RUSTUP_RELEASE_SYNC__ENABLED` · `CRATESTACK_RUSTUP_RELEASE_SYNC__OFFICIAL_RELEASES_URL` · `CRATESTACK_RUSTUP_RELEASE_SYNC__FIXED_DELAY_MS` · `CRATESTACK_RUSTUP_RELEASE_SYNC__INITIAL_DELAY_MS` · `CRATESTACK_RUSTUP_RELEASE_SYNC__BUNDLED_FALLBACK_ENABLED` |

## 顶层结构

全量键的默认值与注释见 `config/default.toml`（权威样例；英文注释镜像见 `config/default.en.toml`，键与默认值完全一致）；以下为结构骨架与容易误读的默认值。调参前先看「校验与运行语义」：多数非法值启动即失败，而不是运行期降级。

~~~toml
[server]
host = "0.0.0.0"                      # 可选 0.0.0.0 / 127.0.0.1 / 具体 IP
port = 8080                         # 1..=65535（0 启动失败）
# public_base_url = "http://localhost:8080"   # 默认 null；可选合法 HTTP(S) URL
request_body_limit_bytes = 8589934592   # 8 GiB
forward_headers = true
shutdown_timeout_ms = 30000    # 优雅关闭总预算（前半段后台任务，后半段在途请求）
request_timeout_ms = 30000     # 单请求最长处理时间，0 表示不限制
embed_web = true               # 是否由后端托管编译期内嵌的 Web 管理端
[server.cors]
allowed_origins = []           # 默认空（不启用 CORS）；生产必须显式列出来源
[logging]
# 文件日志与 stdout 是两条独立通道，可任意组合；都为 false 时静默。
# 字节大小支持 B/KiB/MiB/GiB/TiB（1024）与 KB/MB/GB/TB（1000），0 表示不限制。
file_enabled = true
console_enabled = true
format = "plain"
timezone = "Asia/Shanghai"
directory = "./logs"
max_file_size = "50MiB"       # 单文件大小上限，0 不限制
archive_after_days = 15       # 超过天数打包为 .gz；0 不压缩
max_total_size = "1GiB"       # 目录下日志总量上限，0 不限制
cleanup_interval_ms = 3600000 # 归档与清理周期，必须大于 0
[database]
# 默认 SQLite（本地单文件，开箱即可启动）或 PostgreSQL；后端由 URL scheme 决定，见 docs/architecture/database.md
url = "sqlite://data/cratestack.db"
# url = "postgres://cratestack:cratestack@localhost:5432/cratestack"
# username = "cratestack"   # 可选外置账号，留空沿用 url userinfo；仅 postgres
# password = "s3cret"
max_connections = 8       # SQLite 默认 4 到 8；PostgreSQL 建议 20
min_connections = 1       # SQLite 下强制规整为 1；PostgreSQL 建议 8
acquire_timeout_ms = 3000
[storage]
root = "./data"
fsync = false
usage_cache_ttl_ms = 60000    # 存储占用快照（fast/深度）与仪表盘存储字节聚合的缓存，0 表示每次都重新计算
[deployment]
mode = "auto"                 # auto | intranet | internet | mixed
offline_lock = false             # true 时不做任何探测、三项能力全关；与 mode = "intranet" 相互独立
direct_upload_enabled = true
online_rustup_enabled = true
cargo_proxy_fetch_enabled = true
network_probe_enabled = true
probe_timeout_ms = 2000
probe_cache_ttl_ms = 300000
[admin.auth]
enabled = false
username = ""            # 超级用户名，建议用 CRATESTACK_ADMIN__AUTH__USERNAME 注入
password = ""            # 超级用户口令，建议用 CRATESTACK_ADMIN__AUTH__PASSWORD 注入
users = []               # [{ username, password, role }]，role 取 SUPER_ADMIN/OPERATOR/VIEWER
cookie_name = "cratestack_admin"
session_secret = ""            # 会话签名密钥：启用认证时至少 32 字节，独立于登录口令，建议用 CRATESTACK_ADMIN__AUTH__SESSION_SECRET 注入
session_ttl_ms = 43200000     # 12h
cookie_secure = false
verbose_error = false
[cargo.auth]
enabled = false
login_url = ""
update_last_used_time = true
verbose_error = false
[cargo.import]
allow_partial = true
batch_size = 100
[cargo.merge]
proxy_index_enabled = true
proxy_index_max_bytes = 8388608
proxy_index_local_first = true
proxy_index_local_wait_ms = 400
[cargo.governance]
release_age_enabled = false
release_age_min_minutes = 1440
release_age_exempt_crates = []
license_filter_enabled = false
license_allowed = []
license_unknown_policy = "deny"
license_exempt_crates = []
[local_scan]
enabled = false
sync_request_timeout_ms = 1800000
import_inbox_root = ""
fixed_delay_ms = 3600000
stable_quiet_period_ms = 3000
max_files_per_run = -1        # -1 表示不限
lease_ttl_ms = 86400000
sha256_parallelism = 4
sha256_mtime_cache_enabled = true
batch_update_size = 500
[search]
cache_max_entries = 512
[metrics]
sample_interval_ms = 5000
[rustup_release_sync]
enabled = false
official_releases_url = "https://blog.rust-lang.org/releases/"
fixed_delay_ms = 43200000
initial_delay_ms = 60000
bundled_fallback_enabled = true
bundled_catalog_path = "rustup/bundled-release-versions.json"
[rustup_download]
max_concurrent_downloads = 12
[rustup_sync]
counter_refresh_delay_ms = 2000
# 代理镜像预设：外部 TOML 文件存在时整体替换编译期内置预设。
[proxy.presets]
external_path = "config/proxy-upstream-presets.toml"
[proxy.concurrency]
max = 128
# cargo / rustup 缺省继承 max，不写即为 128
# cargo = 128
# rustup = 128
# 等待下载并发名额的整体超时，默认 30000，0 回退 30000
acquire_timeout_ms = 30000
[proxy.cargo]
upstream_index = "https://rsproxy.cn/index/"
upstream_crates = "https://rsproxy.cn/api/v1/crates"
[proxy.rustup]
dist_server = "https://rsproxy.cn"
update_root = "https://rsproxy.cn/rustup"
client_dist_server = ""
[proxy.fetch]
endpoint_plan_cache_ttl_ms = 20000
hedge_enabled = true
hedge_delay_ms = 400
[proxy.cache]
cargo_index_ttl_ms = 1800000
cargo_index_stale_ttl_ms = 3600000
rustup_manifest_ttl_ms = 300000
rustup_manifest_stale_ttl_ms = 3600000
rustup_update_ttl_ms = 1800000
rustup_update_stale_ttl_ms = 86400000
generic_ttl_ms = 300000
generic_stale_ttl_ms = 3600000
cleanup_delay_ms = 3600000
expired_retention_ms = 2592000000   # 正常缓存条目自最后访问起的保留期
orphan_retention_ms = 2592000000    # 孤儿缓存文件保留期
tmp_retention_ms = 86400000
max_total_bytes = 0           # 0 表示不限制
eviction_target_percent = 90
max_text_bytes = 16777216
last_access_update_interval_ms = 600000
stale_while_revalidate = true
swr_max_concurrency = 64
swr_queue_capacity = 512
[proxy.health]
enabled = true
failure_threshold = 3
cooldown_ms = 30000
probe_interval_ms = 30000
ewma_alpha = 0.3
not_found_ttl_ms = 300000
slow_source_min_bytes_per_second = 32768
slow_source_window_ms = 30000
slow_source_initial_window_ms = 10000
[export_retention]
ttl_ms = 604800000
cleanup_delay_ms = 3600000
max_total_bytes = 0
[export_capacity]
min_free_bytes = 10737418240
safety_factor = 1.2
max_concurrent_jobs = 1
[import_staging]
ttl_ms = 86400000
cleanup_delay_ms = 3600000
[import_capacity]
enabled = true
min_free_bytes = 0
safety_factor = 3.0
[job_queue]
enabled = true
worker_count = 4
queue_capacity = 1024
retry_count = 1
retry_backoff_ms = 5000
lease_ttl_ms = 300000
recover_pending_on_startup = true
recover_lookback_ms = 86400000
[chunk_upload]
session_ttl_ms = 86400000
cleanup_delay_ms = 900000
default_chunk_size = 67108864
request_timeout_ms = 300000
[webhook]
enabled = true
dispatch_delay_ms = 5000
timeout_ms = 10000
max_attempts = 5
retry_backoff_ms = 30000
delivery_retention_ms = 2592000000   # 终态投递保留 30 天，0 不清理
~~~

## 校验与运行语义

- **server / CORS / Web**：`server.request_timeout_ms`（默认 30000，0 不限制）是管理端请求的统一超时预算，但 `/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**`、`/api/local-scans/**`、`/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/metadata-check`、`/api/cargo/**` 九个前缀被排除，其余同步导出/大包导入端点仍受约束（大仓库导出或 4 GiB 单卷导入应调大如 600000 或设 0，大包优先用 `POST /api/cargo-repositories/export-tasks` / `POST /api/rustup/export-tasks`）。前五个上传前缀（含 `/api/cargo/**`）改由 `chunk_upload.request_timeout_ms` 单独计时（默认 300000，0 不限制）；`/api/local-scans/**` 由 `local_scan.sync_request_timeout_ms` 单独计时（默认 1800000，0 不限制；超时返回 `408` + `40801`，更长的收件箱扫描与存储对账用 `POST /api/local-scans/tasks`）；`/api/rustup/dist/**`、`/api/rustup/update/**` 由代理自身的 `read_timeout` 与 `download_total_timeout_ms` 兜底（冷缓存 rustc 约 84 MiB、rustup-init 约 21 MiB、crate 最大 256 MiB，避免首次工具链安装返回 `408` + `40801`）；`/api/rustup/metadata-check` 不叠加全局超时，单个探测受端点 `connect_timeout_ms`、读取空闲超时与 `response_timeout_ms`（与 `read_timeout_ms` 取较小值，默认 30000）约束总时长，结果按候选代理顺序返回。五个上传前缀同时把请求体上限放开到 `server.request_body_limit_bytes`（默认 8589934592，不受 axum 默认 2 MiB 限制）；`/api/cargo/**` 发布端点按 Cargo 协议单独限制为元数据 1 MiB + crate 256 MiB + 8 字节（原因：64 MiB 分片在 18 Mbps 链路上需传满 30 秒，rustup 单卷可达数 GiB）。
- **server / Web / CORS**：`server.embed_web`（默认 `true`）决定是否注册内嵌 Web 静态路由：true 时提供 `/`、`/assets/**` 与单页应用回退（`/api/**`、`/swagger-ui/**` 不回退），产物由 `crates/cratestack-api/build.rs` 在编译期打进二进制；false 时这些路由不注册，根路径回到统一 JSON 404，前端需另用静态服务器。关闭前须确认二进制确有前端产物（构建顺序见 [../operations/packaging.md](../operations/packaging.md)）。`server.cors.allowed_origins` 默认空数组表示不启用 CORS；每项必须是 `http://` 或 `https://` 开头的完整来源（如 `https://repo.example.com`），`*` 与缺少协议的写法启动即失败；生产必须显式白名单，禁止 `CorsLayer::permissive()`；环境变量 `CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS` 用英文逗号分隔。中间件顺序 requestId → 访问日志 → CORS → 认证 → 路由，见 `docs/protocols/http.md`。
- **server.shutdown_timeout_ms**（默认 30000）：收到 `SIGTERM` / `Ctrl-C` 后先用一半时间并行取消后台维护循环并优雅关闭任务队列（等待在途任务完成，超时后把本进程持有的 `Running` 任务退回 `Pending` 并清空租约/持有者），再用剩下的一半等待在途请求；任一阶段超时则强制退出。后台任务在周期边界检查取消令牌；队列任务与 `rustup_sync_task` 未完成任务由启动恢复流程重新投递。
- **logging**：`max_file_size` / `max_total_size` 支持自适应单位（裸数字为字节，`KiB/MiB/GiB/TiB` 按 1024，`KB/MB/GB/TB` 按 1000，支持小数如 `1.5GiB`，非法值启动失败，0 不限制）。文件命名 `cratestack-YYYY-MM-DD[.N].log`，跨天归零序号；当天达上限递增序号滚动，不切分单条日志。`archive_after_days = 0` 不压缩，否则超过天数且非空文件压缩为 `.gz` 并保留原修改时间，空文件删除；压缩先写同目录临时文件再原子重命名，失败清理临时文件，已存在同名 `.gz` 时跳过；写入文件与当日最大序号未压缩日志（未显式传活跃路径时）被维护任务保护。`max_total_size` 超出按修改时间升序删除最久日志，同刻优先删 `.gz`，当前写入文件始终跳过。`cleanup_interval_ms` 必须大于 0；压缩/清理用 `spawn_blocking` 周期执行，不阻塞请求线程；`file_enabled = false` 时不创建目录、不启动后台任务。文件通道由独立 `cratestack-log-writer` 线程异步写盘：tracing 事件在调用线程格式化后按行入有界队列（16384 行，满时丢弃该条并计数，不阻塞调用线程），写盘、滚动与每批 flush 由该线程完成。`console_enabled` 控制 stdout 通道，与 `file_enabled` 独立（容器可只留 stdout，两个都为 false 则不输出）。stdout 按终端能力输出 ANSI 颜色（`NO_COLOR` 可关闭），文件通道始终纯文本且持有独立字段格式器。`logging.format` 只接受 `plain`（默认）或 `json`（忽略大小写与前后空白，非法值启动失败，同时作用于 stdout 与文件）。`logging.timezone` 默认 `Asia/Shanghai`（UTC+08:00），支持 IANA 时区名、`UTC`/`utc`、`local`（主机本地）、固定偏移 `+HH:MM`/`-HH:MM`/`+HHMM`/`-HHMM`（`-23:59` ~ `+23:59`）；空字符串等价 `local`，非法时区或偏移启动失败；时间戳为带偏移的 RFC 3339（如 `2026-11-30T23:02:55+08:00`），文件切片与过期归档以该时区「当天」为准。
- **database**：`database.url` scheme 必须是 `postgres`、`sqlite` 之一，否则启动失败（`database.url 的 scheme 不受支持`）；`database.max_connections` 默认 8（SQLite 单文件后端建议 4 到 8，PostgreSQL 多实例或高并发建议 20），`database.min_connections` 默认 1（SQLite 在连接阶段强制规整为 1，PostgreSQL 可设为 8），`acquire_timeout_ms` 同时作为 SQLite 的 `busy_timeout`，SQLite URL 中的 `\` 统一转为 `/`（Windows 可写 `sqlite://C:/data/cratestack.db`）。方言细节见 [../architecture/database.md](../architecture/database.md)。`database.username` / `database.password` 是可选的**外置账号**（便于环境变量或密钥注入，避免口令出现在配置文件与 `--print-config` 输出）：按 RFC 3986 userinfo 规则做百分号编码后合并进 `url`，`@`、`:`、`/`、`#`、`?`、空格、字面量 `%` 无需手工转义；非空时覆盖 `url` 内联账号，空白按未设置处理；只对 `postgres` 生效，写在 `sqlite:` 上启动失败（`database.url 的 scheme \`sqlite\` 不支持 database.username / database.password，账号只能写在 url 里`），`url` 无法解析为连接串时启动失败（`database.url 无法解析为连接串`）。`--print-config` 渲染时 `database.password` 一律替换为 `***`。
- **storage**：`storage.usage_cache_ttl_ms` 默认 60000（毫秒），0 表示每次都重新计算，作用于两类进程内快照（互不覆盖）：`GET /api/system/storage` 的低 IO 快照（缺省）与深度扫描快照（`scan=true`）各持独立缓存（低 IO 为一次 `statvfs` + 一条聚合 SQL；深度扫描全量遍历 `data/`），命中时 `cached` 为 `true`、`durationMs` 与 `scannedAt` 仍是上次真实统计值，`refresh=true` 强制重算并刷新当前模式缓存；`GET /api/dashboard` 的 `storageBytes` 对 `artifact`、`crate_version`、`rustup_package_file`、`proxy_cache_entry` 四表 `UNION ALL` 后按 `storage_path` 去重求和，按同一有效期缓存（命中时无额外标志，只保证数值在有效期内不变）。
- **deployment**：`mode` 的开关矩阵与硬边界见 [../architecture/overview.md](../architecture/overview.md#部署模式)。`intranet` 是硬边界：即使单项配置为 true，也必须把 `direct_upload_enabled`、`online_rustup_enabled`、`cargo_proxy_fetch_enabled`、`network_probe_enabled` 强制为 false，`offline_lock` 不受影响；模式切换只能重启，禁止运行期热切换。`direct_upload_enabled` 只约束 `PUT /api/cargo/{registry}/api/v1/crates/new`（关闭时返回 400 `40002`），离线包导入（`/api/repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`）与本地扫描（`/api/local-scans/**`）不受约束。`deployment.probe_timeout_ms` 默认 2000（0 回退 5000），多目标并发探测，总耗时取决于最慢目标；auto 模式额外把 `rustup_release_sync.official_releases_url` 作为探测目标。`deployment.probe_cache_ttl_ms` 默认 300000，0 表示每次重新判定；过期后接口先返回上一轮结果、后台异步刷新（stale-while-revalidate），刷新登记由 RAII 守卫在任务结束/取消/panic 时注销；启动时立即预热一次并每 `probe_cache_ttl_ms / 2`（最小 10000 毫秒）刷新一次。缓存键包含部署与代理上游配置指纹、`rustup_release_sync.official_releases_url` 与缓存失效代数；代理仓库、绑定或仓库配置变更推进代数并清空缓存，旧代数在途刷新结果不会污染新读取；读取已启用代理仓库失败时不走配置兜底探测，按未知环境处理。`auto` 在未启用 `network_probe_enabled` 或没有可探测上游时落到 `unknown`（环境 code 0），与 `intranet` 同样按内网安全策略关闭直传与外联；全部可达为 `internet`，部分可达为 `mixed`。
- **admin.auth / cargo.auth**：`admin.auth.enabled = true` 时必须至少配置一种凭据（超级用户或账号列表），否则启动失败；`session_secret` 启用时必填且至少 32 字节；`users` 中用户名（含超级用户）不得重复，`role` 取 `SUPER_ADMIN`/`OPERATOR`/`VIEWER`。`admin.auth.verbose_error` 与 `cargo.auth.verbose_error` 默认均 `false`（认证失败不返回详细原因）。`cargo.auth.enabled = true` 时 Cargo 客户端请求必须携带 `Authorization` token，失败按 `docs/protocols/http.md` 的 Cargo 错误格式返回并附 `WWW-Authenticate: Cargo login_url="{login_url}"`；`update_last_used_time` 默认 true。`server.public_base_url` 默认 null，可选合法 HTTP(S) URL。
- **cargo.import / cargo.merge**：`cargo.import.batch_size` 必须大于 0；`cargo.merge.proxy_index_max_bytes` 为 0 时回退 `8388608`（8 MiB）。`cargo.merge.proxy_index_local_first`（默认 true）在本地已有版本时后台启动上游读取，最多等待 `cargo.merge.proxy_index_local_wait_ms`（默认 400，0 表示不等待）；等待期间上游返回则正常合并，超时/失败/异常先返回本地索引，后台继续刷新代理缓存，后续请求命中更新缓存；本地没有版本时仍同步读上游并向上传播错误。首次经由代理下载的 crate 缓存落盘后立即返回客户端，领域表登记由后台任务执行，按 `registry:crate:version` 去重并最多重试 3 次（退避 200/400 毫秒），成功后清除缓存元数据领域登记标记并失效 Cargo 检索与索引缓存。
- **cargo.governance**：`cargo.governance.release_age_enabled = true` 时只丢弃上游代理索引中 `pubtime` 距当前不足 `release_age_min_minutes` 的版本行，本地发布与已缓存的代理制品不受影响；上游行缺少 `pubtime` 或无法按 RFC 3339 解析时一律放行（记 `warn` 日志）；`release_age_exempt_crates` 名称按小写归一化后匹配，空项忽略；该开关默认关闭，关闭时索引输出与关闭前完全一致；索引缓存键为 `{registry}:{治理指纹}:{index_path}`，指纹是 `ReleaseAgeFilter`（启用开关、最小年龄、豁免列表）的稳定短摘要（SHA-256 前 16 个十六进制字符），许可证过滤不参与索引输出、不进入指纹。`cargo.governance.license_filter_enabled = true` 时，发布请求在写入存储前按 `Cargo.toml` 的 `package.license` 做 SPDX 表达式判定：使用 `spdx` 库按 crates.io 兼容规则（`ParseMode::LAX`）解析并校验 SPDX 许可证/例外标识符，`OR` 分支任一命中允许清单即通过，`AND` 分支每一段都必须命中，`WITH` 例外只缩小匹配范围（允许清单中不带例外的条目对任意例外放行，带例外的条目必须精确匹配）；`GPL-3.0+` 等别名按 SPDX 规范归一为对应 or-later 标识符后匹配；`license_allowed` 每项可写成 `Apache-2.0` 或 `Apache-2.0 WITH LLVM-exception`；`license_exempt_crates` 按小写归一化后整 crate 豁免；`package.license` 缺失或表达式无法解析时按 `license_unknown_policy` 处理（`allow` 放行、`deny` 拒绝）；被拒绝的发布返回 HTTP 422 与错误码 `42201`，不落盘、不入库；该开关默认关闭。`release_age_enabled` 启用时 `release_age_min_minutes` 必须大于 0，`license_filter_enabled` 启用时 `license_allowed` 不能为空。环境变量 `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES` 等列表键以逗号分隔。
- **proxy.rustup / proxy.concurrency**：`dist_server`（默认 `https://rsproxy.cn`）与 `update_root`（默认 `https://rsproxy.cn/rustup`）是上游回源根；`client_dist_server`（默认空）是写回客户端 manifest 的下载前缀，解析优先级为 `client_dist_server` → `server.public_base_url` + `/api/rustup` → 请求头推断（`server.forward_headers = true` 时用 `X-Forwarded-Proto` + `X-Forwarded-Host`，否则 `Host`）→ `http://localhost:{server.port}/api/rustup`；内网部署必须显式配置 `client_dist_server` 或 `server.public_base_url`，否则 manifest 下载地址会指向客户端本机。`client_dist_server` 只改写 manifest 内 `url`/`xz_url`/`zst_url` 三类包地址，不影响 `rustup-init` 引导路径：引导由客户端 `RUSTUP_UPDATE_ROOT`（官方默认 `https://static.rust-lang.org/rustup`）决定，指向 `/api/rustup/update`；`RUSTUP_DIST_SERVER` 只影响工具链清单与包；两者都不读 `client_dist_server`（接入见 [../operations/rustup-client.md](../operations/rustup-client.md)）。非空 `client_dist_server` 必须是 `http://` 或 `https://` 开头的完整地址，否则启动失败。`proxy.concurrency.max` 非正值回退 128；`cargo`、`rustup` 缺省或为 0 时继承 `effective_max()`。下载并发许可获取不会在等待一个名额时占用另一个名额：先获取能力（cargo/rustup）全局信号量，配额用尽先等待；拿到全局名额后再尝试端点 `maxConcurrentDownloads` 单代理名额，单代理排队时不占用全局名额，失败时释放已取得名额并回到等待；等待被取消自动释放并返回 `50005`；等待超过 `acquire_timeout_ms`（默认 30000，0 回退 30000）返回 `40801`（HTTP 408），不泄漏全局或单代理许可。限流键按协议类型、端点类型与上游根隔离，同一代理仓库的索引/制品/rustup 端点互不占用配额；限流器进程级单例，多实例各有一份配额，运行期改配置需重启才生效。同一缓存键并发回源走 single-flight：登记只在登记与清理时加锁，抓取与落盘在锁外，等待者只等结果，发起者失败或取消会清理登记并唤醒等待者。
- **proxy.cache / proxy.fetch**：`proxy.cache.swr_max_concurrency` 钳制在 `1..=1024`，`proxy.cache.eviction_target_percent` 必须在 `1..=100`，`proxy.cache.swr_max_concurrency` 与 `proxy.cache.swr_queue_capacity` 必须大于 0，`proxy.cache.cleanup_delay_ms` 必须大于 0，否则启动失败；`proxy.cache.stale_while_revalidate = true` 时命中过期缓存由 `ProxyRevalidationQueue` 有界执行器异步刷新，准入总量用尽后直接保留旧内容返回，不阻塞请求；该段与 `[proxy.concurrency]` 的进程级运行期对象首次初始化后不随配置变化。`proxy.fetch.endpoint_plan_cache_ttl_ms` 默认 20000，0 禁用端点计划缓存；缓存按仓库编码 + 端点类型保存未排序的生效端点，读取时叠加健康排序，代理配置/绑定/仓库写操作立即推进代数并失效全部计划，失效期间正在计算的计划不会回写；命中缓存后仍按当前健康状态重排。`hedge_enabled`（默认 true）为 Cargo 索引与小文本回源启用两两并行竞速：每轮按健康排序取最多两个可用端点，首选超过 `hedge_delay_ms`（默认 400，0 表示同时启动）仍未返回时并行启动下一个，先成功者胜出并取消败者（败者不计失败、不写 404 负缓存、不占响应缓存写锁）；失败发生在延迟之前时立即换下一个；索引回源只竞速响应头，胜出后独占写缓存；下载大文件仍按端点串行；关闭后恢复逐端点串行回退。
- **proxy.health**：`proxy.health.failure_threshold`（默认 3）、`proxy.health.cooldown_ms`（默认 30000）、`proxy.health.probe_interval_ms`（默认 30000）必须大于 0，`proxy.health.ewma_alpha`（默认 0.3）必须在 `(0.0, 1.0]`；`enabled = false` 时完全沿用原始优先级顺序且不熔断；`proxy.health.slow_source_min_bytes_per_second > 0` 时 `slow_source_window_ms` 必须大于 0；`slow_source_initial_window_ms` 为 0 或大于统计窗口时按统计窗口生效；`proxy.health.not_found_ttl_ms` 为 0 时禁用 404 负缓存。熔断状态进程内共享（多实例各自独立，重启清空）：连续失败达阈值打开熔断，冷却到期后仅允许一次真实请求探测（成功恢复 Closed，失败重新 Open 并把冷却时间翻倍，最长不超过基础冷却的 8 倍）；Open 端点被跳过。排序带迟滞：分数相差不超过 500 毫秒时保持原始优先级；连续失败每次 +10000 毫秒，慢源失败每次再 +20000 毫秒；响应体不小于 64 KiB 的成功请求更新吞吐 EWMA，按 256 KiB 参考传输量折算吞吐惩罚（上限 60000 毫秒），低吞吐源排后。只有真正的上游错误才计入连续失败：404（`ArtifactFileNotFound`）、代理上游未配置（`CargoRepositoryZipMissingEntry`）与本地上游地址/路径校验失败（`CargoExportFileNameInvalid`）不计入。`not_found_ttl_ms`（默认 `300000`）控制 404 负缓存，键为「端点类型、上游根与端点标识 + 上游请求路径」；健康与熔断状态同样按端点类型和上游根隔离，同一代理仓库索引端点熔断不连带制品或 rustup 端点；仅缓存 HTTP 404，成功响应清除对应项；缓存命中时该端点跳过回源，所有端点都命中返回 `40402`（`ArtifactFileNotFound`），过期后自动重新回源；负缓存进程内（多实例独立，重启清空），条目上限 2048，满时按最近最少使用淘汰，条目 TTL 到期失效。`slow_source_min_bytes_per_second`、`slow_source_window_ms`、`slow_source_initial_window_ms`（默认 `32768` 字节/秒、`30000`、`10000` 毫秒；下限为 0 表示禁用）控制慢源吞吐保护：流式下载每窗口计算平均吞吐，低于下限即中止当前端点并立即切换下一个代理，错误消息以「上游下载速率低于下限: 」开头并归为可重试的 `ProxyUpstreamError`（`50203`）；窗口内没有数据时仍由读取空闲超时兜底；该保护作用于 rustup 同步任务下载与代理缓存流式落盘。
- **proxy.presets**：`external_path` 不能为空；指向的 TOML 文件存在时整体替换内置预设（文件不存在时回退 `crates/cratestack-platform/src/proxy/preset.rs` 的 13 条内置预设；启动日志记录 `source=builtin|external`）；预设校验失败（空列表、`id` 重复、四个端点任一为空、缺少 `hosts`）使服务启动失败并返回 `50002`。样例见 `config/proxy-upstream-presets.example.toml`（英文注释镜像见 `config/proxy-upstream-presets.example.en.toml`）。
- **chunk_upload**：`session_ttl_ms` 与 `cleanup_delay_ms` 必须大于 0；`chunk_upload.default_chunk_size` 必须在 `1048576–536870912` 之间（cargo 分片会话与 rustup 卷内分片共用）：创建会话未显式传 `chunkSize` 时的缺省分片大小，前端按 `GET /api/chunk-uploads/{uploadId}` 返回的 `chunkSize` 切分，rustup 多卷会话的卷内分片同值，由 `GET /api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks` 返回给客户端；`request_timeout_ms` 为 0 表示不限制，同时覆盖 `/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**` 与 `/api/cargo/**`（`/api/local-scans/**` 不加该超时）。
- **export_retention / export_capacity**：`export_retention.cleanup_delay_ms` 必须大于 0，`max_total_bytes` 不得为负（0 表示不限，只按 TTL 清理）；以 `*-manifest.json` 为锚点整组清理多卷导出文件；生产若单卷上限为 4 GiB（`rustup_repository.max_volume_size_bytes` 默认 4294967296）且可能同时保留多个导出任务，应显式设置 `max_total_bytes`（如 10 个 4 GiB 卷预留 `42949672960`）。`export_capacity.min_free_bytes`（默认 10 GiB）为导出前必须保留的磁盘空间，`safety_factor` 放大预估字节数（非有限或非正值回退 1.0），`max_concurrent_jobs` 为进程内并发导出许可数（0 回退 1）；空间不足与并发占满分别返回 `40903`、`40902`（HTTP 409）。
- **import_staging / import_capacity**：`import_staging.cleanup_delay_ms` 必须大于 0。`import_capacity` 在解包落盘前按「估计字节 × `safety_factor` + `min_free_bytes`」与目标文件系统可用空间比较，不足直接返回 `40904`（HTTP 409）；`enabled` 默认 `true`，`min_free_bytes` 默认 `0`，`safety_factor` 默认 `3.0`（x 包体是 xz/zstd 压缩 blob，实测膨胀 1.5~5 倍）；估计字节来源：Cargo 用离线包清单 `crates[].sizeBytes` 之和，rustup 多卷用 `volumes[].sizeBytes` 之和，单卷包用包文件自身大小；`min_free_bytes` 不得为负，`safety_factor` 必须有限且大于 0（非正回退 1.0），`enabled = false` 时跳过预检；只读文件系统容量（Unix `statvfs`、Windows `GetDiskFreeSpaceExW`），不占用导出并发许可、不做预留，与 `export_capacity` 是两套独立语义。
- **local_scan / 文件系统路径**：`fixed_delay_ms` 与 `lease_ttl_ms` 必须大于 0；`sync_request_timeout_ms`（默认 1800000，0 不限制）只作用于同步端点 `/api/local-scans/import-inbox`、`/api/local-scans/rebuild-metadata`、`/api/local-scans/storage-reconcile`，异步任务端点不受约束；`local_scan.max_files_per_run` 为负不限、为 0 回退 200；`local_scan.sha256_parallelism` 默认 `4`（限制并发哈希与阻塞线程数，控制峰值内存），只能为 `-1`（自动，按 CPU 核数推导）或 `1..=32`，其它值启动失败；`local_scan.batch_update_size` 不大于 0 时回退 500；`import_inbox_root` 为空时取 `{storage.root}/import-inbox`。启动校验：`storage.root` 与 `logging.directory` 必须是有效 UTF-8、非空白且不含 NUL 字符；`local_scan.import_inbox_root` 允许为空，非空时不能仅包含空白且不能包含 NUL 字符，否则启动失败并返回配置错误；相对路径按进程工作目录解析；`storage.root` 在构造 `LocalStorage` 时绝对化并归一，Windows 与 Linux 使用同一套路径规则。
- **search / metrics**：`search.cache_max_entries` 默认 512，必须大于 0，是每个类型化检索缓存实例（每个业务命名空间一个 `SearchCache<T>` 实例）的条目上限；仅影响进程内容量，不改变 TTL（30 秒）与 LRU 淘汰（`moka`）；当前值及缓存总条目数可在 `GET /api/system/memory` 的 `searchCacheMaxEntries` / `searchCacheEntries` 字段观察。`metrics.sample_interval_ms` 默认 5000（毫秒），最小 200（低于 200 启动失败：sysinfo CPU 使用率是两次采样差值，间隔过短读数无意义），是 `GET /api/system/metrics` 的主机指标后台采样周期；采样在 `tokio::task::spawn_blocking` 中执行，每次读取 `/proc/meminfo` 类系统文件并枚举全部挂载点，不建议调到 1000 以下；请求侧指标（QPS、错误率、耗时）由中间件实时累加，不受该配置影响。
- **rustup_release_sync / rustup_download / rustup_sync**：`rustup_release_sync.fixed_delay_ms` 必须大于 0；内置目录编译进二进制，`bundled_catalog_path` 只用于 `source` 字段展示。`rustup_download.max_concurrent_downloads` 为全局并发上限（默认 12），非正值回退 4；并发上限跟随配置值，运行期改值对新文件任务立即生效（按配置值缓存信号量，同一上限进程内共享一份）。`rustup_sync.counter_refresh_delay_ms` 必须大于 0：单个 rustup 同步文件任务结束后只写当前实例的脏标记集合，由该实例后台循环按此周期批量刷新任务统计；刷新失败的任务重新入队等待下个周期，脏标记上限 10000；每 30 个周期回收超过 5 分钟无进度更新的 `RUNNING` 文件任务并重新排队。
- **job_queue**：`job_queue.enabled = false` 时队列不创建，提交入口直接把任务标记为失败并返回 `50301`，不回退到不受并发约束的 `tokio::spawn`；`worker_count`、`queue_capacity`、`recover_lookback_ms` 必须大于 0；`worker_count` 为进程内并发执行上限，`queue_capacity` 为待执行队列长度。`retry_count` 是**业务失败后的额外重试次数**（首次执行不计入），实际尝试上限 `retry_count + 1`；处理器返回错误或 panic 都走同一重试路径，等待 `retry_backoff_ms × 2^(n-1)`，指数上限 64 倍。`lease_ttl_ms` 默认 300000，为 0 时回退 300000：每次 `Pending → Running` 原子领取把 `job.attempts` 加一，写入租约到期时间与进程级 `lease_owner`；执行期间每 `lease_ttl_ms/3` 续租一次，只续租 `lease_owner` 为本进程的任务；处理器 panic 时按重试预算退回 `Pending` 或写成 `Failed`，不会停留在 `Running`；优雅停机把本进程持有的 `Running` 退回 `Pending` 时把领取时自增的 `attempts` 减一，停机中断不计作一次失败尝试，不消耗重试预算。`recover_pending_on_startup` 为真时，启动先用一条条件更新把「`status = Running` 且租约为空或已过期」的任务退回 `Pending`（`RustupSync` 镜像行除外），再重新投递窗口内（`recover_lookback_ms`）的 `Pending` 任务，`attempts` 已用尽的任务直接标记失败；`rustup_sync_task` 的未完成任务单独恢复并重新投递队列。同一任务重复投递是幂等的：处理器只在条件更新成功（`Pending → Running`）后才执行业务，抢不到直接返回。
- **webhook**：`enabled = false` 时管理端 `/api/webhooks` 接口仍可用、事件仍写入 `webhook_delivery`，但后台循环不启动（等价「先攒后投」）；`dispatch_delay_ms`（扫描间隔）、`timeout_ms`（单次 HTTP 投递超时）、`max_attempts`（单条记录最大尝试次数，含首次）必须大于 0，否则启动失败；`retry_backoff_ms` 为失败重试的指数退避基数（第 attempt 次失败后等待 `retry_backoff_ms × 2^(attempt-1)` 毫秒，单次等待上限 86400000 毫秒即 24 小时，配置值夹到 `1..=86400000`）；`delivery_retention_ms` 控制终态投递记录（Succeeded/Failed）保留时长（默认 2592000000 即 30 天，0 不清理），后台循环每约 1 小时清理一次过期终态记录，Pending/Delivering 永不清理。签名算法 `HMAC-SHA256(secret, timestamp + "." + body)`，请求头 `X-CrateStack-Signature: sha256=<hex>`、`X-CrateStack-Event`、`X-CrateStack-Delivery`、`X-CrateStack-Timestamp`。环境变量 `CRATESTACK_WEBHOOK__ENABLED` / `CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS` / `CRATESTACK_WEBHOOK__TIMEOUT_MS` / `CRATESTACK_WEBHOOK__MAX_ATTEMPTS` / `CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS` / `CRATESTACK_WEBHOOK__DELIVERY_RETENTION_MS` 可覆盖。
- **Cargo publish 并发闸门**：`PUT /api/cargo/{registry}/api/v1/crates/new` 的进程内并发许可数为 `database.max_connections` 的 60%（向下取整，至少 1），默认 8 连接时为 4，PostgreSQL 推荐 20 连接时为 12；超出许可立即返回 HTTP 429 与错误码 `42901`，不排队等待数据库连接；许可只在发布事务执行期间持有，读取请求体与投递 Webhook 不占用许可；该闸门为进程级，多实例部署每个实例独立计数。
- `config/default.toml` 为每个可配置项标注默认值、可选值与推荐值，是权威注释版；英文镜像 `config/default.en.toml` 仅翻译注释，键与默认值必须与中文版一致。两者都必须与本节默认值逐项一致，修改默认值需同时改文档、配置样例与 `crates/cratestack-config/src/model.rs` 的 `Default` 实现。

## profile 语义

`deployment.mode` 取 `intranet` / `internet` / `mixed` / `auto`，开关矩阵与硬边界见 [../architecture/overview.md](../architecture/overview.md#部署模式)。本节只补配置层约束：

- `intranet` 是硬边界：即使单项配置为 true，也必须被模式覆盖为 false；被覆盖的是 `direct_upload_enabled`、`online_rustup_enabled`、`cargo_proxy_fetch_enabled`、`network_probe_enabled` 四项，`offline_lock` 不受影响。
- `direct_upload_enabled` 只约束 `PUT /api/cargo/{registry}/api/v1/crates/new`（Cargo publish 单制品直传，关闭时返回 400 `40002`）；离线包导入（`/api/repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`）与本地扫描（`/api/local-scans/**`）不受该开关约束。
- 模式切换只能通过重启完成，禁止运行期热切换。

## 密钥处理

- `admin.auth.password`、`admin.auth.session_secret`、数据库密码等敏感项禁止写入仓库配置文件。
- 生产环境通过环境变量 `CRATESTACK_ADMIN__AUTH__PASSWORD`、`CRATESTACK_ADMIN__AUTH__SESSION_SECRET` 等注入；`--print-config` 对 `session_secret` 同样输出 `<redacted>`。
- 日志中必须脱敏，禁止打印 token 原文。
