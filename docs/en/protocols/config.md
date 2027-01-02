# Configuration Items

## What this document answers

Rust-side configuration structure, key names, default values, validation rules, and deployment mode semantics.

## Why a single configuration struct

All configuration is centralized in the `Config` struct of `cratestack-config`, expressed in TOML with snake_case key names; there are no longer multiple environment profile files. A single struct can be `normalize`d + `validate`d once at startup, and any illegal value makes the process fail immediately, avoiding the situation where "configuration exists but never took effect" only surfaces on a request path; the deployment mode converges to one key `deployment.mode`, and the `intranet` hard boundary is enforced by code after loading instead of relying on operators to turn off switches one by one.

## Load order

1. Built-in defaults (`Config::default()`).
2. External configuration file: `-c` / `--config <path>` > `CRATESTACK_CONFIG=<path>` > `config/default.toml` relative to the process working directory; only one of the three is taken, with no whole-file merging.
3. Environment variable overrides: prefix `CRATESTACK_`, `__` denotes hierarchy (e.g. `CRATESTACK_SERVER__PORT=9090`), overriding only the 144 keys listed in "Available environment variable list"; environment variables for other keys are silently ignored.
4. Command-line overrides (`--host`, `--port`, `--mode`).

The later overrides the earlier; when the same key is given on both the command line and an environment variable, the command line wins. When the path specified by `-c` / `CRATESTACK_CONFIG` does not exist, startup fails; when the default path does not exist, it silently falls back to built-in defaults. Startup logs and `--print-config` print the actual source (e.g. `environment variable CRATESTACK_CONFIG=/etc/cratestack/config.toml`). The external configuration file is a partial configuration: write only the keys to change, keys that do not appear take built-in defaults, and merging is recursive by level; a known key with the wrong type or a misspelled field name fails startup due to `deny_unknown_fields`. Example:

~~~toml
[server]
port = 18111

[database]
max_connections = 33
~~~

Command-line arguments are defined in `apps/cratestack-server/src/cli.rs` with clap derive; `--key value` and `--key=value` are equivalent:

| Argument | Value | Purpose |
| --- | --- | --- |
| `-c`, `--config <path>` | File path | Specify an external config file replacing the default path; the path must exist, and the file may contain only some keys |
| `--host <address>` | IPv4 / IPv6 / hostname | Override `server.host` |
| `--port <port>` | 1-65535 | Override `server.port` |
| `--mode <mode>` | `auto` / `intranet` / `internet` / `mixed` | Override `deployment.mode` |
| `--print-config` | none | Print the effective config (TOML, password fields replaced with `***`) and exit without starting the service |
| `--version`, `-V` | none | Print `cratestack-server <version>` and exit |
| `--help`, `-h` | none | Print usage and exit |

Exit codes: `--help` / `--version` return 0 (stdout); unknown arguments, missing values, invalid values (e.g. `--port 0`, `--mode offline`) return 2 (stderr, with usage); configuration load or validation failure and port already in use return 1 (stderr, with configuration source). A load failure must exit immediately at startup; starting in a degraded state is forbidden. Example startup failure:

~~~text
failed to listen on 0.0.0.0:8080: port already in use
config source: config/default.toml (default path) + CRATESTACK_ environment variables
use --port <port> or CRATESTACK_SERVER__PORT=<port> to override, or use --host to rebind the address
find the occupying process: ss -ltnp 'sport = :8080'
specify an external config file: -c <path> or CRATESTACK_CONFIG=<path>
~~~

On Windows, the last hint is replaced with `netstat -ano | findstr :8080`, together with the PowerShell `Get-NetTCPConnection -LocalPort 8080 | Select-Object OwningProcess`.

## Available environment variable list

Environment variable overrides are explicitly implemented by `apply_env` in `crates/cratestack-config/src/loader/env.rs`: a descriptor table (environment variable name, target field, parse function) registers each key to override one by one, and the generic `apply_env_value` performs "read env var → trim and check emptiness → parse → assign" uniformly. **Only the 144 keys in the table below are overridden** (deduplicated count of environment variable names registered in `apply_env`, matching the table one-to-one); unlisted configuration keys (for example `proxy.presets.external_path`, `rustup_release_sync.bundled_catalog_path`, `cargo.auth.update_last_used_time`, `cargo.auth.verbose_error`) can only be changed via the configuration file, and setting them as environment variables is silently ignored. A whitespace-only value is treated as unset; a number/boolean parse failure exits at startup, and the error message contains the full environment variable name and the actual value.

| Config section | Environment variables |
| --- | --- |
| `server` (HTTP service) | `CRATESTACK_SERVER__HOST` · `CRATESTACK_SERVER__PORT` · `CRATESTACK_SERVER__PUBLIC_BASE_URL` · `CRATESTACK_SERVER__REQUEST_BODY_LIMIT_BYTES` · `CRATESTACK_SERVER__REQUEST_TIMEOUT_MS` · `CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS` · `CRATESTACK_SERVER__FORWARD_HEADERS` · `CRATESTACK_SERVER__SHUTDOWN_TIMEOUT_MS` · `CRATESTACK_SERVER__EMBED_WEB` |
| `search` (search) | `CRATESTACK_SEARCH__CACHE_MAX_ENTRIES` |
| `metrics` (host metrics) | `CRATESTACK_METRICS__SAMPLE_INTERVAL_MS` |
| `logging` (logging) | `CRATESTACK_LOGGING__FILE_ENABLED` · `CRATESTACK_LOGGING__CONSOLE_ENABLED` · `CRATESTACK_LOGGING__FORMAT` · `CRATESTACK_LOGGING__TIMEZONE` · `CRATESTACK_LOGGING__DIRECTORY` · `CRATESTACK_LOGGING__MAX_FILE_SIZE` · `CRATESTACK_LOGGING__ARCHIVE_AFTER_DAYS` · `CRATESTACK_LOGGING__MAX_TOTAL_SIZE` · `CRATESTACK_LOGGING__CLEANUP_INTERVAL_MS` |
| `database` (database) | `CRATESTACK_DATABASE__URL` · `CRATESTACK_DATABASE__USERNAME` · `CRATESTACK_DATABASE__PASSWORD` · `CRATESTACK_DATABASE__MAX_CONNECTIONS` · `CRATESTACK_DATABASE__MIN_CONNECTIONS` · `CRATESTACK_DATABASE__ACQUIRE_TIMEOUT_MS` |
| `storage` (storage) | `CRATESTACK_STORAGE__ROOT` · `CRATESTACK_STORAGE__USAGE_CACHE_TTL_MS` |
| `deployment` (deployment mode) | `CRATESTACK_DEPLOYMENT__MODE` · `CRATESTACK_DEPLOYMENT__OFFLINE_LOCK` · `CRATESTACK_DEPLOYMENT__DIRECT_UPLOAD_ENABLED` · `CRATESTACK_DEPLOYMENT__ONLINE_RUSTUP_ENABLED` · `CRATESTACK_DEPLOYMENT__CARGO_PROXY_FETCH_ENABLED` · `CRATESTACK_DEPLOYMENT__NETWORK_PROBE_ENABLED` · `CRATESTACK_DEPLOYMENT__PROBE_TIMEOUT_MS` · `CRATESTACK_DEPLOYMENT__PROBE_CACHE_TTL_MS` |
| `admin` (admin authentication) | `CRATESTACK_ADMIN__AUTH__ENABLED` · `CRATESTACK_ADMIN__AUTH__USERNAME` · `CRATESTACK_ADMIN__AUTH__PASSWORD` · `CRATESTACK_ADMIN__AUTH__USERS` · `CRATESTACK_ADMIN__AUTH__COOKIE_NAME` · `CRATESTACK_ADMIN__AUTH__SESSION_SECRET` · `CRATESTACK_ADMIN__AUTH__SESSION_TTL_MS` · `CRATESTACK_ADMIN__AUTH__COOKIE_SECURE` · `CRATESTACK_ADMIN__AUTH__VERBOSE_ERROR` |
| `cargo` (Cargo domain) | `CRATESTACK_CARGO__AUTH__ENABLED` · `CRATESTACK_CARGO__AUTH__LOGIN_URL` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_ENABLED` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_MAX_BYTES` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_FIRST` · `CRATESTACK_CARGO__MERGE__PROXY_INDEX_LOCAL_WAIT_MS` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_ENABLED` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_MIN_MINUTES` · `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_FILTER_ENABLED` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_ALLOWED` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_UNKNOWN_POLICY` · `CRATESTACK_CARGO__GOVERNANCE__LICENSE_EXEMPT_CRATES` · `CRATESTACK_CARGO__IMPORT__ALLOW_PARTIAL` · `CRATESTACK_CARGO__IMPORT__BATCH_SIZE` |
| `webhook` (Webhook) | `CRATESTACK_WEBHOOK__ENABLED` · `CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS` · `CRATESTACK_WEBHOOK__TIMEOUT_MS` · `CRATESTACK_WEBHOOK__MAX_ATTEMPTS` · `CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS` · `CRATESTACK_WEBHOOK__DELIVERY_RETENTION_MS` |
| `proxy` (upstream proxy and cache) | `CRATESTACK_PROXY__CONCURRENCY__MAX` · `CRATESTACK_PROXY__CONCURRENCY__CARGO` · `CRATESTACK_PROXY__CONCURRENCY__RUSTUP` · `CRATESTACK_PROXY__CONCURRENCY__ACQUIRE_TIMEOUT_MS` · `CRATESTACK_PROXY__FETCH__ENDPOINT_PLAN_CACHE_TTL_MS` · `CRATESTACK_PROXY__FETCH__HEDGE_ENABLED` · `CRATESTACK_PROXY__FETCH__HEDGE_DELAY_MS` · `CRATESTACK_PROXY__CARGO__UPSTREAM_INDEX` · `CRATESTACK_PROXY__CARGO__UPSTREAM_CRATES` · `CRATESTACK_PROXY__RUSTUP__DIST_SERVER` · `CRATESTACK_PROXY__RUSTUP__UPDATE_ROOT` · `CRATESTACK_PROXY__CACHE__CARGO_INDEX_TTL_MS` · `CRATESTACK_PROXY__CACHE__CARGO_INDEX_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_MANIFEST_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_TTL_MS` · `CRATESTACK_PROXY__CACHE__RUSTUP_UPDATE_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__GENERIC_TTL_MS` · `CRATESTACK_PROXY__CACHE__GENERIC_STALE_TTL_MS` · `CRATESTACK_PROXY__CACHE__CLEANUP_DELAY_MS` · `CRATESTACK_PROXY__CACHE__EXPIRED_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__ORPHAN_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__TMP_RETENTION_MS` · `CRATESTACK_PROXY__CACHE__MAX_TOTAL_BYTES` · `CRATESTACK_PROXY__CACHE__EVICTION_TARGET_PERCENT` · `CRATESTACK_PROXY__CACHE__MAX_TEXT_BYTES` · `CRATESTACK_PROXY__CACHE__LAST_ACCESS_UPDATE_INTERVAL_MS` · `CRATESTACK_PROXY__CACHE__STALE_WHILE_REVALIDATE` · `CRATESTACK_PROXY__CACHE__SWR_MAX_CONCURRENCY` · `CRATESTACK_PROXY__CACHE__SWR_QUEUE_CAPACITY` · `CRATESTACK_PROXY__HEALTH__ENABLED` · `CRATESTACK_PROXY__HEALTH__FAILURE_THRESHOLD` · `CRATESTACK_PROXY__HEALTH__COOLDOWN_MS` · `CRATESTACK_PROXY__HEALTH__PROBE_INTERVAL_MS` · `CRATESTACK_PROXY__HEALTH__EWMA_ALPHA` · `CRATESTACK_PROXY__HEALTH__NOT_FOUND_TTL_MS` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_MIN_BYTES_PER_SECOND` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_WINDOW_MS` · `CRATESTACK_PROXY__HEALTH__SLOW_SOURCE_INITIAL_WINDOW_MS` · `CRATESTACK_PROXY__RUSTUP__CLIENT_DIST_SERVER` |
| `chunk_upload` (chunked upload) | `CRATESTACK_CHUNK_UPLOAD__SESSION_TTL_MS` · `CRATESTACK_CHUNK_UPLOAD__CLEANUP_DELAY_MS` · `CRATESTACK_CHUNK_UPLOAD__DEFAULT_CHUNK_SIZE` · `CRATESTACK_CHUNK_UPLOAD__REQUEST_TIMEOUT_MS` |
| `export_retention` (export retention) | `CRATESTACK_EXPORT_RETENTION__TTL_MS` · `CRATESTACK_EXPORT_RETENTION__CLEANUP_DELAY_MS` · `CRATESTACK_EXPORT_RETENTION__MAX_TOTAL_BYTES` |
| `export_capacity` (export capacity) | `CRATESTACK_EXPORT_CAPACITY__MIN_FREE_BYTES` · `CRATESTACK_EXPORT_CAPACITY__SAFETY_FACTOR` · `CRATESTACK_EXPORT_CAPACITY__MAX_CONCURRENT_JOBS` |
| `import_staging` (import staging) | `CRATESTACK_IMPORT_STAGING__TTL_MS` · `CRATESTACK_IMPORT_STAGING__CLEANUP_DELAY_MS` |
| `import_capacity` (import capacity) | `CRATESTACK_IMPORT_CAPACITY__ENABLED` · `CRATESTACK_IMPORT_CAPACITY__MIN_FREE_BYTES` · `CRATESTACK_IMPORT_CAPACITY__SAFETY_FACTOR` |
| `job_queue` (job queue) | `CRATESTACK_JOB_QUEUE__ENABLED` · `CRATESTACK_JOB_QUEUE__WORKER_COUNT` · `CRATESTACK_JOB_QUEUE__QUEUE_CAPACITY` · `CRATESTACK_JOB_QUEUE__RETRY_COUNT` · `CRATESTACK_JOB_QUEUE__RETRY_BACKOFF_MS` · `CRATESTACK_JOB_QUEUE__LEASE_TTL_MS` · `CRATESTACK_JOB_QUEUE__RECOVER_PENDING_ON_STARTUP` · `CRATESTACK_JOB_QUEUE__RECOVER_LOOKBACK_MS` |
| `local_scan` (local scan) | `CRATESTACK_LOCAL_SCAN__ENABLED` · `CRATESTACK_LOCAL_SCAN__SYNC_REQUEST_TIMEOUT_MS` · `CRATESTACK_LOCAL_SCAN__IMPORT_INBOX_ROOT` · `CRATESTACK_LOCAL_SCAN__FIXED_DELAY_MS` · `CRATESTACK_LOCAL_SCAN__STABLE_QUIET_PERIOD_MS` · `CRATESTACK_LOCAL_SCAN__MAX_FILES_PER_RUN` · `CRATESTACK_LOCAL_SCAN__LEASE_TTL_MS` · `CRATESTACK_LOCAL_SCAN__BATCH_UPDATE_SIZE` |
| `rustup_download` (rustup download) | `CRATESTACK_RUSTUP_DOWNLOAD__MAX_CONCURRENT_DOWNLOADS` |
| `rustup_sync` (rustup sync statistics) | `CRATESTACK_RUSTUP_SYNC__COUNTER_REFRESH_DELAY_MS` |
| `rustup_release_sync` (rustup release catalog sync) | `CRATESTACK_RUSTUP_RELEASE_SYNC__ENABLED` · `CRATESTACK_RUSTUP_RELEASE_SYNC__OFFICIAL_RELEASES_URL` · `CRATESTACK_RUSTUP_RELEASE_SYNC__FIXED_DELAY_MS` · `CRATESTACK_RUSTUP_RELEASE_SYNC__INITIAL_DELAY_MS` · `CRATESTACK_RUSTUP_RELEASE_SYNC__BUNDLED_FALLBACK_ENABLED` |

## Top-level structure

Default values and comments for all keys are in `config/default.toml` (the authoritative example; an English annotated mirror is in `config/default.en.toml`, with identical keys and defaults); below is the structural skeleton and defaults that are easy to misread. Before tuning, read "Validation and runtime semantics": most illegal values fail at startup rather than degrading at runtime.

~~~toml
[server]
host = "0.0.0.0"                      # optional 0.0.0.0 / 127.0.0.1 / specific IP
port = 8080                         # 1..=65535 (0 fails startup)
# public_base_url = "http://localhost:8080"   # default null; optional valid HTTP(S) URL
request_body_limit_bytes = 8589934592   # 8 GiB
forward_headers = true
shutdown_timeout_ms = 30000    # total graceful shutdown budget (first half: background tasks, second half: in-flight requests)
request_timeout_ms = 30000     # max processing time per request, 0 means unlimited
embed_web = true               # whether the backend serves the compile-time embedded Web admin UI
[server.cors]
allowed_origins = []           # default empty (CORS disabled); production must list origins explicitly
[logging]
# File logging and stdout are two independent channels that can be combined freely; both false means silent.
# Byte sizes support B/KiB/MiB/GiB/TiB (1024) and KB/MB/GB/TB (1000); 0 means unlimited.
file_enabled = true
console_enabled = true
format = "plain"
timezone = "Asia/Shanghai"
directory = "./logs"
max_file_size = "50MiB"       # max size per file, 0 unlimited
archive_after_days = 15       # files older than this many days are archived as .gz; 0 disables compression
max_total_size = "1GiB"       # total log size limit under the directory, 0 unlimited
cleanup_interval_ms = 3600000 # archive and cleanup interval, must be greater than 0
[database]
# Defaults to SQLite (local single file, ready to start out of the box) or PostgreSQL; the backend is determined by the URL scheme, see docs/architecture/database.md
url = "sqlite://data/cratestack.db"
# url = "postgres://cratestack:cratestack@localhost:5432/cratestack"
# username = "cratestack"   # optional external credential; empty keeps the url userinfo; postgres only
# password = "s3cret"
max_connections = 8       # 4 to 8 by default for SQLite; 20 recommended for PostgreSQL
min_connections = 1       # forced to 1 under SQLite; 8 recommended for PostgreSQL
acquire_timeout_ms = 3000
[storage]
root = "./data"
fsync = false
usage_cache_ttl_ms = 60000    # cache for storage usage snapshots (fast/deep) and dashboard storage byte aggregation; 0 means recompute every time
[deployment]
mode = "auto"                 # auto | intranet | internet | mixed
offline_lock = false             # when true no probing is done and the three capabilities are all off; independent of mode = "intranet"
direct_upload_enabled = true
online_rustup_enabled = true
cargo_proxy_fetch_enabled = true
network_probe_enabled = true
probe_timeout_ms = 2000
probe_cache_ttl_ms = 300000
[admin.auth]
enabled = false
username = ""            # super user name; recommend injecting via CRATESTACK_ADMIN__AUTH__USERNAME
password = ""            # super user password; recommend injecting via CRATESTACK_ADMIN__AUTH__PASSWORD
users = []               # [{ username, password, role }], role takes SUPER_ADMIN/OPERATOR/VIEWER
cookie_name = "cratestack_admin"
session_secret = ""            # session signing key: at least 32 bytes when auth is enabled, independent of the login password; recommend injecting via CRATESTACK_ADMIN__AUTH__SESSION_SECRET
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
max_files_per_run = -1        # -1 means unlimited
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
# Proxy mirror presets: when the external TOML file exists it replaces the compile-time built-in presets entirely.
[proxy.presets]
external_path = "config/proxy-upstream-presets.toml"
[proxy.concurrency]
max = 128
# cargo / rustup inherit max by default; omitting means 128
# cargo = 128
# rustup = 128
# overall timeout waiting for a download concurrency slot, default 30000, 0 falls back to 30000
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
expired_retention_ms = 2592000000   # retention period for normal cache entries since last access
orphan_retention_ms = 2592000000    # retention period for orphan cache files
tmp_retention_ms = 86400000
max_total_bytes = 0           # 0 means unlimited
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
delivery_retention_ms = 2592000000   # terminal deliveries retained for 30 days, 0 disables cleanup
~~~

## Validation and runtime semantics

- **server / CORS / Web**: `server.request_timeout_ms` (default 30000, 0 unlimited) is the unified timeout budget for admin requests, but nine prefixes are excluded: `/api/chunk-uploads/**`, `/api/rustup-repositories/**`, `/api/cargo-repositories/**`, `/api/repositories/**`, `/api/local-scans/**`, `/api/rustup/dist/**`, `/api/rustup/update/**`, `/api/rustup/metadata-check`, `/api/cargo/**`; the remaining synchronous export/large-bundle import endpoints are still constrained (a large repository export or a 4 GiB single-volume import should raise this, e.g. to 600000 or set 0; prefer `POST /api/cargo-repositories/export-tasks` / `POST /api/rustup/export-tasks` for large bundles). The first five upload prefixes (including `/api/cargo/**`) are instead timed separately by `chunk_upload.request_timeout_ms` (default 300000, 0 unlimited); `/api/local-scans/**` is timed separately by `local_scan.sync_request_timeout_ms` (default 1800000, 0 unlimited; timeout returns `408` + `40801`; longer inbox scans and storage reconciliation use `POST /api/local-scans/tasks`); `/api/rustup/dist/**` and `/api/rustup/update/**` are backed by the proxy's own `read_timeout` and `download_total_timeout_ms` (cold-cache rustc ~84 MiB, rustup-init ~21 MiB, crate up to 256 MiB, avoiding `408` + `40801` on the first toolchain install); `/api/rustup/metadata-check` does not stack the global timeout, and the total duration of a single probe is bounded by the endpoint's `connect_timeout_ms`, the read idle timeout, and `response_timeout_ms` (the smaller of it and `read_timeout_ms`, default 30000), with results returned in candidate proxy order. The five upload prefixes also raise the request body limit to `server.request_body_limit_bytes` (default 8589934592, not subject to axum's default 2 MiB limit); the `/api/cargo/**` publish endpoints are separately limited per the Cargo protocol to metadata 1 MiB + crate 256 MiB + 8 bytes (reason: a 64 MiB chunk takes the full 30 seconds on an 18 Mbps link, and a single rustup volume can reach several GiB).
- **server / Web / CORS**: `server.embed_web` (default `true`) determines whether the embedded Web static routes are registered: when true it serves `/`, `/assets/**`, and the single-page application fallback (`/api/**` and `/swagger-ui/**` do not fall back), with artifacts compiled into the binary by `crates/cratestack-api/build.rs` at build time; when false these routes are not registered, the root path falls back to the unified JSON 404, and the frontend needs a separate static server. Before disabling, confirm the binary actually contains frontend artifacts (build order in [../operations/packaging.md](../operations/packaging.md)). `server.cors.allowed_origins` defaults to an empty array meaning CORS is disabled; each item must be a full origin starting with `http://` or `https://` (e.g. `https://repo.example.com`); `*` and forms missing the protocol fail at startup; production must use an explicit allowlist, and `CorsLayer::permissive()` is forbidden; the environment variable `CRATESTACK_SERVER__CORS__ALLOWED_ORIGINS` is comma-separated. Middleware order is requestId → access log → CORS → authentication → routing, see `docs/protocols/http.md`.
- **server.shutdown_timeout_ms** (default 30000): after receiving `SIGTERM` / `Ctrl-C`, the first half of the time is used to cancel background maintenance loops in parallel and gracefully shut down the job queue (waiting for in-flight tasks to complete; on timeout, `Running` tasks held by this process are returned to `Pending` and the lease/owner is cleared), and the remaining half waits for in-flight requests; if either phase times out, the process exits forcibly. Background tasks check the cancellation token at period boundaries; unfinished queue tasks and `rustup_sync_task` tasks are redelivered by the startup recovery flow.
- **logging**: `max_file_size` / `max_total_size` support adaptive units (bare number = bytes, `KiB/MiB/GiB/TiB` as 1024, `KB/MB/GB/TB` as 1000, decimals supported e.g. `1.5GiB`, invalid values fail at startup, 0 unlimited). File naming `cratestack-YYYY-MM-DD[.N].log`, with the sequence resetting across days; reaching the daily limit rolls by incrementing the sequence, and a single log record is never split. `archive_after_days = 0` disables compression; otherwise files older than the threshold and non-empty are compressed to `.gz` while keeping the original modification time, and empty files are deleted; compression writes a temporary file in the same directory and then atomically renames it, cleaning up the temporary file on failure, and skips when a `.gz` of the same name already exists; the file being written and the highest-sequence uncompressed log of the day (when no active path is explicitly passed) are protected by the maintenance task. When `max_total_size` is exceeded, the oldest logs are deleted in ascending modification-time order, preferring `.gz` at the same timestamp, always skipping the file currently being written. `cleanup_interval_ms` must be greater than 0; compression/cleanup runs periodically in `spawn_blocking` without blocking request threads; when `file_enabled = false`, no directory is created and no background task starts. The file channel writes to disk asynchronously via an independent `cratestack-log-writer` thread: tracing events are formatted on the calling thread and then enqueued line by line into a bounded queue (16384 lines; when full the line is dropped and counted, never blocking the calling thread), while writing to disk, rolling, and per-batch flushing are done by that thread. `console_enabled` controls the stdout channel, independent of `file_enabled` (containers can keep stdout only; both false means no output). stdout outputs ANSI colors according to terminal capability (`NO_COLOR` can disable them), and the file channel is always plain text with its own field formatter. `logging.format` accepts only `plain` (default) or `json` (ignoring case and surrounding whitespace; invalid values fail at startup; applies to both stdout and files). `logging.timezone` defaults to `Asia/Shanghai` (UTC+08:00), supporting IANA time zone names, `UTC`/`utc`, `local` (host local), and fixed offsets `+HH:MM`/`-HH:MM`/`+HHMM`/`-HHMM` (`-23:59` ~ `+23:59`); an empty string equals `local`, illegal time zones or offsets fail at startup; timestamps are RFC 3339 with offset (e.g. `2026-11-30T23:02:55+08:00`), and file slicing and expired archiving use that time zone's "day".
- **database**: the `database.url` scheme must be one of `postgres`, `sqlite`, otherwise startup fails (`unsupported scheme in database.url`); `database.max_connections` defaults to 8 (4 to 8 recommended for the single-file SQLite backend, 20 recommended for PostgreSQL with multiple instances or high concurrency), `database.min_connections` defaults to 1 (force-normalized to 1 under SQLite, 8 can be set for PostgreSQL), `acquire_timeout_ms` also serves as SQLite `busy_timeout`, and `\` in SQLite URLs is uniformly converted to `/` (on Windows you can write `sqlite://C:/data/cratestack.db`). Dialect details are in [../architecture/database.md](../architecture/database.md). `database.username` / `database.password` are optional **external credentials** (convenient for environment variable or secret injection, keeping passwords out of the configuration file and `--print-config` output): they are percent-encoded per RFC 3986 userinfo rules and merged into `url`, so `@`, `:`, `/`, `#`, `?`, spaces, and literal `%` need no manual escaping; when non-empty they override the inline credentials in `url`, and whitespace is treated as unset; they are only effective for `postgres`, and setting them on `sqlite:` fails startup (`the scheme \`sqlite\` of database.url does not support database.username / database.password; credentials can only be written in url`); when `url` cannot be parsed as a connection string, startup fails (`database.url cannot be parsed as a connection string`). When rendering `--print-config`, `database.password` is always replaced with `***`.
- **storage**: `storage.usage_cache_ttl_ms` defaults to 60000 (milliseconds), with 0 meaning recompute every time; it applies to two kinds of in-process snapshots (which do not overwrite each other): the low-IO snapshot of `GET /api/system/storage` (default) and the deep-scan snapshot (`scan=true`) each have an independent cache (low-IO is one `statvfs` + one aggregate SQL; deep scan walks all of `data/`); on a hit `cached` is `true`, while `durationMs` and `scannedAt` remain the last actual measurement values, and `refresh=true` forces recomputation and refreshes the current mode's cache; `storageBytes` of `GET /api/dashboard` `UNION ALL`s the four tables `artifact`, `crate_version`, `rustup_package_file`, `proxy_cache_entry` and sums deduplicated by `storage_path`, cached for the same TTL (there is no extra flag on a hit; only the value is guaranteed to stay unchanged within the TTL).
- **deployment**: the switch matrix and hard boundary of `mode` are in [../architecture/overview.md](../architecture/overview.md#deployment-modes). `intranet` is a hard boundary: even if individual settings are true, `direct_upload_enabled`, `online_rustup_enabled`, `cargo_proxy_fetch_enabled`, and `network_probe_enabled` must be forced to false, while `offline_lock` is unaffected; mode switching can only be done via restart, and runtime hot-switching is forbidden. `direct_upload_enabled` only constrains `PUT /api/cargo/{registry}/api/v1/crates/new` (returns 400 `40002` when off), and offline bundle import (`/api/repositories/**`, `/api/cargo-repositories/**`, `/api/rustup-repositories/**`, `/api/chunk-uploads/**`) and local scan (`/api/local-scans/**`) are not constrained. `deployment.probe_timeout_ms` defaults to 2000 (0 falls back to 5000); multiple targets are probed concurrently, and total duration depends on the slowest target; auto mode additionally uses `rustup_release_sync.official_releases_url` as a probe target. `deployment.probe_cache_ttl_ms` defaults to 300000, with 0 meaning re-evaluate every time; after expiry the endpoint first returns the previous result and refreshes asynchronously in the background (stale-while-revalidate), and refresh registration is deregistered by an RAII guard on task end/cancel/panic; at startup it warms up once immediately and then refreshes every `probe_cache_ttl_ms / 2` (minimum 10000 milliseconds). The cache key includes the deployment and proxy upstream configuration fingerprint, `rustup_release_sync.official_releases_url`, and the cache invalidation generation; changes to proxy repositories, bindings, or repository configuration advance the generation and clear the cache, and in-flight refresh results from an old generation do not pollute new reads; failure to read enabled proxy repositories does not fall back to configuration probing and is treated as an unknown environment. `auto` falls to `unknown` (environment code 0) when `network_probe_enabled` is not enabled or there is no probeable upstream, and like `intranet` disables direct upload and outbound access under the intranet security policy; all reachable is `internet`, partially reachable is `mixed`.
- **admin.auth / cargo.auth**: when `admin.auth.enabled = true`, at least one credential source must be configured (super user or account list), otherwise startup fails; `session_secret` is required when enabled and at least 32 bytes; usernames (including the super user) in `users` must not duplicate, and `role` takes `SUPER_ADMIN`/`OPERATOR`/`VIEWER`. `admin.auth.verbose_error` and `cargo.auth.verbose_error` both default to `false` (authentication failures do not return detailed reasons). When `cargo.auth.enabled = true`, Cargo client requests must carry an `Authorization` token; failures are returned in the Cargo error format of `docs/protocols/http.md` with `WWW-Authenticate: Cargo login_url="{login_url}"`; `update_last_used_time` defaults to true. `server.public_base_url` defaults to null, optional valid HTTP(S) URL.
- **cargo.import / cargo.merge**: `cargo.import.batch_size` must be greater than 0; when `cargo.merge.proxy_index_max_bytes` is 0 it falls back to `8388608` (8 MiB). `cargo.merge.proxy_index_local_first` (default true) starts reading upstream in the background when a local version already exists, waiting at most `cargo.merge.proxy_index_local_wait_ms` (default 400, 0 means no waiting); if upstream returns during the wait it merges normally, and on timeout/failure/exception it returns the local index first and continues refreshing the proxy cache in the background, so later requests hit the updated cache; when there is no local version it still reads upstream synchronously and propagates errors upward. The first crate downloaded via the proxy is returned to the client immediately after its cache lands on disk; domain table registration is performed by a background task, deduplicated by `registry:crate:version` and retried at most 3 times (backoff 200/400 ms), and on success clears the cache metadata domain-registration marker and invalidates the Cargo search and index caches.
- **cargo.governance**: when `cargo.governance.release_age_enabled = true`, only upstream proxy index version rows whose `pubtime` is less than `release_age_min_minutes` before now are dropped; local publishes and already cached proxy artifacts are unaffected; upstream rows missing `pubtime` or unparseable per RFC 3339 are always let through (logged at `warn`); `release_age_exempt_crates` names are matched after lowercase normalization, with empty entries ignored; this switch is off by default, and when off the index output is exactly the same as before; the index cache key is `{registry}:{governance fingerprint}:{index_path}`, where the fingerprint is a stable short digest of `ReleaseAgeFilter` (enable switch, minimum age, exemption list) — the first 16 hex characters of SHA-256; license filtering does not participate in index output and does not enter the fingerprint. When `cargo.governance.license_filter_enabled = true`, publish requests are evaluated against `package.license` in `Cargo.toml` as an SPDX expression before being written to storage: the `spdx` library parses and validates SPDX license/exception identifiers using crates.io-compatible rules (`ParseMode::LAX`); any matching branch of `OR` passing the allowlist succeeds, every segment of `AND` must match, and `WITH` exceptions only narrow the match scope (entries without an exception in the allowlist allow any exception, while entries with an exception must match exactly); aliases such as `GPL-3.0+` are normalized to the corresponding or-later identifier per the SPDX spec before matching; each `license_allowed` item can be written as `Apache-2.0` or `Apache-2.0 WITH LLVM-exception`; `license_exempt_crates` exempts the whole crate after lowercase normalization; when `package.license` is missing or the expression cannot be parsed, `license_unknown_policy` applies (`allow` passes, `deny` rejects); rejected publishes return HTTP 422 with error code `42201`, touching neither disk nor database; this switch is off by default. When `release_age_enabled` is enabled, `release_age_min_minutes` must be greater than 0; when `license_filter_enabled` is enabled, `license_allowed` must not be empty. List keys such as the environment variable `CRATESTACK_CARGO__GOVERNANCE__RELEASE_AGE_EXEMPT_CRATES` are comma-separated.
- **proxy.rustup / proxy.concurrency**: `dist_server` (default `https://rsproxy.cn`) and `update_root` (default `https://rsproxy.cn/rustup`) are the upstream origin roots; `client_dist_server` (default empty) is the download prefix written back into the client manifest, resolved with priority `client_dist_server` → `server.public_base_url` + `/api/rustup` → inferred from request headers (`X-Forwarded-Proto` + `X-Forwarded-Host` when `server.forward_headers = true`, otherwise `Host`) → `http://localhost:{server.port}/api/rustup`; intranet deployments must explicitly configure `client_dist_server` or `server.public_base_url`, otherwise manifest download addresses point at the client's own machine. `client_dist_server` only rewrites the three package address kinds `url`/`xz_url`/`zst_url` in the manifest and does not affect the `rustup-init` bootstrap path: bootstrap is determined by the client's `RUSTUP_UPDATE_ROOT` (official default `https://static.rust-lang.org/rustup`), pointing to `/api/rustup/update`; `RUSTUP_DIST_SERVER` only affects toolchain manifests and packages; neither reads `client_dist_server` (integration see [../operations/rustup-client.md](../operations/rustup-client.md)). A non-empty `client_dist_server` must be a full address starting with `http://` or `https://`, otherwise startup fails. `proxy.concurrency.max` falls back to 128 when non-positive; `cargo` and `rustup` inherit `effective_max()` when absent or 0. Acquiring a download concurrency permit does not occupy another permit while waiting for one: first acquire the capability (cargo/rustup) global semaphore, waiting first if the quota is exhausted; after getting the global slot, try the endpoint's `maxConcurrentDownloads` single-proxy slot; queueing for a single proxy does not occupy a global slot, and on failure the acquired permits are released and it returns to waiting; cancellation of waiting releases automatically and returns `50005`; waiting longer than `acquire_timeout_ms` (default 30000, 0 falls back to 30000) returns `40801` (HTTP 408) without leaking global or single-proxy permits. Rate-limit keys are isolated by protocol type, endpoint type, and upstream root, so index/artifact/rustup endpoints of the same proxy repository do not occupy each other's quota; the limiter is a process-level singleton, each instance in a multi-instance deployment has its own quota, and changing configuration at runtime requires a restart to take effect. Concurrent origin fetches for the same cache key use single-flight: registration is locked only during registration and cleanup, fetching and persistence happen outside the lock, waiters only wait for the result, and a failed or canceled initiator cleans up the registration and wakes waiters.
- **proxy.cache / proxy.fetch**: `proxy.cache.swr_max_concurrency` is clamped to `1..=1024`, `proxy.cache.eviction_target_percent` must be within `1..=100`, `proxy.cache.swr_max_concurrency` and `proxy.cache.swr_queue_capacity` must be greater than 0, and `proxy.cache.cleanup_delay_ms` must be greater than 0, otherwise startup fails; when `proxy.cache.stale_while_revalidate = true`, a hit on expired cache is refreshed asynchronously by the bounded `ProxyRevalidationQueue` executor, and once total admission is exhausted the old content is kept and returned directly without blocking requests; this section and `[proxy.concurrency]` are process-level runtime objects that do not change with configuration after first initialization. `proxy.fetch.endpoint_plan_cache_ttl_ms` defaults to 20000, with 0 disabling the endpoint plan cache; the cache stores unsorted effective endpoints by repository code + endpoint type, health ordering is applied on read, proxy configuration/binding/repository write operations immediately advance the generation and invalidate all plans, plans being computed during invalidation are not written back, and after a cache hit they are still reordered by current health state. `hedge_enabled` (default true) enables pairwise parallel racing for Cargo index and small-text origin fetches: each round selects at most two available endpoints in health order; when the first has not returned after `hedge_delay_ms` (default 400, 0 means start simultaneously), the next is started in parallel, the first success wins and cancels the loser (the loser does not count as a failure, writes no 404 negative cache, and takes no response cache write lock); if a failure occurs before the delay it immediately switches to the next endpoint; index origin fetches race only response headers, and the winner writes the cache exclusively; large file downloads remain serial by endpoint; when disabled, serial endpoint-by-endpoint fallback is restored.
- **proxy.health**: `proxy.health.failure_threshold` (default 3), `proxy.health.cooldown_ms` (default 30000), and `proxy.health.probe_interval_ms` (default 30000) must be greater than 0; `proxy.health.ewma_alpha` (default 0.3) must be within `(0.0, 1.0]`; when `enabled = false`, the original priority order is fully preserved with no circuit breaking; when `proxy.health.slow_source_min_bytes_per_second > 0`, `slow_source_window_ms` must be greater than 0; `slow_source_initial_window_ms` of 0 or greater than the statistics window takes effect as the statistics window; `proxy.health.not_found_ttl_ms` of 0 disables the 404 negative cache. Circuit-breaker state is shared in-process (each instance in multi-instance deployments is independent, cleared on restart): consecutive failures reaching the threshold open the circuit; after cooldown expires only one real request probe is allowed (success restores Closed, failure re-opens Open and doubles the cooldown, capped at 8× the base cooldown); Open endpoints are skipped. Ordering has hysteresis: when scores differ by no more than 500 ms the original priority is kept; each consecutive failure adds +10000 ms, and each slow-source failure adds another +20000 ms; successful requests with a response body of at least 64 KiB update the throughput EWMA, converted to a throughput penalty using a 256 KiB reference transfer size (capped at 60000 ms), ranking low-throughput sources later. Only real upstream errors count as consecutive failures: 404 (`ArtifactFileNotFound`), proxy upstream not configured (`CargoRepositoryZipMissingEntry`), and local upstream address/path validation failures (`CargoExportFileNameInvalid`) do not count. `not_found_ttl_ms` (default `300000`) controls the 404 negative cache, keyed by "endpoint type, upstream root and endpoint identifier + upstream request path"; health and circuit-breaker state are likewise isolated by endpoint type and upstream root, so the index endpoint of a proxy repository tripping the breaker does not affect artifact or rustup endpoints; only HTTP 404 is cached, and a successful response clears the corresponding entry; on a cache hit that endpoint skips the origin fetch, and when all endpoints hit it returns `40402` (`ArtifactFileNotFound`); after expiry it automatically re-fetches from origin; the negative cache is in-process (independent per instance, cleared on restart), with a maximum of 2048 entries, evicting least-recently-used when full, and entries expire when their TTL ends. `slow_source_min_bytes_per_second`, `slow_source_window_ms`, and `slow_source_initial_window_ms` (defaults `32768` bytes/second, `30000`, `10000` milliseconds; a lower bound of 0 disables) control slow-source throughput protection: streaming downloads compute average throughput per window, and falling below the lower bound aborts the current endpoint and immediately switches to the next proxy, with the error message prefixed "upstream download rate below lower bound: " and classified as the retryable `ProxyUpstreamError` (`50203`); when there is no data in the window, the read idle timeout still provides the fallback; this protection applies to rustup sync task downloads and proxy cache streaming persistence.
- **proxy.presets**: `external_path` must not be empty; when the TOML file it points to exists it replaces the built-in presets entirely (when the file is missing it falls back to the 13 built-in presets in `crates/cratestack-platform/src/proxy/preset.rs`; the startup log records `source=builtin|external`); preset validation failure (empty list, duplicate `id`, any of the four endpoints empty, missing `hosts`) makes the service fail startup and return `50002`. Sample in `config/proxy-upstream-presets.example.toml` (English annotated mirror in `config/proxy-upstream-presets.example.en.toml`).
- **chunk_upload**: `session_ttl_ms` and `cleanup_delay_ms` must be greater than 0; `chunk_upload.default_chunk_size` must be between `1048576–536870912` (shared by cargo chunk sessions and in-volume chunks of rustup): the default chunk size when creating a session without an explicit `chunkSize`; the frontend splits by the `chunkSize` returned from `GET /api/chunk-uploads/{uploadId}`, and in-volume chunks of rustup multi-volume sessions use the same value, returned to the client by `GET /api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks`; `request_timeout_ms` of 0 means unlimited, and it covers `/api/chunk-uploads/**`, `/api/rustup-repositories/**`, `/api/cargo-repositories/**`, `/api/repositories/**`, and `/api/cargo/**` (`/api/local-scans/**` does not get this timeout).
- **export_retention / export_capacity**: `export_retention.cleanup_delay_ms` must be greater than 0, and `max_total_bytes` must not be negative (0 means unlimited, cleanup only by TTL); multi-volume export files are cleaned up as a group anchored on `*-manifest.json`; in production, if the single-volume limit is 4 GiB (`rustup_repository.max_volume_size_bytes` defaults to 4294967296) and multiple export jobs may be retained at the same time, `max_total_bytes` should be set explicitly (e.g. reserve `42949672960` for ten 4 GiB volumes). `export_capacity.min_free_bytes` (default 10 GiB) is the disk space that must remain before exporting, `safety_factor` scales the estimated bytes (non-finite or non-positive falls back to 1.0), and `max_concurrent_jobs` is the number of in-process concurrent export permits (0 falls back to 1); insufficient space and full concurrency return `40903` and `40902` (HTTP 409) respectively.
- **import_staging / import_capacity**: `import_staging.cleanup_delay_ms` must be greater than 0. Before unpacking to disk, `import_capacity` compares "estimated bytes × `safety_factor` + `min_free_bytes`" with the target filesystem's available space, returning `40904` (HTTP 409) when insufficient; `enabled` defaults to `true`, `min_free_bytes` defaults to `0`, and `safety_factor` defaults to `3.0` (x bundle bodies are xz/zstd-compressed blobs, measured expansion 1.5–5×); estimated bytes come from: for Cargo, the sum of `crates[].sizeBytes` in the offline bundle manifest; for rustup multi-volume, the sum of `volumes[].sizeBytes`; for single-volume bundles, the bundle file's own size; `min_free_bytes` must not be negative, and `safety_factor` must be finite and greater than 0 (non-positive falls back to 1.0); when `enabled = false` the pre-check is skipped; it reads only filesystem capacity (Unix `statvfs`, Windows `GetDiskFreeSpaceExW`), occupies no export concurrency permit, and makes no reservation; it is a separate semantic from `export_capacity`.
- **local_scan / filesystem paths**: `fixed_delay_ms` and `lease_ttl_ms` must be greater than 0; `sync_request_timeout_ms` (default 1800000, 0 unlimited) applies only to the synchronous endpoints `/api/local-scans/import-inbox`, `/api/local-scans/rebuild-metadata`, `/api/local-scans/storage-reconcile`, not to asynchronous task endpoints; `local_scan.max_files_per_run` negative means unlimited, and 0 falls back to 200; `local_scan.sha256_parallelism` defaults to `4` (bounds concurrent hashing and blocking threads to control peak memory) and can only be `-1` (auto, derived from CPU cores) or `1..=32`, other values fail startup; `local_scan.batch_update_size` falls back to 500 when not greater than 0; when `import_inbox_root` is empty it takes `{storage.root}/import-inbox`. Startup validation: `storage.root` and `logging.directory` must be valid UTF-8, non-blank, and contain no NUL characters; `local_scan.import_inbox_root` may be empty, but when non-empty it must not consist only of whitespace and must not contain NUL characters, otherwise startup fails with a configuration error; relative paths resolve against the process working directory; `storage.root` is made absolute and normalized when constructing `LocalStorage`, and Windows and Linux use the same set of path rules.
- **search / metrics**: `search.cache_max_entries` defaults to 512 and must be greater than 0; it is the entry cap of each typed search cache instance (one `SearchCache<T>` instance per business namespace); it affects only in-process capacity, not the TTL (30 seconds) or LRU eviction (`moka`); the current value and total cache entry count can be observed in the `searchCacheMaxEntries` / `searchCacheEntries` fields of `GET /api/system/memory`. `metrics.sample_interval_ms` defaults to 5000 (milliseconds), with a minimum of 200 (below 200 fails startup: sysinfo CPU usage is the difference between two samples, and too short an interval makes readings meaningless), and is the background sampling period for host metrics of `GET /api/system/metrics`; sampling runs in `tokio::task::spawn_blocking`, reading system files such as `/proc/meminfo` and enumerating all mount points each time; going below 1000 is not recommended; request-side metrics (QPS, error rate, latency) are accumulated in real time by middleware and are unaffected by this setting.
- **rustup_release_sync / rustup_download / rustup_sync**: `rustup_release_sync.fixed_delay_ms` must be greater than 0; the bundled catalog is compiled into the binary, and `bundled_catalog_path` is only used for the `source` field display. `rustup_download.max_concurrent_downloads` is the global concurrency limit (default 12), and non-positive falls back to 4; the concurrency limit follows the configured value, and changing it at runtime takes effect immediately for new file tasks (semaphores are cached per configured value, and the same limit is shared within the process). `rustup_sync.counter_refresh_delay_ms` must be greater than 0: after an individual rustup sync file task finishes, it only writes the current instance's dirty-marker set, and that instance's background loop batch-refreshes task statistics at this period; tasks whose refresh fails are re-queued for the next period, and the dirty-marker cap is 10000; every 30 periods, `RUNNING` file tasks with no progress update for more than 5 minutes are reclaimed and re-queued.
- **job_queue**: when `job_queue.enabled = false`, the queue is not created and the submit entry marks tasks as failed directly and returns `50301`, without falling back to unconstrained `tokio::spawn`; `worker_count`, `queue_capacity`, and `recover_lookback_ms` must be greater than 0; `worker_count` is the in-process concurrent execution limit, and `queue_capacity` is the pending queue length. `retry_count` is the **number of extra retries after a business failure** (the first execution does not count), with an actual attempt cap of `retry_count + 1`; handler errors and panics both take the same retry path, waiting `retry_backoff_ms × 2^(n-1)`, with an exponential cap of 64×. `lease_ttl_ms` defaults to 300000 and falls back to 300000 when 0: each `Pending → Running` atomic claim increments `job.attempts` by one and writes the lease expiry timestamp and the process-level `lease_owner`; during execution the lease is renewed every `lease_ttl_ms/3`, renewing only tasks whose `lease_owner` is this process; on handler panic the task returns to `Pending` or is written as `Failed` per the retry budget, never staying in `Running`; when graceful shutdown returns this process's `Running` tasks to `Pending`, it decrements the `attempts` incremented on claim, so shutdown interruption does not count as a failed attempt and does not consume the retry budget. When `recover_pending_on_startup` is true, startup first uses one conditional update to return tasks with `status = Running` and a missing or expired lease to `Pending` (excluding `RustupSync` mirror rows), then redelivers `Pending` tasks within the window (`recover_lookback_ms`), and tasks whose `attempts` are exhausted are marked failed directly; unfinished `rustup_sync_task` tasks are recovered separately and redelivered to the queue. Duplicate delivery of the same task is idempotent: the handler runs business logic only after the conditional update (`Pending → Running`) succeeds, and returns directly if the claim fails.
- **webhook**: when `enabled = false`, the admin `/api/webhooks` endpoints remain usable and events are still written to `webhook_delivery`, but the background loop does not start (equivalent to "accumulate first, deliver later"); `dispatch_delay_ms` (scan interval), `timeout_ms` (single HTTP delivery timeout), and `max_attempts` (max attempts per record, including the first) must be greater than 0, otherwise startup fails; `retry_backoff_ms` is the exponential backoff base for failure retries (after the attempt-th failure wait `retry_backoff_ms × 2^(attempt-1)` milliseconds, a single wait capped at 86400000 milliseconds i.e. 24 hours, with the configured value clamped to `1..=86400000`); `delivery_retention_ms` controls the retention period of terminal delivery records (Succeeded/Failed) (default 2592000000 i.e. 30 days, 0 disables cleanup), and the background loop cleans expired terminal records about once an hour; Pending/Delivering are never cleaned. Signature algorithm `HMAC-SHA256(secret, timestamp + "." + body)`, request headers `X-CrateStack-Signature: sha256=<hex>`, `X-CrateStack-Event`, `X-CrateStack-Delivery`, `X-CrateStack-Timestamp`. Environment variables `CRATESTACK_WEBHOOK__ENABLED` / `CRATESTACK_WEBHOOK__DISPATCH_DELAY_MS` / `CRATESTACK_WEBHOOK__TIMEOUT_MS` / `CRATESTACK_WEBHOOK__MAX_ATTEMPTS` / `CRATESTACK_WEBHOOK__RETRY_BACKOFF_MS` / `CRATESTACK_WEBHOOK__DELIVERY_RETENTION_MS` can override them.
- **Cargo publish concurrency gate**: the in-process concurrency permit count for `PUT /api/cargo/{registry}/api/v1/crates/new` is 60% of `database.max_connections` (rounded down, at least 1), i.e. 4 at the default 8 connections, or 12 at the 20 connections recommended for PostgreSQL; exceeding the permits immediately returns HTTP 429 with error code `42901`, without queuing for a database connection; permits are held only while the publish transaction executes, and reading the request body and delivering webhooks do not occupy permits; this gate is process-level, so each instance in a multi-instance deployment counts independently.
- `config/default.toml` annotates default values, allowed values, and recommended values for every configurable item and is the authoritative annotated version; the English mirror `config/default.en.toml` translates comments only, and its keys and defaults must match the Chinese version. Both must match the defaults in this section item by item, and changing a default requires updating the documentation, the configuration samples, and the `Default` implementation in `crates/cratestack-config/src/model.rs` together.

## Profile semantics

`deployment.mode` takes `intranet` / `internet` / `mixed` / `auto`; the switch matrix and hard boundary are in [../architecture/overview.md](../architecture/overview.md#deployment-modes). This section only supplements configuration-layer constraints:

- `intranet` is a hard boundary: even if individual settings are true, they must be overridden to false by the mode; the overridden ones are the four items `direct_upload_enabled`, `online_rustup_enabled`, `cargo_proxy_fetch_enabled`, `network_probe_enabled`, while `offline_lock` is unaffected.
- `direct_upload_enabled` only constrains `PUT /api/cargo/{registry}/api/v1/crates/new` (Cargo publish single-artifact direct upload, returning 400 `40002` when off); offline bundle import (`/api/repositories/**`, `/api/cargo-repositories/**`, `/api/rustup-repositories/**`, `/api/chunk-uploads/**`) and local scan (`/api/local-scans/**`) are not constrained by this switch.
- Mode switching can only be done by restarting; runtime hot-switching is forbidden.

## Secret handling

- Sensitive items such as `admin.auth.password`, `admin.auth.session_secret`, and the database password must not be written into repository configuration files.
- In production, inject them via environment variables `CRATESTACK_ADMIN__AUTH__PASSWORD`, `CRATESTACK_ADMIN__AUTH__SESSION_SECRET`, etc.; `--print-config` likewise outputs `<redacted>` for `session_secret`.
- Logs must be redacted; printing raw tokens is forbidden.
