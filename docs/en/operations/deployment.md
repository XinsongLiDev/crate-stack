# Deployment and Operations

## What this document answers

Process topology, database backend, deployment modes, startup checks, graceful shutdown, capacity management, runtime metric definitions, log configuration, and common failure handling for the Rust version.
For building and release packages see [packaging.md](packaging.md); when deploying behind Nginx or another reverse proxy, first adjust the defaults that truncate large uploads according to [reverse-proxy.md](reverse-proxy.md).

## Process topology

There is currently only one process shape: the API and background tasks (sync, scan, cleanup, recovery) all run inside the same `cratestack-server` process, with entry points in `apps/cratestack-server/src/main.rs` (`register_handlers`, `recover_pending`, and the various `spawn_*` schedulers). **The `--worker-only` split mode is not implemented yet**: the command line supports only `--host`, `--port`, `--mode`, `--print-config`, `--version`, and `--help`; the config file is selected with `-c` / `--config` or `CRATESTACK_CONFIG` (see [../protocols/config.md](../protocols/config.md)); passing `--worker-only` fails startup because the argument is unknown.

Multiple instances share the same PostgreSQL and the same storage root; storage must support cross-process atomic rename. SQLite has a single writer and a file lock and does not support cross-process sharing; any multi-process layout **must** use PostgreSQL.

### Process-level constraints for multi-instance deployments

The following state is effective only inside a single process and is not shared between instances (the full list is in [../architecture/overview.md](../architecture/overview.md)):

- Proxy runtime shared state (`limiter`, `active_paths`, `revalidation_queue`, `presets` / `install_presets`, `probe_cache`, and the shared HTTP client pool in `crates/cratestack-platform/src/proxy/runtime.rs`) is held by `ProxyRuntime` inside `AppState`; `AppState` also holds shared chunk/rustup upload state, the rustup download limiter, and the in-memory SHA-256 digest cache. `[proxy.concurrency]` is a per-instance limit, not a cluster-wide limit; cache-cleanup avoidance and SWR revalidation only see paths registered by this instance, so only one cleanup process should run against a given storage root. After `AppState` is built, proxy config changes require a process restart to take effect.
- `[proxy.health]` health ordering and circuit breaking, the `/api/cargo` publish concurrency gate (`42901`), admin login failure throttling (`42902`), task-queue workers and lease renewal/shutdown recovery, runtime metric accumulation, and the network probe cache are all in-process state: each instance counts independently and recovers independently, and the state resets on restart.
- A task's `lease_owner` may only renew its lease or return `Running` tasks it owns; after an instance crashes, leftover leases wait until `job_queue.lease_ttl_ms` expires before another instance or the next startup recovers them.
- Local scan and the import inbox read each instance's local filesystem; when sharing a storage root, scanning should be triggered by a fixed instance or an external scheduler only, to avoid multiple instances modifying the same inbox concurrently.
- No cross-instance coordination components such as Redis or distributed locks are used; cluster-level rate limiting, login locking, or circuit breaking must be provided by an external gateway or scheduler.

The Web admin build artifacts are embedded into the same binary at compile time (see [packaging.md](packaging.md)): `/` serves the admin UI, `/assets/**` serves strongly cached resources, unmatched frontend routes fall back to `index.html`, and `/api/**` and `/swagger-ui/**` do not fall back. A single-host deployment needs only one executable and one configuration file, with no Nginx serving static files; disable this behavior with `[server] embed_web = false` (environment variable `CRATESTACK_SERVER__EMBED_WEB=false`).

## Database backends

| Backend | Suitable for | Key constraints |
| --- | --- | --- |
| PostgreSQL | Production, multi-process, high-concurrency sync and publishing | Requires version 14 or later |
| SQLite | Single host, small intranet deployments, development and evaluation | Single process; `data/cratestack.db` and its `-wal` / `-shm` files must stay in the same directory; back up with `VACUUM INTO` or by copying after stopping writes |

The backend is selected by the scheme of `database.url` (`postgres://` / `sqlite://`); connection parameters and dialect differences are in [../architecture/database.md](../architecture/database.md). On first startup, SQLite automatically creates the database and runs the migrations under `migrations/sqlite/`, requiring no preinstalled database component.

## Deployment modes

See [../protocols/config.md](../protocols/config.md). Production defaults to `deployment.mode = intranet` or an explicit `mixed`; using `internet` in a production environment without external network access is forbidden.

### Offline intranet import and index verification

`intranet` disables only **outbound network** capabilities (online rustup sync, upstream proxy fetching, network probing, and direct HTTP upload of a single Cargo publish artifact); it **does not affect offline bundle import or local-scan import**. `/api/repositories/**`, `/api/cargo-repositories/**`, `/api/rustup-repositories/**`, `/api/chunk-uploads/**`, and `/api/local-scans/**` are available in every deployment mode; under `intranet`, only Cargo publish (returns `40002`) and online sync/proxy fetching are rejected. Complete offline workflow:

1. Start: `cargo run -p cratestack-server` (default `database.url = sqlite://data/cratestack.db`; first startup creates the database and runs all migrations under `migrations/sqlite/`).
2. Populate: put `.crate` files into `{storage.root}/import-inbox/cargo-crates/`, rustup files into `rustup-files/`, and offline bundles into `cargo-bundles/` or `rustup-snapshots/`.
3. Import: `POST /api/local-scans/import-inbox`, body `{"dryRun": false}` (the default is a dry run and does not actually import); or set `local_scan.enabled` to true and let the scheduled scan do it (default interval `fixed_delay_ms = 3600000`).
4. Index: a successful import writes `crate_version` and the sparse index file `{storage.root}/cargo/index/{registry}/{xx}/{yy}/{name}`, and `GET /api/cargo/{registry}/{prefix}/{name}` is immediately readable (the index is calculated live from the database plus duplicate disk files; the request path does not depend on a rebuild).
5. Consume: point the client's `[source.crates-io]` at `sparse+http://<host>:<port>/api/cargo/{registry}/` to resolve and download.
6. Maintenance: `POST /api/local-scans/rebuild-metadata` verifies and repairs existing metadata from database records (it does not discover new files on disk); `POST /api/local-scans/storage-reconcile` reconciles disk with the registration tables, registers new crate/rustup files found only on disk, rebuilds snapshots from manifests, and reclaims missing records when indexable files exist under the corresponding storage subtree; both support `dryRun` and share the global scan lease; for long-running scans use the `POST /api/local-scans/tasks` async task and view its history in the task center. See the LocalScanController conventions in [../protocols/api.md](../protocols/api.md).

`GET /api/local-scans/config` returns `storageRootExists` / `hasCargoDir` / `hasRustupDir`; if any is false, create the directories under `storage.root` before scanning, otherwise rebuild and reconcile return `40905`.

## Startup checklist

1. Config is parsable: the config file is selected by `-c` / `--config` > `CRATESTACK_CONFIG` > `config/default.toml`, then overlaid with `CRATESTACK_*` environment variables and command-line overrides; `cratestack-server --print-config` prints the effective config (with secrets redacted) and exits without starting the service; the startup log prints the actual config source selected.
2. Database connectivity: the connection pool acquires a connection within `acquire_timeout`, and the migration version is up to date.
3. Storage root is writable and directories are ready: `tmp/` is created and probed with write-read-delete; `cargo/`, `rustup/`, `imports/`, `exports/`, and `tmp/` exist.
4. Built-in proxies and default repositories are ready: the startup log contains `内置代理与默认仓库已补齐` (a fresh database on first startup has `proxies=13 repositories=2 bindings=26`; an already configured database only fills in missing entries). Failure here does not abort startup; the log says `内置代理与默认仓库补齐失败，可稍后在管理端手工创建`, and in that case proxies and bindings must be created manually.
5. Port is bindable: `server.host:server.port` is free.
6. Mode consistency: under `intranet`, confirm all online switches are false.
7. Admin UI reachable: when `embed_web = true`, `curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8080/` should return `200`; `404` means the binary was compiled without `web/dist` (see build order in [packaging.md](packaging.md)); `401` means the auth allowlist was broken.

Failure of any item must abort startup and output an actionable error; degraded startup is forbidden.

## Health checks and runtime metrics

| Endpoint | Question answered | Authentication |
| --- | --- | --- |
| `GET /api/health` | Is the process alive? (liveness probe) | Anonymous |
| `GET /api/health/ready` | Are the database and storage available now? (readiness probe) | Anonymous |
| `GET /api/system/metrics` | How busy, how error-prone, and how much headroom does the host have? | Requires `[admin.auth]` credentials |
| `GET /api/system/memory` | Is the process's own memory growing abnormally? (RSS, peak, search cache entry count) | Requires `[admin.auth]` credentials |
| `GET /api/dashboard` | How many artifacts and bytes are in repositories? (business statistics, not disk usage; storage bytes cached by `[storage].usage_cache_ttl_ms`) | Requires `[admin.auth]` credentials |

`/api/health` answers only whether the process is alive and does not access the database or storage; it returns `200` with `data.status = "ok"` on success, and dependency failures do not affect it. `/api/health/ready` runs a database `SELECT 1` (2-second timeout) and verifies the storage root is writable; when all pass it returns `200` with `data.status = "ready"` and `data.checks = { database: "ok", storage: "ok" }`; any failure returns `503` with error code `50302` (`ServiceNotReady`) and still uses the unified error model. Readiness probes must not replace liveness probes, and neither endpoint should run expensive queries.

The Linux `/proc/self/status` read and Windows `GetProcessMemoryInfo` call for `GET /api/system/memory` both run on the `spawn_blocking` blocking thread pool and do not occupy async runtime threads; if the collection task exits abnormally it returns error code `50001` (HTTP 500). Field definitions are in the SystemEnvironmentController section of [../protocols/api.md](../protocols/api.md).

### Request-side metrics (real-time middleware accumulation)

Collected by `MetricsLayer` in `crates/cratestack-api/src/metrics.rs` at the outermost layer of the middleware chain, covering normal business responses, unmatched-route 404, method-not-allowed 405, authentication-rejected 401, single-request timeout (`server.request_timeout_ms`) 408 (error code `40801`, not 504), and panic fallback 500. The rolling window is fixed at 60 seconds (`WINDOW_SECONDS = 60`), bucketed per second; expired buckets are evicted as the window slides, and memory usage is independent of request volume.

- **The current request does not count itself**: the snapshot is generated before the response is sent, so `windowRequests` / `totalRequests` returned by the read endpoint exclude the current request; only `inFlight` includes it. A probe script that wants to count this request must run two rounds; when the process has been running for less than 60 seconds, `qps` is scaled by the actual elapsed seconds (`elapsed.clamp(1, 60)`); the error-rate denominator is the request count in the window, and the cumulative error rate is `totalErrors / totalRequests`.

### Host-side metrics (periodic background sampling)

Collected by `HostSampler` in `crates/cratestack-infra/src/metrics.rs` (`sysinfo` 0.40 with only the `system` and `disk` features enabled), driven by the `spawn_metrics_sampler` background loop with the period from `[metrics] sample_interval_ms`, default 5000 milliseconds.

- **The endpoint does not trigger live sampling**: requests read only the latest snapshot, and `sampledAt` is the time of that sample; if it stops advancing for a long time, the background sampling loop has stopped (the process is shutting down, or the `spawn_blocking` thread pool is permanently saturated).
- **CPU usage needs two samples**: `global_cpu_usage()` is the average since the previous refresh, and `MINIMUM_CPU_UPDATE_INTERVAL` is 200 milliseconds, so config validation enforces `sample_interval_ms >= 200`; the first sample is the average since process start, and only from the second period onward is it a true instantaneous value.
- **Sampling is a blocking call**: reading `/proc/meminfo` and enumerating mount points both block, so it must run inside `tokio::task::spawn_blocking` (AGENTS.md section 4).
- **`memory` is whole-machine memory, not process memory** (for process memory see `GET /api/system/memory`); **`disks` enumerates all mount points**, and in containers this usually includes all host mount points; when a sample fails, it is an empty array rather than null.
- **`available = false`** means sysinfo initialization failed (on a few platforms or restricted containers); in that case `cpu` / `memory` / `host` values are 0 and `disks` is empty, while request-side metrics remain available.

### Integrating external monitoring

This project has no `/metrics` Prometheus scrape endpoint and does not introduce Prometheus / OpenTelemetry dependencies. For long-term storage or alerting, use an external collector to periodically pull `GET /api/system/metrics` and convert it to your own time-series format:

```bash
# Admin API accepts only same-origin session cookies: log in for a cookie, then pull metrics with it.
curl -s -c /tmp/cratestack.cookie -H "Content-Type: application/json" \
  -d '{"username":"root","password":"<password>"}' \
  http://cratestack.example.com/api/admin/session >/dev/null
curl -s -b /tmp/cratestack.cookie http://cratestack.example.com/api/system/metrics \
  | jq '.data | {qps: .requests.qps, errorRate: .requests.windowErrorRatePercent, cpu: .cpu.usagePercent}'
```

Use a collection interval on the order of `sample_interval_ms` or larger (default 5 seconds): host readings already have 5-second granularity. Known boundaries: **no historical retention** (cumulative values reset when the process restarts), **cumulative counters are per-process** (each replica counts separately), **no per-path breakdown** (use access-log `latency_ms` to find slow endpoints), **disk metrics cover capacity only** (no IOPS, throughput, or inodes), **no network metrics** (the `network` feature is not enabled, which would significantly grow the dependency tree).

## Graceful shutdown

- On `SIGTERM` / `Ctrl-C`, stop accepting new requests and split the shutdown budget from `server.shutdown_timeout_ms` (default 30000): the first half cancels background maintenance loops in parallel and gracefully shuts down the task queue; the second half waits for in-flight requests to finish; if either phase times out, exit forcibly to avoid hanging long connections.
- Background maintenance loops exit at the next period boundary via the cancellation token; after shutdown begins, the task queue rejects new submissions, waits up to half the shutdown budget for in-flight tasks, aborts workers on timeout, and returns tasks still `Running` and owned by this process to `Pending`, clears leases and owners, and rolls back the `attempts` increment made at claim time (shutdown interruption is not counted as a failed attempt); the next startup's `recover_pending` then redelivers them. The real state of `RustupSync` lives in the `rustup_sync_task` table; on shutdown it is reset to `Pending` and active files are reset, and startup redelivers via the sync task recovery flow; startup recovery also converges leftover `STOPPING`/`CANCELING` tasks within the lookback window (reset active files and refresh counters to `STOPPED`/`CANCELED`) without redelivering them to the queue. The `RustupSync` row in the `job` table is only a mirror and does not participate in generic recovery.
- Temporary files being written are left in `tmp/` and handled by startup cleanup logic.

## Capacity and cleanup

| Resource | Control |
| --- | --- |
| Export artifacts | `export_retention.ttl_ms` + `export_capacity` triple protection (minimum free space, safety factor, concurrency) |
| Proxy cache | `proxy.cache.cleanup_delay_ms` periodic task: `expired_retention_ms` expiry eviction, `max_total_bytes` + `eviction_target_percent` capacity eviction, `orphan_retention_ms` orphan file reclamation (`rustup/update-cache/dist/**`, `client-manifests`, and active download paths are protected) |
| Import staging | `import_staging.ttl_ms` |
| Chunk uploads | `chunk_upload.session_ttl_ms` |
| Temporary files | `proxy.cache.tmp_retention_ms` (deletes files under `tmp/` with the `upload-` prefix older than the retention period) |

When free disk space is below `export_capacity.min_free_bytes`, export tasks must refuse creation and return an explicit error code.

Proxy download concurrency is controlled by `proxy.concurrency`: the `cargo` / `rustup` channels each have their own limit, inheriting `max` by default (default 128); each proxy repository is also constrained by endpoint `maxConcurrentDownloads`. The order of acquiring permits is fixed as **global capability semaphore first, then per-proxy permit**; waiting for a global permit does not hold any per-proxy quota. If waiting for a permit is cancelled, permits already acquired are released with the future and `50005` is returned; if the total wait exceeds `acquire_timeout_ms` (default 30000), the wait state is released and `40801` is returned. The limiter is a per-process singleton, so each instance in a multi-instance deployment has its own quota.

## rustup pull precheck and cache trimming

- Precheck before pulling: `POST /api/rustup/metadata-check`, body `{"channel": "stable", "proxySelectionMode": 1}` or `{"version": "1.79.0", "proxySelectionMode": 2, "proxyRepositoryIds": [3, 7]}`. The server concurrently fetches and parses `channel-rust-<channel>.toml` (or the specified version manifest) from each candidate proxy (an individual probe is bounded by the smaller of endpoint `response_timeout_ms` and `read_timeout_ms`, not combined with `server.request_timeout_ms`), returning `success`, `statusCode`, `elapsedMillis`, `version`, `fileCount`, `matrixEntryCount`, `message` per entry; `statusCode` is the upstream HTTP status code (unsigned integer directly from `reqwest::StatusCode::as_u16()`, or `null` when no response is received), used for troubleshooting to distinguish 404 (upstream lacks the version), 403 (credentials/rate limiting), and 5xx (upstream fault). `anySuccess = true` as soon as any proxy succeeds; one proxy's failure does not interrupt the others. The precheck is read-only against upstream, stores no snapshot, and can be repeated.
- Proxy order takes effect immediately: `ProxyService::effective_endpoints` queries the database by `priority ASC, id ASC` on every call with no process-level cache; after changing member order in Repositories and Members, the next new task and next precheck immediately use the new order; existing tasks snapshot the order into `rustup_sync_task_proxy` at creation, and reordering does not retroactively affect history tasks.
- Retry semantics: rustup sync task file downloads iterate candidate endpoints per round (reordered by `[proxy.health]` health state), trying each endpoint once per round and switching to the next immediately on any failure; after all available endpoints fail in a round, wait for the shortest backoff among remaining endpoints before the next round, for at most `max(retryCount + 1)` rounds (`retryCount` defaults to 1, i.e., each endpoint is tried at most 2 times). After an endpoint returns 404 (`ArtifactFileNotFound`), subsequent rounds for this file do not request that endpoint; the file is marked failed only after all endpoints fail, retaining `.part` for the next resume. The public proxy fetch path (Cargo proxy and rustup cold-request origin fetch) uses the same round strategy: each endpoint is tried once per round, and only after all available endpoints fail in a round does it wait for the shortest `retryBackoffMs` before the next round; on 404 (`ArtifactFileNotFound`) a negative cache is recorded and the endpoint is skipped in later rounds of this request; endpoint health state is shared in-process, skipping for `cooldown_ms` after consecutive failures reach `failure_threshold`, admitting one probe when cooldown expires, recovering on success and extending cooldown on failure (up to 8 times the base cooldown). 404 results also enter the in-process negative cache (`[proxy.health].not_found_ttl_ms`, default `300000` milliseconds, 0 disables): subsequent requests skip the same endpoint and path during the TTL and resume origin fetch after success or expiry; streaming downloads are also subject to slow-source protection (`slow_source_min_bytes_per_second` default `32768`, `slow_source_window_ms` default `30000`, `slow_source_initial_window_ms` default `10000`), aborting the current endpoint and switching to the next proxy when the window average throughput falls below the lower bound; health ordering combines EWMA latency, measured throughput (sampled only when the response body is at least 64 KiB), and slow-source failure penalties.
- Post-completion supplement: after a sync task reaches a terminal state (`STOPPED`/`SUCCESS`/`PARTIAL_FAILED`/`FAILED`/`CANCELED`), use `POST /api/rustup/sync-tasks/{taskId}/supplement` or the "Supplement" action on the Web sync task page to add platforms and components; the new task locks the source task's `resolvedVersion`, merges the existing platform and component scope, and reuses the source proxy snapshot (when no proxies are explicitly passed); already cached dist files are skipped and only the new scope is downloaded. The `rustup_package_file.selected` of the same snapshot is overwritten with the union of the source scope and added scope after supplement planning. Failed snapshots also support supplement and completion; after a successful completion, status is recalculated from selected files and restored to `SUCCESS`.
- Cache viewing, discovery, and trimming: `GET /api/rustup/cache` paginates a unified merged view — the three rustup namespaces in `proxy_cache_entry` (`4` dist, `5` update, `6` manifest), downloaded snapshot package files, and manifests under local `rustup/dist-cache/dist` — deduplicated by normalized `storage_path` (snapshot package file > proxy cache > local manifest), returning `summary.totalEntries` / `summary.totalBytes` and supporting filtering by `source`, `version`, `platform`, `component`, `fileType`; `GET /api/rustup/cache/discovery` directly parses locally cached manifests (excluding `client-manifests`) to list all pullable files and local cache state, with `downloadUrl` and `pullUrl` on each entry, without creating a sync task first; `GET /api/rustup/cache/entries/{source}/{id}/download` downloads a merged-view entry, `GET /api/rustup/cache/manifests/download?path=...` downloads a local manifest, both supporting `ETag` and `Range`. `POST /api/rustup/cache/trim` trims only `proxy_cache_entry` (`source = 1`), supporting exact deletion by `entryIds` (at most 500 per request) or batch trimming by `proxyRepositoryId` / `namespace` / `before`; `dryRun = true` deletes no files but returns real plan statistics (`deletedEntries` as the number to delete, `bytesFreed` as bytes to free), with planning and execution sharing the same predicates in `classify_trim_entries`. Files still referenced by snapshots, actively downloading (`active_paths`), or under the `rustup/update-cache/dist/**` bootstrap directory are always retained and reported in `retainedEntries`.
- Cold-request origin fetch: when a client requests a dist / update file never fetched locally, `RustupProxyService` directly uses upstream `fetch_object` and writes it into the proxy cache, so the next request hits the local cache; no sync task needs to be created beforehand. When proxy fetching a dist manifest, it immediately imports the cached manifest to create/complete snapshot metadata and invalidates the rustup search cache; fetched package files are automatically associated with the corresponding snapshot and counted as selected/downloaded; when a manifest is cached but package files are missing, a supplement can be started from the snapshot page or cache discovery page. Concurrent origin fetches for the same cache key are deduplicated by single-flight: only one initiator performs the upstream fetch while other requests wait for the result to become available without blocking on the fetch lock; the registry is locked only briefly during registration and cleanup, while fetch and persistence happen outside the lock; if the initiator fails or is cancelled, the registration is cleaned up and waiters are woken.
- The concurrency limit for rustup sync downloads is `rustup_download.max_concurrent_downloads` (default 12; non-positive values fall back to 4), with semaphore instances cached by configured value: changing config at runtime makes the new value take effect immediately for newly started file tasks, while in-flight tasks under the old limit finish naturally. Files are not all placed into the semaphore wait queue after enqueue; instead the scheduler first acquires a concurrency permit, then claims `QUEUED` files ordered by `updated_at DESC, id ASC` and marks them `RUNNING`; when no permit is available it redispatches after 500 milliseconds, and immediately dispatches the next one when a permit is released. Manual `retry-failed` while running requeues failed files as `PENDING` and refreshes `updated_at`, so they execute before ordinary queued files that have not started yet.

## Full cold-start verification in a container

Used to reproduce a "no cache on this machine" cold-start scenario: each round first clears local `data/` (including archive directories and local SQLite files), starts a fresh CrateStack service, then inside a container without preinstalled Rust pulls the rustup bootstrap, toolchains, and all Cargo dependencies from the local service and compiles, and finally starts a fresh background service in the container and runs the full integration suite.

- Image and orchestration: `docker build -f docker/Dockerfile.verify -t cratestack-verify:base .` (contains only curl, git, a build toolchain, and `xz-utils`, no Rust); `bash docker/verify/run-cold-round.sh sqlite` or `bash docker/verify/run-cold-round.sh postgres` sequentially clears and rebuilds `data/`, builds release `cratestack-server`, starts the local service with `CRATESTACK_SERVER__PORT` (default `18090`) and `CRATESTACK_SERVER__PUBLIC_BASE_URL=http://172.17.0.1:18090`, asserts the cold state (`/api/repositories` only has `hosted` and `rustup`; `/api/cargo/hosted/api/v1/crates`, `/api/rustup/snapshots`, `/api/rustup/channels`, `/api/jobs`, and `/api/rustup/cache` are empty; `data/` contains no files other than `cratestack.db`, `cratestack.db-wal`, and `cratestack.db-shm`; logs contain `数据库迁移完成` and the applied-migration count equals the number of `migrations/sqlite/*.sql` files), then runs the full `docker/verify/verify.sh` workflow inside the container and cleans up the service and newly created databases afterward.
- Parameters: `CRATESTACK_SERVICE_BASE` (default `http://172.17.0.1:18090`; containers must use the host IP rather than `localhost` or `127.0.0.1` to reach the host, and no path is allowed), `VERIFY_GIT_URL` (defaults to `git remote origin`; `localhost` / `127.0.0.1` is rewritten to `172.17.0.1`), `VERIFY_GIT_BRANCH` (default `main`), `VERIFY_RUST_VERSION` (default `1.99.0`), `VERIFY_TARGET` (default `x86_64-unknown-linux-musl`), `VERIFY_IMAGE` (default `cratestack-verify:base`). The PostgreSQL round also needs `VERIFY_PG_ADMIN_URL` (superuser connection string for creating/dropping databases) and `VERIFY_PG_URL_BASE` (application connection string without database name; the script creates two fresh databases `cratestack_cold_host_*` and `cratestack_cold_verify_*` and drops them afterward); if the host in `VERIFY_PG_URL_BASE` is `localhost` / `127.0.0.1` / `::1`, it is rewritten to the Docker bridge gateway when passed to the container (host PostgreSQL is reached from the container), while the host-local service still uses the original address.

```bash
# SQLite round
bash docker/verify/run-cold-round.sh sqlite

# PostgreSQL round (characters such as @, *, & in the password must be RFC 3986 percent-encoded)
VERIFY_PG_ADMIN_URL='postgres://postgres:<password>@127.0.0.1:5432/postgres' \
VERIFY_PG_URL_BASE='postgres://<user>:<password>@127.0.0.1:5432' \
bash docker/verify/run-cold-round.sh postgres
```

In-container steps (`docker/verify/verify.sh`): 0 assert the image has no Rust/Cargo/rustup; 1 download `rustup-init` from `$CRATESTACK_SERVICE_BASE/api/rustup/update` and install with `--default-toolchain none`; 2 install toolchains, components, and target platforms from the local service with `rustup toolchain install` and `rustup target add`; 3 replace `crates-io` in `$CARGO_HOME/config.toml` with local sparse registry `$CRATESTACK_SERVICE_BASE/api/cargo/hosted/`; 4 `cargo fetch --locked`; 5 `cargo build --workspace --locked --offline`; 6 start a fresh debug backend and assert migrations and default repositories; 7 run `cargo test --workspace --locked --offline --no-fail-fast` with `CRATESTACK_TEST_REQUIRE_DB=1`. The host service does not override `server.request_timeout_ms` (keeps the default `30000`).

### Cold-start cache reconciliation and explicit stable promotion

When the database is lost but the `storage.root` cache directories remain (or after offline import into a fresh service), restore business state in this order:

1. **Cache reconciliation**: after starting the empty database with `deployment.mode = "intranet"`, run `POST /api/local-scans/storage-reconcile` (body `{"dryRun":false}`). It scans `cargo/`, `rustup/dist-cache/`, and `rustup/uploads/`, registering Cargo versions/artifacts, rustup snapshots, and package files (exact versions, rolling channels, and date-versioned manifests are written to `requested_version` with the identity `1.99.0`, `stable`, or `stable-YYYY-MM-DD` respectively; the date-versioned channel's `version_key` also uses the date identity); with mode `intranet`, `GET /api/rustup/dist/channel-rust-stable.toml` still returns `404`/`40402`, because automatic rolling-channel recovery only applies to `stable`/`beta`/`nightly` sync snapshots, and a manually promoted exact-version snapshot (`channel = version`, `requestedVersion = 1.99.0`) is not promoted automatically.
2. **Explicit stable promotion**: read `GET /api/rustup/snapshots` for snapshot `id` and `syncMode`. For a snapshot with `syncMode = 2` (SELECTED), run `POST /api/rustup/channels/{snapshotId}/promote` with body `{"channel":"stable","scopeKind":1,"description":"cold-reconcile-promote-selected"}`; `scopeKind` defaults to `0` (FULL), which validates all `available = true` package files (including undownloaded, unselected metadata rows), returning `409`/`40901` "rustup 快照不完整：…" when uncached. `scopeKind = 1` validates only `selected = true` cached files and the minimum installation closure and generates the derived manifest `rustup/channel-scopes/{snapshotId}-<sha256 first 16 chars>.toml`, after which `channel-rust-stable.toml` returns 200.
3. **Offline bundle import**: for rustup v2 tar import without `channel-pointers`, passing `{"promoteChannels":["stable"]}` in `selection` can automatically promote stable after import (response `promotedChannels` lists successful channels); however, if the tar itself contains `channel-pointers.jsonl` (export default `includeChannelPointers` is true), import stores pointers from the bundle, so `promoteChannels` is skipped because a same-version pointer already exists (`promotedChannels = []`), and stable still points to the bundle's pointers. When "re-promote after import with guaranteed correct scope" is needed, the exporter should use `includeChannelPointers = false`, or explicitly call promote after import.
4. **Web default promotion scope**: the promotion dialog on the snapshot page and channel page presets the scope from the selected snapshot's `syncMode` — `syncMode = 2` defaults to "Sync selected scope" `scopeKind = 1`, others default to "Full snapshot" `scopeKind = 0`, and the user can still switch manually; the frontend default is computed by `defaultPromoteScopeKind` in `web/src/utils/rustup.ts`.

Example cold-start verification steps (assuming the service is at `http://127.0.0.1:18090`):

```bash
curl -sS -X POST http://127.0.0.1:18090/api/local-scans/storage-reconcile \
  -H 'Content-Type: application/json' -d '{"dryRun":false}'
curl -sS -X POST http://127.0.0.1:18090/api/rustup/channels/1/promote \
  -H 'Content-Type: application/json' \
  -d '{"channel":"stable","scopeKind":1,"description":"cold-reconcile-promote-selected"}'
curl -sSI http://127.0.0.1:18090/api/rustup/dist/channel-rust-stable.toml
```

Note: for a `syncMode = 2` snapshot that previously mistakenly selected the `rust` aggregate package for multiple targets, `derive_scope` derives `host_triples` only from package files with `package_name = "rust"` and removes `rust` from `components`, avoiding supplementing a zero-byte `rust` package for every target platform; if the selected scope contains only the `rust` package, `components` falls back to `["rust"]`. This logic lives in `derive_scope` in `crates/cratestack-rustup/src/snapshot_scope.rs`.

## Common failures

| Symptom | Troubleshooting |
| --- | --- |
| Exits immediately on startup | Config parse error, database unreachable, storage root not writable |
| Startup reports `AddrInUse` | The error already includes the actual listen address and config source; override with `--port` / `CRATESTACK_SERVER__PORT`; on Linux use `ss -ltnp` and on Windows use `netstat -ano` to find the occupying process |
| Config change has no effect | Use `--print-config` or the startup log line `配置加载完成 source=…` to confirm which file was selected; when both `--config` and `CRATESTACK_CONFIG` exist, the command line wins; keys not written take built-in defaults, which is expected |
| `/api/health` 503 | Connection pool exhausted or database down |
| Cargo fetch 404 | Registry not registered, index not generated, crate name case mismatch |
| rustup update failure | Missing dist cache, unreachable upstream, mode is intranet but no snapshot was preloaded |
| Sync task stuck in RUNNING | Worker not started, file-level lease not released, upstream timeout |
| rustup large-file download failure (0 B downloaded, SHA-256 mismatch, 504 Gateway Timeout) | The upstream link was cut mid-transfer. Endpoints use readTimeoutMs / downloadIdleTimeoutMs (idle timer, default 60000) to detect timeouts, not responseTimeoutMs; downloadTotalTimeoutMs defaults to 0 (no per-file total time limit, relying only on the downloadIdleTimeoutMs idle timeout). On interrupted transfer, retain tmp/rustup-download/{taskId}/{runToken}/{fileTaskId}.part for resume; only retry from scratch when the length matches but the digest does not. For persistent failures, increase those two timeouts, keep or raise retryCount (default 1, i.e., each proxy is tried at most 2 times), or switch to a higher-bandwidth proxy repository |
| Disk keeps growing | Exports not cleaned up, proxy cache not evicted, orphan files not reconciled |
| `sampledAt` stops advancing for a long time | Background sampling loop stopped: process shutting down or `spawn_blocking` thread pool saturated |

## Logging

- Output format is controlled by `[logging].format`: `plain` (default, plain text) or `json` (structured JSON with at least `timestamp`, `level`, `target`, `request_id`, `message`), applied to both stdout and file logs, overridable via `CRATESTACK_LOGGING__FORMAT`.
- Access logs are emitted on demand: 4xx/5xx failures and successful write requests (non-`GET`/`HEAD`/`OPTIONS`) emit one log line, while successful read-only requests are logged only when latency reaches 3000 milliseconds; successful static assets, session checks, and polling `GET` requests emit no access log by default. Logs contain `method`, `uri`, `status`, `latency_ms`, and `request_id`; failures use `WARN` and the rest use `INFO`. When a request exceeds `server.request_timeout_ms`, it returns `408` + `40801` and logs at `warn` level `请求处理超时`.
- Timestamp and file-date timezone are controlled by `[logging].timezone`, default `Asia/Shanghai` (Beijing time, UTC+08:00), overridable via `CRATESTACK_LOGGING__TIMEZONE`; supports IANA timezone names (automatic DST), `UTC`, `local`, and fixed offsets `±HH:MM` / `±HHMM`. Timestamps are output as RFC 3339 with offset, and files are split by natural day in the configured timezone.
- File logging and rotation are controlled by the `[logging]` section, writing by default to `./logs/cratestack-YYYY-MM-DD[.N].log`: rotate the sequence when a file exceeds `max_file_size` (default 50MiB), and create a new file at day rollover; non-empty logs older than `archive_after_days` (default 15 days) are compressed to `.gz` and keep their original modification time, while empty files are not archived; when the directory total exceeds `max_total_size` (default 1GiB), delete oldest files in ascending time order, preferring archives on ties. `file_enabled = false` disables file logging; `console_enabled` (default `true`) controls whether output also goes to stdout; the two are independent and can be combined freely, and when both are `false` no logs are output. The stdout channel keeps ANSI colors (disable with `NO_COLOR`), while the file channel is always plain text; `GET /api/system/logs/{file_name}` decodes with UTF-8 lossy conversion. `cleanup_interval_ms` (default 1 hour) must be greater than 0. File logging uses a dedicated background writer thread: tracing events are only formatted and enqueued by line on the calling thread (bounded queue of 16384 lines; when full, lines are dropped and counted, and one `warn` is logged), while disk writes, rotation, and per-batch flush are done by the `cratestack-log-writer` thread without blocking async threads; before process exit, all frontend handles are released and the writer flushes remaining buffered lines to disk. Byte-size settings support adaptive units; see [../protocols/config.md](../protocols/config.md) for details.
- Never output raw tokens, passwords, or cookies; sensitive fields are uniformly redacted as `***`.
