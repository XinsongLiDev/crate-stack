# 配置项

## 本文档回答什么

Rust 版配置结构、键名、默认值与部署模式语义。

## 为什么是单一配置结构

全部配置集中在 `cratestack-config` 的 `Config` 结构体，TOML 表达、键名 snake_case，不再有多份环境 profile 文件。
理由是「配置存在但从未生效」最难排查：单一结构体可以在启动期一次性 `normalize` + `validate`，
任何非法值都让进程立即失败，而不是等到某条请求路径才暴露。部署模式收敛为 `deployment.mode` 一个键，
`intranet` 的硬边界写在加载后的代码里，不依赖运维记得逐个关闭开关。

## 加载顺序

1. 内置默认值（`Config::default()`）
2. 外部配置文件，按 `-c` / `--config <路径>` > `CRATESTACK_CONFIG=<路径>` > `config/default.toml` 的顺序选出一份
3. 环境变量覆盖：前缀 `CRATESTACK_`，`__` 表示层级分隔（如 `CRATESTACK_SERVER__PORT=9090`）。**只覆盖下文「可用环境变量清单」中列出的 136 个键**，其余键写环境变量会被静默忽略，必须改配置文件
4. 命令行覆盖（`--host`、`--port`、`--mode`）

后者覆盖前者，同一键在命令行与环境变量同时给出时以命令行为准。

配置文件路径的优先级：命令行 `-c` / `--config` 最高，其次是环境变量 `CRATESTACK_CONFIG`，都没有时才用相对进程工作目录的默认路径 `config/default.toml`。三者只取一份，不做整文件合并。

**外部配置文件是部分配置**：文件里只写要改的键即可，未出现的键一律取内置默认值，不要求填满所有字段。例如下面这份文件只改端口与连接数，其余配置项（`server.host`、`storage.root`、`logging.*`、`deployment.mode` 等）全部保持默认：

~~~toml
[server]
port = 18111

[database]
max_connections = 33
~~~

合并按层级递归进行，等价于「内置默认值 → 用文件覆盖其中出现的键」：`[server]` 只写 `port` 时 `host`、`shutdown_timeout_ms` 等仍为默认值；`[server.cors]` 只写 `allowed_origins` 时该段其余键也保持默认。已知键写错类型或字段名拼错仍会启动失败（结构体带 `deny_unknown_fields`），避免拼写错误被静默忽略。

- `-c` / `--config` 或 `CRATESTACK_CONFIG` 显式指定的路径不存在时启动失败，避免「改了路径却仍在读默认配置」。
- 默认路径 `config/default.toml` 不存在时静默回退内置默认值，保持既有部署兼容。
- 启动日志与 `--print-config` 都会打印实际选中的来源，例如 `环境变量 CRATESTACK_CONFIG=/etc/cratestack/config.toml`。

命令行参数由 `apps/cratestack-server/src/cli.rs` 用 clap derive 定义，`apps/cratestack-server/src/main.rs` 消费解析结果。全部可用参数：

| 参数 | 取值 | 作用 |
| --- | --- | --- |
| `-c`、`--config <路径>` | 文件路径 | 指定外部配置文件，替代默认的 `config/default.toml`；路径必须存在，文件可只写部分键 |
| `--host <地址>` | IPv4 / IPv6 / 主机名 | 覆盖 `server.host` |
| `--port <端口>` | 1-65535 | 覆盖 `server.port` |
| `--mode <模式>` | `auto` / `intranet` / `internet` / `mixed` | 覆盖 `deployment.mode` |
| `--print-config` | 无 | 打印生效配置（TOML，口令字段替换为 `***`）后退出，不启动服务 |
| `--version`、`-V` | 无 | 打印 `cratestack-server <版本>` 后退出 |
| `--help`、`-h` | 无 | 打印用法后退出 |

`--key value` 与 `--key=value` 两种写法等价。退出码约定：

| 场景 | 退出码 | 输出 |
| --- | --- | --- |
| `--help` / `--version` | 0 | 标准输出 |
| 未知参数、缺少取值、取值非法（如 `--port 0`、`--mode offline`） | 2 | 标准错误，附用法 |
| 配置加载或校验失败、端口被占用 | 1 | 标准错误，附配置来源 |

加载失败必须启动即退出并输出明确错误，禁止带病启动。启动失败时错误信息包含配置来源与端口覆盖建议，例如：

~~~text
监听 0.0.0.0:8080 失败：端口已被占用
配置来源：config/default.toml（默认路径）+ CRATESTACK_ 环境变量
可用 --port <端口> 或 CRATESTACK_SERVER__PORT=<端口> 覆盖，也可用 --host 换绑地址
排查占用进程：ss -ltnp 'sport = :8080'
指定外部配置文件：-c <路径> 或 CRATESTACK_CONFIG=<路径>
~~~

Windows 上最后一条提示替换为 `netstat -ano | findstr :8080`，并附带 PowerShell `Get-NetTCPConnection -LocalPort 8080 | Select-Object OwningProcess`。

## 可用环境变量清单

环境变量覆盖由 `crates/cratestack-config/src/loader/env.rs` 的 `apply_env` 显式实现：描述表（环境变量名、目标字段、解析函数）逐条登记要覆盖的键，统一由泛型 `apply_env_value` 完成「取环境变量 → 去除首尾空白并判空 → 解析 → 赋值」。**只覆盖下表中的 144 个键**（统计口径：`apply_env` 中登记的环境变量名去重计数，与下表键名一一对应）；未列出的配置键（例如 `proxy.presets.external_path`、`rustup_release_sync.bundled_catalog_path`、`cargo.auth.update_last_used_time`）只能通过配置文件修改，写成环境变量会被静默忽略。值为空白字符串时按未设置处理，数字/布尔解析失败启动即退出，错误信息包含完整环境变量名与实际取值。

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

全量键的**默认值与注释**在 `config/default.toml`（权威样例），这里只保留结构骨架与容易误读的键。
调参前先看「约束」一节的校验规则：多数非法值会导致启动即失败，而不是运行期降级。

~~~toml
[server]
host = "0.0.0.0"
port = 8080
public_base_url = "http://localhost:8080"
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
console_enabled = true        # stdout 输出，默认 true；容器部署常关闭文件日志只留控制台
format = "plain"              # plain（默认，纯文本，便于人工阅读）或 json（结构化，便于采集）
timezone = "Asia/Shanghai"    # 时间戳与文件日期时区；默认北京时间，支持 IANA / UTC / local / ±HH:MM
directory = "./logs"
max_file_size = "50MiB"       # 单文件大小上限，0 不限制
archive_after_days = 15       # 超过天数打包为 .gz；0 不压缩
max_total_size = "1GiB"       # 目录下日志总量上限，0 不限制
cleanup_interval_ms = 3600000 # 归档与清理周期，必须大于 0

[database]
# 默认 SQLite（本地单文件，开箱即可启动）或 PostgreSQL；后端由 URL scheme 决定，见 docs/architecture/database.md
url = "sqlite://data/cratestack.db"
# url = "postgres://cratestack:cratestack@localhost:5432/cratestack"
# 账号也可外置：留空表示沿用 url 里的 userinfo；外置值按 RFC 3986 userinfo 规则自动百分号编码，
# 口令含 @ : / # ? 空格等字符无需手工转义。只支持 postgres scheme。
# username = "cratestack"
# password = "s3cret"
max_connections = 20
min_connections = 8      # SQLite 下强制规整为 1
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

[cargo.auth]
enabled = false
login_url = ""
update_last_used_time = true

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
sha256_parallelism = -1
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
# 文件任务落定后批量刷新任务统计的周期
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

## Rust 侧落地状态

已落地到 `crates/cratestack-config` 的配置段与对应字段：

| 配置段 | 结构体 | 状态 |
| --- | --- | --- |
| `[server]` | `ServerConfig` | 已实现 |
| `[server.cors]` | `CorsConfig` | 已实现；`allowed_origins` 为空时不套 CORS 层，禁止通配符 `*` |
| `[logging]` | `LoggingConfig` | 已实现，文件滚动 + 每日归档 + 过期压缩 + 总量清理，见下文约束 |
| `[database]` | `DatabaseConfig` | 已实现，后端由 `url` scheme 决定：`postgres://` / `sqlite:` / `sqlite://`；账号可写进 `url`，也可用 `username` / `password` 外置 |
| `[storage]` | `StorageConfig` | 已实现；`usage_cache_ttl_ms` 控制 `GET /api/system/storage` 快照（低 IO 与深度扫描各自独立缓存）与 `GET /api/dashboard` 的 `storageBytes` 聚合缓存，默认 60000，0 表示不缓存 |
| `[deployment]` | `DeploymentConfig` | 已实现，含 intranet 硬边界规整 |
| `[admin.auth]` | `AdminAuthConfig` | 已实现 |
| `[cargo.auth]` | `CargoAuthConfig` | 已实现 |
| `[cargo.import]` | `CargoImportConfig` | 已实现 |
| `[cargo.merge]` | `CargoMergeConfig` | 已实现，`proxy_index_max_bytes` 为 0 时回退 8388608；`proxy_index_local_first` 默认 true、`proxy_index_local_wait_ms` 默认 400（0 表示不等待） |
| `[cargo.governance]` | `CargoGovernanceConfig` | 已实现，发布年龄过滤作用于上游代理索引行，许可证过滤作用于发布（`PUT /api/cargo/{registry}/api/v1/crates/new`）；启用发布年龄过滤时 `release_age_min_minutes` 必须大于 0，启用许可证过滤时 `license_allowed` 不能为空；发布年龄策略的指纹参与索引缓存键 |
| `[proxy.concurrency]` | `ProxyConcurrencyConfig` | 已实现，`effective_max/effective_cargo/effective_rustup` 与 `effective_acquire_timeout`；下载并发等待时不跨等待持有全局与单代理名额，等待超过 `acquire_timeout_ms` 返回 `40801`，限流键按协议/端点类型/上游根隔离 |
| `[proxy.fetch]` | `ProxyFetchConfig` | 已实现，`endpoint_plan_cache_ttl_ms` 默认 20000，0 表示禁用端点计划缓存；缓存按仓库编码 + 端点类型保存未排序的生效端点，读取时叠加健康排序，代理配置/绑定/仓库写操作立即失效；`hedge_enabled` 默认 true、`hedge_delay_ms` 默认 400 控制索引/小文本回源的并行竞速 |
| `[proxy.cargo]` | `CargoUpstreamConfig` | 已实现 |
| `[proxy.rustup]` | `RustupUpstreamConfig` | 已实现，`dist_server` 为上游回源根、`client_dist_server` 为客户端重写前缀 |
| `[proxy.cache]` | `ProxyCacheConfig` | 已实现，`cleanup_delay_ms` 必须大于 0，20 个键全部就位；该段与 `[proxy.concurrency]` 的进程级运行期对象首次初始化后不随配置变化 |
| `[proxy.health]` | `ProxyHealthConfig` | 已实现，`failure_threshold`、`cooldown_ms`、`probe_interval_ms` 必须大于 0，`ewma_alpha` 必须在 `(0.0, 1.0]` 范围内；`slow_source_min_bytes_per_second > 0` 时 `slow_source_window_ms` 必须大于 0；`slow_source_initial_window_ms` 为 0 或大于统计窗口时按统计窗口生效；`not_found_ttl_ms` 为 0 时禁用 404 负缓存；进程内共享一份健康注册表，健康/熔断/404 负缓存键按协议端点类型与上游根隔离，运行期重排端点顺序、熔断连续失败端点并缓存 404 路径 |
| `[proxy.presets]` | `ProxyPresetConfig` | 已实现，`external_path` 指向外部 TOML 预设文件；文件不存在时回退 `crates/cratestack-platform/src/proxy/preset.rs` 的 13 条内置预设 |
| `[chunk_upload]` | `ChunkUploadConfig` | 已实现，`session_ttl_ms` 与 `cleanup_delay_ms` 必须大于 0；`default_chunk_size` 必须在 1048576–536870912 之间（cargo 分片会话与 rustup 卷内分片共用）；`request_timeout_ms` 为 0 表示不限制，同时覆盖 `/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**` 与 `/api/cargo/**`（`/api/local-scans/**` 不加该超时） |
| `[webhook]` | `WebhookConfig` | 已实现，`dispatch_delay_ms`、`timeout_ms`、`max_attempts` 必须大于 0；`delivery_retention_ms` 为终态投递记录保留时长（默认 2592000000，0 表示不清理）；`enabled = false` 时管理端接口仍可用，但后台投递循环不启动 |
| `[local_scan]` | `LocalScanConfig` | 已实现，`fixed_delay_ms` 与 `lease_ttl_ms` 必须大于 0；`max_files_per_run` 为负表示不限、为 0 回退 200；`sync_request_timeout_ms` 为 0 表示不限制同步扫描超时 |
| `[search]` | `SearchConfig` | 已实现，`cache_max_entries` 必须大于 0，默认 512，用于构造 `AppState` 内的 `SearchCache` |
| `[metrics]` | `MetricsConfig` | 已实现，`sample_interval_ms` 必须大于等于 200，默认 5000，控制主机指标后台采样周期 |
| `[rustup_release_sync]` | `RustupReleaseSyncConfig` | 已实现，`fixed_delay_ms` 必须大于 0；内置目录编译进二进制，`bundled_catalog_path` 仅用于 `source` 字段展示 |
| `[rustup_download]` | `RustupDownloadConfig` | 已实现，`max_concurrent_downloads` 为全局并发上限（默认 12），非正值回退 4；并发上限跟随配置值，运行期改值对新文件任务立即生效（按配置值缓存信号量，同一上限进程内共享一份） |
| `[rustup_sync]` | `RustupSyncConfig` | 已实现，`counter_refresh_delay_ms` 为脏标记统计刷新周期，必须大于 0 |
| `[export_retention]` | `ExportRetentionConfig` | 已实现，`cleanup_delay_ms` 必须大于 0，`max_total_bytes` 不得为负（0 表示不限） |
| `[export_capacity]` | `ExportCapacityConfig` | 已实现，`min_free_bytes` 不得为负，`safety_factor` 必须有限且大于 0，`max_concurrent_jobs` 为 0 时回退 1 |
| `[import_staging]` | `ImportStagingConfig` | 已实现，`cleanup_delay_ms` 必须大于 0 |
| `[import_capacity]` | `ImportCapacityConfig` | 已实现，导入前按 `估计字节 × safety_factor + min_free_bytes` 校验目标磁盘可用空间；`min_free_bytes` 不得为负，`safety_factor` 必须有限且大于 0（非正回退 1.0），`enabled = false` 时跳过预检 |
| `[job_queue]` | `JobQueueConfig` | 已实现，`worker_count`、`queue_capacity`、`recover_lookback_ms` 必须大于 0；`lease_ttl_ms` 为 `0` 时回退 300000 |

`PUT /api/cargo/{registry}/api/v1/crates/new`（Cargo publish）带进程内并发闸门：并发许可数为 `database.max_connections` 的 60%（向下取整，至少 1），默认 20 连接时为 12。超出许可的请求立即返回 HTTP 429 与错误码 `42901`，不排队等待数据库连接。许可只在发布事务执行期间持有，读取请求体与投递 Webhook 不占用许可。该闸门为进程级，多实例部署时每个实例独立计数。

约束：

- `server.request_timeout_ms` 是单个管理端请求的统一超时预算（默认 30000，单位毫秒；0 表示不限制）。`/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**`、`/api/local-scans/**`、`/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/metadata-check`、`/api/cargo/**` 九个前缀被排除在该预算之外（见下一条），其余同步导出/大包导入端点仍受其约束。导出大仓库或导入 4 GiB 单卷时，应先把该值调大（例如 600000）或设为 0，并配合 `export_capacity` 的磁盘容量校核；同步过的大包建议优先改用 `POST /api/cargo-repositories/export-tasks` / `POST /api/rustup/export-tasks` 异步任务端点。
- `/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**`、`/api/local-scans/**`、`/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/metadata-check` 与 `/api/cargo/**` 不受 `server.request_timeout_ms` 约束：`/api/chunk-uploads/**`、`/api/rustup-repositories/**`、`/api/cargo-repositories/**`、`/api/repositories/**` 与 `/api/cargo/**` 改由 `chunk_upload.request_timeout_ms` 单独计时（默认 300000，0 表示不限制），`/api/local-scans/**` 则由 `local_scan.sync_request_timeout_ms` 单独计时（默认 1800000，0 表示不限制；超时返回 `408` + `40801`，更长的收件箱扫描与存储对账应改用 `POST /api/local-scans/tasks` 异步任务端点）。`/api/rustup/dist/**` 与 `/api/rustup/update/**` 交由代理自身的 `read_timeout` 与 `download_total_timeout_ms` 兜底：冷缓存首次回源 rustc（约 84 MiB）、rustup-init（约 21 MiB）、crate（最大 256 MiB）与 sparse index 的耗时可能超过 30 秒，沿用全局超时会让客户端第一次工具链安装返回 `408` + `40801`。`/api/rustup/metadata-check` 同样不叠加全局超时：它并发探测全部候选代理，每个探测由端点 `connect_timeout_ms`、读取空闲超时与 `response_timeout_ms`（与 `read_timeout_ms` 取较小值，默认 30000）约束总时长，结果仍按候选代理顺序返回；否则冷启动时多个慢代理的探测耗时累加会触发 `408` + `40801`。五个上传前缀同时放开请求体上限到 `server.request_body_limit_bytes`，不受 axum 默认 2 MiB 限制（`/api/cargo/**` 发布端点按 Cargo 协议单独限制为元数据 1 MiB + crate 256 MiB + 8 字节）。原因是 64 MiB 分片在 18 Mbps 链路上就要传满 30 秒，rustup 单卷可达数 GiB，沿用全局超时会让弱网下的每次分片/整卷请求都返回 `408` + `40801`，重试同样超时。`chunk_upload.default_chunk_size`（默认 67108864，允许 1048576–536870912）是创建会话未显式传 `chunkSize` 时的缺省分片大小，前端按 `GET /api/chunk-uploads/{uploadId}` 返回的 `chunkSize` 切分文件；rustup 多卷会话的卷内分片同样以该值为准，由 `GET /api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks` 返回给客户端，两端只需对齐该配置。
- `server.shutdown_timeout_ms` 是进程关闭的总预算（默认 30000，单位毫秒）：收到 `SIGTERM` / `Ctrl-C` 后先用一半时间并行取消后台维护循环并优雅关闭任务队列（等待在途任务完成，超时后把本进程持有的 `Running` 任务退回 `Pending` 并清空租约/持有者），再用剩下的一半等待在途请求；任一阶段超时则强制退出。后台任务在周期边界检查取消令牌；队列任务与 `rustup_sync_task` 中未完成的任务由启动恢复流程重新投递。
- `server.embed_web`（默认 `true`）控制是否注册内嵌 Web 管理端的静态路由：为 `true` 时后端提供 `/`、`/assets/**` 与单页应用回退（`/api/**`、`/swagger-ui/**` 不回退），前端产物在编译期由 `crates/cratestack-api/build.rs` 打进二进制；为 `false` 时这些路由不注册，根路径回到统一 JSON 404，前端需另找静态服务器托管。关闭前必须确认二进制里确有前端产物（构建顺序见 [../operations/packaging.md](../operations/packaging.md)），否则关闭与否没有区别。
- `server.cors.allowed_origins` 为浏览器跨域请求的来源白名单，默认空数组表示不启用 CORS；每项必须是 `http://` 或 `https://` 开头的完整来源（如 `https://repo.example.com`），通配符 `*` 与缺少协议的写法启动即失败。生产环境必须显式列出来源，禁止把 `CorsLayer::permissive()` 带入生产。环境变量 `CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS` 用英文逗号分隔覆盖。中间件顺序为 requestId → 访问日志 → CORS → 认证 → 路由，见 `docs/protocols/http.md`。
- `[logging]` 的字节大小键 `max_file_size` / `max_total_size` 解析自适应单位：裸数字为字节，`KiB/MiB/GiB/TiB` 按 1024 进制，`KB/MB/GB/TB` 按 1000 进制，支持小数（如 `1.5GiB`），非法值启动即失败；`0` 表示不限制。文件命名 `cratestack-YYYY-MM-DD[.N].log`，跨天归零序号；当天达到 `max_file_size` 时递增序号滚动，不会切分同一条日志。`archive_after_days = 0` 时不压缩，否则超过该天数且非空的文件压缩为 `.gz` 并保留原修改时间，空文件直接删除；压缩先写同目录临时文件再原子重命名，失败时清理临时文件；已存在同名 `.gz` 时跳过。当前写入文件除按活跃路径跳过外，维护任务在未显式传入活跃路径时也会保护当日最大序号的未压缩日志。`max_total_size` 超出时按修改时间升序删除最久的日志，同一时刻优先删除 `.gz` 压缩包，当前写入文件始终跳过。`cleanup_interval_ms` 必须大于 0；压缩/清理由 `spawn_blocking` 在后台周期执行，不阻塞请求线程；`file_enabled = false` 时不创建目录、不启动后台任务。文件通道由独立后台线程异步写盘：tracing 事件在调用线程完成格式化后按行入队（有界队列 16384 行，队列满时丢弃该条日志并计数，不阻塞调用线程），写盘、按日/按大小滚动与每批 flush 由 `cratestack-log-writer` 线程完成。`console_enabled` 控制 stdout 通道，默认 `true`，与 `file_enabled` 相互独立：容器部署可 `file_enabled = false` + `console_enabled = true` 只输出到 stdout（由 `docker logs` 收集），两者都为 `false` 时不输出任何日志。两个通道的着色互相独立：stdout 通道按终端能力输出 ANSI 颜色（设置 `NO_COLOR` 可关闭），文件通道始终写纯文本 —— 文件通道持有独立的字段格式器，不会复用控制台通道已着色的 span 字段缓存。环境变量可用 `CRATESTACK_LOGGING__FILE_ENABLED` / `CRATESTACK_LOGGING__CONSOLE_ENABLED` / `CRATESTACK_LOGGING__FORMAT` / `CRATESTACK_LOGGING__TIMEZONE` / `CRATESTACK_LOGGING__DIRECTORY` / `CRATESTACK_LOGGING__MAX_FILE_SIZE` / `CRATESTACK_LOGGING__ARCHIVE_AFTER_DAYS` / `CRATESTACK_LOGGING__MAX_TOTAL_SIZE` / `CRATESTACK_LOGGING__CLEANUP_INTERVAL_MS` 覆盖。
- `[logging].format` 控制日志输出格式：`plain`（默认，纯文本，便于人工阅读）或 `json`（结构化 JSON，便于日志采集平台解析）。解析时忽略大小写与前后空白，只接受 `plain` 或 `json`；非法值启动即失败。该设置同时作用于 stdout 与文件日志。
- `[logging].timezone` 控制日志时间戳与文件日期：默认 `Asia/Shanghai`（北京时间，UTC+08:00），支持四类写法——① IANA 时区名（如 `Asia/Shanghai`、`America/New_York`，自动处理夏令时）；② `UTC` / `utc`；③ `local`（使用主机本地时区）；④ 固定 UTC 偏移 `+HH:MM` / `-HH:MM` / `+HHMM` / `-HHMM`（范围 `-23:59` ~ `+23:59`）。空字符串等价于 `local`。非法时区名或偏移启动即失败。时间戳统一输出带偏移的 RFC 3339（如 `2026-11-30T23:02:55+08:00`），跨时区采集可还原绝对时刻；文件切片与过期归档均以该时区下的“当天”为准，而非机器时区。
- `database.url` 的 scheme 必须是 `postgres`、`sqlite` 之一，否则启动即失败（`database.url 的 scheme 不受支持`）；SQLite 的 `min_connections` 在连接阶段规整为 1，`acquire_timeout_ms` 同时作为 `busy_timeout`。方言细节见 [../architecture/database.md](../architecture/database.md)。
- SQLite 的 `database.url` 路径分隔符统一为 `/`：连接阶段把 `sqlite:` URL 中的 `\` 转成 `/`，Windows 下可写 `sqlite://C:/data/cratestack.db`（也接受 `sqlite://C:\data\cratestack.db`）。
- `database.username` / `database.password` 是可选的**外置账号**，用于把口令从 `url` 里挪出来（便于用 `CRATESTACK_DATABASE__PASSWORD` 等环境变量或密钥注入，避免口令出现在配置文件与 `--print-config` 输出里）。两者按 RFC 3986 的 userinfo 规则做百分号编码后合并进 `url`，`@`、`:`、`/`、`#`、`?`、空格、字面量 `%` 都无需手工转义；非空时覆盖 `url` 里内联的账号，空白字符串按未设置处理。该能力只对 `postgres` 生效，写在 `sqlite:` 上启动即失败（`database.url 的 scheme \`sqlite\` 不支持 database.username / database.password，账号只能写在 url 里`）；`url` 无法解析为连接串时启动即失败（`database.url 无法解析为连接串`）。`--print-config` 渲染时 `database.password` 一律替换为 `***`。
- `rustup_sync.counter_refresh_delay_ms` 必须大于 0。单个 rustup 同步文件任务结束后只写入当前应用实例的脏标记集合，由该实例的后台循环按此周期批量刷新任务统计；刷新失败的任务会重新入队等待下个周期，脏标记总数上限 10000。该循环每 30 个周期还会回收超过 5 分钟没有进度更新的 `RUNNING` 文件任务并重新排队，防止因数据库繁忙、进程异常等留下的孤儿 `RUNNING` 文件让任务永远无法完成。
- `[proxy.rustup]` 有两个语义不同的地址：`dist_server`（默认 `https://rsproxy.cn`）与 `update_root`（默认 `https://rsproxy.cn/rustup`）是上游回源根，用于向代理源拉取制品；`client_dist_server`（默认空，表示不显式配置）是写回客户端 manifest 的下载前缀。客户端地址解析优先级为 `client_dist_server` → `server.public_base_url` + `/api/rustup` → 请求头推断（`server.forward_headers = true` 时用 `X-Forwarded-Proto` + `X-Forwarded-Host`，否则 `Host`）→ `http://localhost:{server.port}/api/rustup`。内网部署必须显式配置 `client_dist_server` 或 `server.public_base_url`，否则 manifest 里的下载地址会指向客户端本机。**`client_dist_server` 只影响服务端改写 manifest 内 `url` / `xz_url` / `zst_url` 三类包地址，不影响 `rustup-init` 引导路径**：引导阶段由客户端的环境变量 `RUSTUP_UPDATE_ROOT`（官方默认 `https://static.rust-lang.org/rustup`）决定，指向本服务的 `/api/rustup/update`；`RUSTUP_DIST_SERVER` 只影响工具链清单与包，不参与引导。两者都不读 `client_dist_server`，客户端接入方式见 [../operations/rustup-client.md](../operations/rustup-client.md)。环境变量 `CRATESTACK_PROXY__RUSTUP__CLIENT_DIST_SERVER` 可覆盖；非空值必须是 `http://` 或 `https://` 开头的完整地址，否则启动即失败。
- `[proxy.concurrency]` 的 `max` 非正值回退 128；`cargo`、`rustup` 缺省或为 0 时继承 `effective_max()`。下载并发许可的获取不会在等待一个名额时占用另一个名额：先尝试获取对应能力（cargo / rustup）的全局信号量，配额用尽时先等待；拿到全局名额后再尝试端点 `maxConcurrentDownloads` 单代理名额，单代理排队时不占用全局名额，获取失败时释放已取得名额并回到等待；等待被取消时自动释放且返回 `50005`；等待总时长超过 `acquire_timeout_ms`（默认 30000，0 回退 30000）时释放等待状态并返回 `40801`（HTTP 408），不会泄漏全局或单代理许可。环境变量 `CRATESTACK_PROXY__CONCURRENCY__ACQUIRE_TIMEOUT_MS` 可覆盖。限流键按协议类型、端点类型与上游根隔离，同一代理仓库的索引/制品/rustup 端点互不占用配额。限流器是进程级单例，多实例部署时每个实例各有一份配额；运行期修改该段配置需重启才生效。同一缓存键的并发回源走 single-flight：登记只在登记与清理时加锁，抓取与落盘在锁外进行，等待者只等结果可用，发起者失败或取消会清理登记并唤醒等待者。
- `deployment.probe_cache_ttl_ms` 为网络环境探测结果的进程级缓存时长（默认 300000，`0` 表示每次都重新判定）；过期后接口先返回上一轮结果、后台异步刷新（stale-while-revalidate），刷新登记由 RAII 守卫在任务结束/取消/panic 时注销，不会让键永久卡在刷新中；服务启动时立即预热一次并每 `probe_cache_ttl_ms / 2`（最小 10000 毫秒）刷新一次。`deployment.probe_timeout_ms` 为单次探测请求超时（默认 2000，`0` 回退 5000），多目标并发探测，总耗时取决于最慢的目标。auto 模式额外把 `rustup_release_sync.official_releases_url` 作为探测目标。缓存键包含部署与代理上游配置指纹、`rustup_release_sync.official_releases_url` 以及缓存失效代数；代理仓库、绑定或仓库配置变更会推进代数并清空缓存，旧代数的在途刷新结果不会污染新读取。读取已启用代理仓库失败时不走配置兜底探测，而是按未知环境处理（禁止在线能力）。
- `proxy.cache.stale_while_revalidate = true` 时，命中过期缓存由 `ProxyRevalidationQueue` 有界执行器异步刷新：并发上限取 `swr_max_concurrency`（钳制在 `1..=1024`），排队容量取 `swr_queue_capacity`；准入总量用尽后直接保留旧内容返回，不阻塞请求。
- `proxy.cache.eviction_target_percent` 取值必须在 `1..=100`，`swr_max_concurrency` 与 `swr_queue_capacity` 必须大于 0，否则启动即失败。
- `[proxy.health]` 控制代理端点运行时健康排序与熔断：`enabled = false` 时完全沿用原始优先级顺序且不熔断任何端点；`failure_threshold` 为连续失败达到多少次后打开熔断（默认 3），`cooldown_ms` 为熔断打开后的冷却时长（默认 30000），`probe_interval_ms` 为冷却到期后半开探测的最小间隔（默认 30000），`ewma_alpha` 为延迟 EWMA 的平滑系数（默认 0.3，必须在 `(0.0, 1.0]`）。熔断状态在进程内共享，多实例部署每个实例独立计数，重启后清空；Open 端点被跳过，冷却到期后仅允许一次真实请求探测（成功恢复 Closed，失败重新 Open 并把冷却时间翻倍，最长不超过基础冷却的 8 倍）。排序带迟滞：分数相差不超过 500 毫秒时保持原始优先级顺序；连续失败每次 +10000 毫秒，慢源失败每次再 +20000 毫秒。响应体不小于 64 KiB 的成功请求会更新吞吐 EWMA，按 256 KiB 参考传输量折算吞吐惩罚（上限 60000 毫秒），使低吞吐源排后。只有真正的上游错误才计入连续失败：404（`ArtifactFileNotFound`）、「代理上游未配置」（`CargoRepositoryZipMissingEntry`）与本地上游地址/路径校验失败（`CargoExportFileNameInvalid`）不计入，避免正常的文件缺失、可选 sidecar 缺失或非法请求路径触发熔断。`not_found_ttl_ms` 控制 404 负缓存（默认 `300000`，0 表示禁用）：缓存键为「端点类型、上游根与端点标识 + 上游请求路径」，健康与熔断状态同样按端点类型和上游根隔离，同一代理仓库的索引端点熔断不会连带制品或 rustup 端点，仅缓存 HTTP 404，成功响应会清除对应项；缓存命中时该端点跳过回源，所有端点都命中时返回 `40402`（`ArtifactFileNotFound`），过期后自动重新回源。负缓存位于进程内，多实例部署各自独立，重启后清空；缓存条目上限 2048，满时按最近最少使用淘汰条目，条目在 TTL 到期后失效。`slow_source_min_bytes_per_second`、`slow_source_window_ms` 与 `slow_source_initial_window_ms` 控制慢源吞吐保护（默认 `32768` 字节/秒、`30000` 毫秒与 `10000` 毫秒；下限为 0 表示禁用；首次判定窗口更短，0 或大于统计窗口时按统计窗口生效）：流式下载在每个窗口内计算平均吞吐，低于下限即中止当前端点并立即切换下一个代理，错误消息以「上游下载速率低于下限: 」开头并归为可重试的 `ProxyUpstreamError`（`50203`）；窗口内没有数据时仍由读取空闲超时兜底。该保护作用于 rustup 同步任务下载与代理缓存流式落盘。
- `[proxy.fetch].endpoint_plan_cache_ttl_ms` 为生效代理端点计划（仓库编码 + 端点类型 → 未排序端点列表）的进程内缓存时长，默认 20000，`0` 表示禁用缓存。缓存启用时代理仓库创建/更新/删除、绑定创建/更新/删除、仓库配置更新会立即推进代数并失效全部计划；失效期间正在计算的计划不会回写。命中缓存后仍会按当前健康状态重新排序，因此健康排序和熔断不受计划缓存影响。环境变量 `CRATESTACK_PROXY__FETCH__ENDPOINT_PLAN_CACHE_TTL_MS` 可覆盖。
- `[proxy.fetch].hedge_enabled`（默认 true）为 Cargo 索引与小文本回源启用两两并行竞速：每个轮次按健康排序取最多两个可用端点，首选端点请求超过 `hedge_delay_ms`（默认 400，0 表示同时启动）仍未返回时并行启动下一个端点，先成功者胜出并取消败者（败者不计失败、不写 404 负缓存、不占用响应缓存写锁）；失败发生在延迟之前时立即换下一个端点。索引回源只竞速响应头，胜出后再独占写缓存；下载大文件仍按端点串行。关闭后恢复逐端点串行回退。环境变量 `CRATESTACK_PROXY__FETCH__HEDGE_ENABLED` / `CRATESTACK_PROXY__FETCH__HEDGE_DELAY_MS` 可覆盖。
- `cargo.merge.proxy_index_max_bytes` 为 0 时回退 `8388608`（8 MiB）；`cargo.import.batch_size` 必须大于 0。`cargo.merge.proxy_index_local_first`（默认 true）在本地已有版本时不再阻塞等待上游索引：后台启动上游读取，最多等待 `cargo.merge.proxy_index_local_wait_ms`（默认 400，0 表示不等待）毫秒；等待期间上游返回则正常合并，超时、失败或读取异常则先返回本地索引，后台任务继续刷新代理缓存，后续请求命中更新缓存；本地没有版本时仍同步读取上游并向上传播错误。环境变量 `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_FIRST` / `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_WAIT_MS` 可覆盖。首次经由代理下载的 crate 缓存落盘后立即返回客户端，领域表登记（`crate_version`/artifact）由后台任务执行，按 `registry:crate:version` 去重并最多重试 3 次（退避 200/400 毫秒），成功后清除缓存元数据的领域登记标记并失效 Cargo 检索与索引缓存。
- `cargo.governance.release_age_enabled = true` 时只丢弃上游代理索引中 `pubtime` 距当前不足 `release_age_min_minutes` 的版本行，本地发布与已缓存的代理制品不受影响；上游行缺少 `pubtime` 或 `pubtime` 无法按 RFC 3339 解析时一律放行（记 `warn` 日志）。`release_age_exempt_crates` 中的名称按小写归一化后匹配，空项忽略。该开关默认关闭，关闭时索引输出与关闭前完全一致。索引缓存键为 `{registry}:{治理指纹}:{index_path}`，治理指纹是 `ReleaseAgeFilter`（启用开关、最小年龄、豁免列表）的稳定短摘要（SHA-256 前 16 个十六进制字符），因此修改这三项配置后旧缓存自然不再命中；许可证过滤只在发布入口生效，不参与索引输出，故不进入指纹。环境变量 `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_ENABLED` / `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_MIN_MINUTES` / `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES`（逗号分隔）可覆盖。
- `cargo.governance.license_filter_enabled = true` 时，发布请求在写入存储前按 `Cargo.toml` 的 `package.license` 做 SPDX 表达式判定：使用 `spdx` 库按 crates.io 兼容规则（`ParseMode::LAX`）解析并校验 SPDX 许可证/例外标识符，`OR` 分支任一命中允许清单即通过，`AND` 分支每一段都必须命中，`WITH` 例外只缩小匹配范围（允许清单中不带例外的条目对任意例外放行，带例外的条目必须精确匹配）；`GPL-3.0+` 等别名按 SPDX 规范归一为对应的 or-later 标识符后再与允许清单匹配。`license_allowed` 每项可写成 `Apache-2.0` 或 `Apache-2.0 WITH LLVM-exception`；`license_exempt_crates` 中的名称按小写归一化后整 crate 豁免。`package.license` 缺失或表达式无法解析时按 `license_unknown_policy` 处理（`allow` 放行、`deny` 拒绝）。被拒绝的发布返回 HTTP 422 与错误码 `42201`，不落盘、不入库。该开关默认关闭，关闭时发布行为与关闭前完全一致。环境变量 `CRATESTACK_CARGO__GOVERNANCE__LICENSE_FILTER_ENABLED` / `CRATESTACK_CARGO__GOVERNANCE__LICENSE_ALLOWED` / `CRATESTACK_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY` / `CRATESTACK_CARGO__GOVERNANCE__LICENSE_EXEMPT_CRATES` 可覆盖。
- `[search].cache_max_entries` 为每个类型化检索缓存实例（每个业务命名空间一个 `SearchCache<T>` 实例）的条目上限，默认 512，必须大于 0；环境变量 `CRATESTACK_SEARCH__CACHE_MAX_ENTRIES` 可覆盖。该值替代原先硬编码的 `SEARCH_CACHE_MAXIMUM_SIZE`，仅影响进程内容量，不改变 TTL（30 秒）与淘汰策略（LRU，由 `moka` 实现）；当前值及缓存总条目数可在 `GET /api/system/memory` 的 `searchCacheMaxEntries` / `searchCacheEntries` 字段观察。
- `[storage].usage_cache_ttl_ms` 作用于两类进程内快照，默认 60000（毫秒），0 表示每次都重新计算。
  - `GET /api/system/storage` 的结果：低 IO 快照（缺省）与深度扫描快照（`scan=true`）各自持有独立缓存，避免互相覆盖。低 IO 只做一次 `statvfs` 加一条聚合 SQL，缓存避免每次轮询重复全表聚合；深度扫描全量遍历 `data/` 在 rustup 镜像达到数十 GB 时需要数秒，缓存让轮询与多标签页共用同一份结果。命中时 `cached` 为 `true`，`durationMs` 与 `scannedAt` 仍是上次真实统计的值；带 `refresh=true` 查询参数会强制重算并刷新当前模式的缓存。
  - `GET /api/dashboard` 的 `storageBytes`：该字段对 `artifact`、`crate_version`、`rustup_package_file`、`proxy_cache_entry` 四张登记表做 `UNION ALL` 再按 `storage_path` 去重求和，属全表扫描，因此按同一有效期缓存。命中缓存时响应里没有额外标志，只保证数值在有效期内不变。
  - 两处各持一个缓存实例，互不覆盖。环境变量 `CRATESTACK_STORAGE__USAGE_CACHE_TTL_MS` 可覆盖。
- `[metrics].sample_interval_ms` 为 `GET /api/system/metrics` 的主机指标后台采样周期，默认 5000，单位毫秒，最小 200（低于 200 启动即失败：sysinfo 的 CPU 使用率是两次采样差值，间隔过短读数无意义）。采样在 `tokio::task::spawn_blocking` 中执行，每次会读取 `/proc/meminfo` 一类系统文件并枚举全部挂载点，因此不建议调到 1000 以下。环境变量 `CRATESTACK_METRICS__SAMPLE_INTERVAL_MS` 可覆盖。请求侧指标（QPS、错误率、耗时）由中间件实时累加，不受该配置影响。
- `local_scan.sync_request_timeout_ms` 只作用于同步端点 `/api/local-scans/import-inbox`、`/api/local-scans/rebuild-metadata`、`/api/local-scans/storage-reconcile`，默认 1800000（30 分钟），0 表示不限制；异步任务端点不受该值约束。
- `local_scan.max_files_per_run` 为负数时不限制单次导入文件数，为 0 时回退 200；`local_scan.sha256_parallelism` 为 0 或负数表示自动；`local_scan.batch_update_size` 不大于 0 时回退 500；`local_scan.import_inbox_root` 为空时取 `{storage.root}/import-inbox`。
- 文件系统路径配置在启动校验阶段检查：`storage.root` 与 `logging.directory` 必须是有效 UTF-8、非空白且不包含 NUL 字符；`local_scan.import_inbox_root` 允许为空（表示使用默认收件箱），非空时不能仅包含空白且不能包含 NUL 字符，否则启动失败并返回配置错误。相对路径按进程工作目录解析；`storage.root` 在构造 `LocalStorage` 时会绝对化并归一，Windows 与 Linux 使用同一套路径规则。
- `export_capacity.min_free_bytes` 为导出前必须保留的磁盘空间（默认 10 GiB）；`safety_factor` 用于放大预估字节数，非有限或非正值回退 1.0；`max_concurrent_jobs` 为进程内并发导出的许可数，0 回退 1。空间不足与并发占满分别返回 `40903`、`40902`（HTTP 409）。
- `import_capacity` 是导入侧的磁盘预检：在解包落盘前按「估计字节 × `safety_factor` + `min_free_bytes`」与目标文件系统可用空间比较，不足直接返回 `40904`（HTTP 409），避免解析到一半写满磁盘。`enabled` 默认 `true`；`min_free_bytes` 默认 `0`（不与导出共用 10 GiB 下限），`safety_factor` 默认 `3.0`——包体内是 xz/zstd 压缩的 blob，落盘是解压后大小，实测膨胀 1.5~5 倍。估计字节的来源：Cargo 用离线包清单声明的 `crates[].sizeBytes` 之和，rustup 多卷用清单 `volumes[].sizeBytes` 之和，单卷包用包文件自身大小。该预检只读取文件系统容量（Unix `statvfs`、Windows `GetDiskFreeSpaceExW`），不占用导出并发许可、不做预留，与 `export_capacity` 是两套独立语义。
- `export_retention` 以 `*-manifest.json` 为锚点整组清理多卷导出文件；`max_total_bytes = 0` 表示只按 TTL 清理，不限制总量。生产环境若单卷上限为 4 GiB（`rustup_repository.max_volume_size_bytes` 默认 4294967296），且可能同时保留多个导出任务，应显式设置 `max_total_bytes`（例如 10 个 4 GiB 卷预留 `42949672960`），避免多卷导出产物无限累积占用磁盘。
- `job_queue.enabled = false` 时队列不创建，提交入口直接把任务标记为失败并返回 `50301`，不再回退到不受并发约束的 `tokio::spawn`；`worker_count` 为进程内并发执行上限，`queue_capacity` 为待执行队列长度。
- `retry_count` 是**业务失败后的额外重试次数**（首次执行不计入），实际尝试上限为 `retry_count + 1`；处理器返回错误或 panic 都走同一条重试路径，等待时间为 `retry_backoff_ms × 2^(n-1)`，指数上限为 64 倍。
- `lease_ttl_ms` 是任务运行租约时长（默认 300000）：处理器每次 `Pending → Running` 的原子领取都把 `job.attempts` 加一并写入租约到期时间与进程级 `lease_owner`；执行期间每 `lease_ttl_ms/3` 续租一次，只续租 `lease_owner` 为本进程的任务；处理器 panic 时按重试预算退回 `Pending` 或写成 `Failed`，不会停留在 `Running`；优雅停机把本进程持有的 `Running` 任务退回 `Pending` 时同时把领取时自增的 `attempts` 减一，停机中断不计作一次失败尝试，不消耗重试预算。`recover_pending_on_startup` 为真时，启动先用一条条件更新把「`status = Running` 且租约为空或已过期」的任务退回 `Pending`（`RustupSync` 镜像行除外），再重新投递窗口内（`recover_lookback_ms`）的 `Pending` 任务，`attempts` 已用尽的任务直接标记失败；`rustup_sync_task` 的未完成任务单独恢复并重新投递队列。
- 同一任务的重复投递是幂等的：处理器只有在条件更新成功（`Pending → Running`）后才执行业务，抢不到直接返回。
- `[proxy.presets]` 的 `external_path` 不能为空；指向的 TOML 文件存在时整体替换内置预设，不存在时回退内置预设（启动日志记录 `source=builtin|external`）。预设校验失败（空列表、`id` 重复、四个端点任一为空、缺少 `hosts`）会使服务启动失败并返回 `50002`。样例见 `config/proxy-upstream-presets.example.toml`。
- `cargo.auth.enabled = true` 时，Cargo 客户端请求必须携带 `Authorization` token，认证失败按 `docs/protocols/http.md` 的 Cargo 错误格式返回并附 `WWW-Authenticate: Cargo login_url="{login_url}"`。
- `[webhook]` 控制供应链事件订阅的投递循环：`enabled = false` 时管理端 `/api/webhooks` 接口仍可用、事件仍写入 `webhook_delivery`，但后台循环不启动（等价「先攒后投」）；`dispatch_delay_ms` 为扫描间隔，`timeout_ms` 为单次 HTTP 投递超时，`max_attempts` 为单条记录最大尝试次数（含首次），`retry_backoff_ms` 为失败重试的指数退避基数（第 attempt 次失败后等待 `retry_backoff_ms × 2^(attempt-1)` 毫秒，单次等待上限 86400000 毫秒即 24 小时；配置值会被夹到 1..=86400000）。`dispatch_delay_ms`、`timeout_ms`、`max_attempts` 必须大于 0，否则启动即失败。`delivery_retention_ms` 控制终态投递记录（Succeeded/Failed）保留时长，默认 2592000000（30 天），0 表示不清理；后台循环每约 1 小时清理一次过期终态记录，Pending/Delivering 永不清理。签名算法为 `HMAC-SHA256(secret, timestamp + "." + body)`，请求头 `X-CrateStack-Signature: sha256=<hex>`、`X-CrateStack-Event`、`X-CrateStack-Delivery`、`X-CrateStack-Timestamp`。环境变量 `CRATESTACK_WEBHOOK__ENABLED` / `CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS` / `CRATESTACK_WEBHOOK__TIMEOUT_MS` / `CRATESTACK_WEBHOOK__MAX_ATTEMPTS` / `CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS` / `CRATESTACK_WEBHOOK__DELIVERY_RETENTION_MS` 可覆盖。
- `config/default.toml` 为每个可配置项标注了默认值、可选值与推荐值，是配置样例的权威注释版；必须与本节默认值逐项一致，修改默认值需同时改文档、配置样例与 `crates/cratestack-config/src/model.rs` 的 `Default` 实现。

## profile 语义

`deployment.mode` 取 `intranet` / `internet` / `mixed` / `auto`，各模式的开关矩阵与硬边界见
[../architecture/overview.md](../architecture/overview.md#部署模式)。本节只补配置层约束：

- `intranet` 是硬边界：即使单项配置为 true，也必须被模式覆盖为 false；被覆盖的是 `direct_upload_enabled`、
  `online_rustup_enabled`、`cargo_proxy_fetch_enabled`、`network_probe_enabled` 四项，`offline_lock` 不受影响。
- `direct_upload_enabled` 只约束 `PUT /api/cargo/{registry}/api/v1/crates/new`（Cargo publish 单制品直传，
  关闭时返回 400 `40002`）；离线包导入（`/api/repositories/**`、`/api/cargo-repositories/**`、
  `/api/rustup-repositories/**`、`/api/chunk-uploads/**`）与本地扫描（`/api/local-scans/**`）不受该开关约束。
- 模式切换只能通过重启完成，禁止运行期热切换。
- `deployment.mode = auto` 的探测结果按 `deployment.probe_cache_ttl_ms`（默认 300000 毫秒，0 表示每次重算）
  缓存；过期后先返回旧结果再后台重探测（stale-while-revalidate）。
- `auto` 在未启用 `network_probe_enabled` 或没有任何可探测上游时落到 `unknown`（环境 code 0），
  与 `intranet` 同样按内网安全策略关闭直传与外联；全部可达为 `internet`，部分可达为 `mixed`。

## 密钥处理

- `admin.auth.password`、`admin.auth.session_secret`、数据库密码等敏感项禁止写入仓库配置文件。
- 生产环境通过环境变量 `CRATESTACK_ADMIN__AUTH__PASSWORD`、`CRATESTACK_ADMIN__AUTH__SESSION_SECRET` 等注入；
  `--print-config` 对 `session_secret` 同样输出 `<redacted>`。
- 日志中必须脱敏，禁止打印 token 原文。
