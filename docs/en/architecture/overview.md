# System Overview and Module Breakdown

## What this document answers

What CrateStack is, where its boundaries lie, which runtime components it consists of, and the crate boundaries, dependency direction, and responsibility division of the Rust workspace.

## Positioning

An enterprise-grade Rust dependency repository platform that provides the following in offline or restricted network environments:

- Private Cargo registry: crate publishing, sparse index, downloads, yank, owner management
- rustup toolchain mirror: dist / update dual channels, snapshot-based version management
- Upstream proxy cache: index and artifact caching for upstreams such as crates.io, rsproxy, tuna
- Repository import/export: Cargo repository bundles, rustup snapshot bundles, with multi-volume support
- Operations capabilities: task queue, local scan, storage reconciliation, dashboard, network environment probing, runtime metrics (CPU/memory/disk/load + QPS/error rate/latency)

## Capability boundaries

- Only provides repository capabilities for the Rust ecosystem (Cargo + rustup); it does not host other package managers.
- Large files do not enter the database: the database stores only metadata, status, digests, paths, tasks, and audits.
- Cargo and rustup are two independent protocol chains; never mix server-side protocol semantics for the sake of unified presentation.
- Storage prefers the local NIO filesystem; object storage is reserved for future extension through the `StorageService` abstraction.
- The management side is REST + JSON; file downloads return binary streams directly.

## Runtime topology

~~~text
cargo / rustup ──▶ HTTP edge (axum) ──▶ /api/cargo/{registry}/...
                                      ├──▶ /api/rustup/dist|update/...
                                      └──▶ Admin API
        ┌──────────────┬──────────────┐
     Cargo domain   rustup domain    Admin domain
        └──────────────┴───────┬──────┘
                               ▼
                 SQLite / PostgreSQL (metadata) + local filesystem (artifacts)
~~~

The background Worker and the API run in the same `cratestack-server` process (`--worker-only` split is not yet implemented, see [../operations/deployment.md](../operations/deployment.md)). In multi-instance deployments, each instance shares the same database and storage root, coordinates through the task table, and does not rely on in-process shared state.

Proxy runtime shared state is held and injected by `ProxyRuntime` inside `AppState` (`crates/cratestack-platform/src/proxy/runtime.rs`): `limiter` (Cargo / rustup download rate limiter, isolated by protocol / endpoint type / upstream root), `endpoint_plans` (effective endpoint plan cache, invalidated immediately by write operations on proxy repositories / bindings / repository configuration), `active_paths` (set of cache paths currently being written), `revalidation_queue` (SWR revalidation queue), `flights` (same-path single-flight origin fetch), `pending_registrations` (deduplication set for background crate domain registration), `presets` / `install_presets` (upstream preset registry), `probe_cache` (network probe cache), and the shared `reqwest::Client` pool in `crates/cratestack-platform/src/proxy/http_client.rs` (grouped by connection options such as endpoint timeout / redirect / TLS / UA / HTTP proxy, excluding the upstream root URL; Cargo and rustup sync and proxy requests share the same connection pool and TLS session). `AppState` also holds the chunk upload shared lock (`ChunkUploadSharedState`), the rustup multi-volume upload completion set (`RustupUploadSharedState`), the rustup download semaphore (`RustupDownloadLimiter`), and the SHA-256 in-memory digest cache (`Sha256MemoryCache`), injected through the service constructor's `with_*` methods; multiple application instances in the same process are independent and do not share them.

In multi-instance deployments, **each instance holds its own quotas and sets, with no sharing**: the download concurrency limit is a per-instance limit rather than a cluster limit, and cache cleanup avoidance can only see active paths registered by this instance (there should be only one cleaner per storage root). Rate limiting that must be consistent across instances must be placed in the database or an external coordination component. Configurations such as `[proxy.concurrency]` and `[proxy.cache]` are not re-read after `AppState` is constructed; runtime changes require restarting the process; `rustup_download.max_concurrent_downloads` is the exception: semaphore instances are cached by configuration value, and changing the value at runtime takes effect immediately for new tasks.

## Deployment modes

Controlled by configuration `deployment.mode`, with configuration-layer constraints in [../protocols/config.md](../protocols/config.md#profile-semantics). The mode determines the defaults of five capability switches:

| Mode | Semantics | Switch handling |
| --- | --- | --- |
| `intranet` | Hard boundary: no direct upload (single-artifact HTTP direct upload of Cargo publish), no online rustup, no proxy fetching, no network probing; offline bundle import and local scan import are unaffected | `direct_upload_enabled`, `online_rustup_enabled`, `cargo_proxy_fetch_enabled`, `network_probe_enabled` are forced to false even if individually configured true; `offline_lock` is not rewritten (it expresses "not even probing is done" and must be explicitly enabled separately when needed) |
| `internet` | Upstream access allowed; proxy cache and online sync available | All enabled by default |
| `mixed` | Mixed internal/external network; enabled item by item via switches | No forced override; per-item configuration applies |
| `auto` | Probes upstream reachability at runtime and falls into one of the above three | Probe results are cached per `deployment.probe_cache_ttl_ms` (default 300000 milliseconds) and re-probed with stale-while-revalidate after expiry; all reachable → `internet`, none reachable → `intranet`, partially reachable → `mixed`; if `network_probe_enabled` is not enabled or there is no probeable upstream, falls back to `unknown` (handled under the intranet security policy) |

### Offline intranet import and index verification

`intranet` mode disables **outbound network** capability, not **local file ingestion** capability. `deployment.direct_upload_enabled` only constrains the single-artifact HTTP direct upload path of Cargo publish (`PUT /api/cargo/{registry}/api/v1/crates/new`; failure returns 400 with error code `40002`); offline bundle import (`/api/repositories/**`, `/api/cargo-repositories/**`, `/api/rustup-repositories/**`, `/api/chunk-uploads/**`) and local scan (`/api/local-scans/**`) are not constrained by this switch, so full import and export remain possible under `intranet`. Offline import: put `.crate` files into `{storage.root}/import-inbox/cargo-crates/` and rustup files into `rustup-files/`, then call `POST /api/local-scans/import-inbox` (or enable periodic scanning via `local_scan.enabled`) to ingest them; afterwards Cargo clients can resolve and download directly from the `/api/cargo/{registry}/` sparse index. For the verified path, see [../operations/deployment.md](../operations/deployment.md#offline-intranet-import-and-index-verification).

## Non-goals

- No generic artifact repository (Maven / npm / PyPI).
- No Cargo dependency resolver; dependency information is based on the index rows uploaded by clients.
- No standalone desktop GUI client; the management interface is the `web/` subproject in the repository (Vue 3 + Element Plus), whose build output is served same-origin with the API by the reverse proxy.

## crate layout

| crate | Responsibility |
| --- | --- |
| `cratestack-common` | Unified responses, error codes, enum protocols, requestId, unified time source (`cratestack_common::time::now`), common types |
| `cratestack-config` | Configuration structures, loading and validation, command-line overrides, configuration snapshot rendering, deployment modes, defaults |
| `cratestack-infra` | Database (SeaORM), file storage, HTTP client, proxy fetching, cache |
| `cratestack-platform` | Platform-level domains such as repositories, proxy sources, bindings, tasks, and dashboard |
| `cratestack-cargo` | Cargo domain: index, publish, download, yank, owner, import/export |
| `cratestack-rustup` | rustup domain: dist/update mirror, snapshots, sync tasks, import/export |
| `cratestack-api` | axum routes, middleware, extractors, error mapping, OpenAPI |
| `cratestack-server` | Binary entry point: assembles configuration, logging, database, routes, background tasks |

## Dependency direction

~~~text
cratestack-server → cratestack-api → {cratestack-cargo, cratestack-rustup} → cratestack-platform → cratestack-infra → cratestack-common
cratestack-server → cratestack-config
~~~

Constraints:

- The dependency direction is one-way; circular dependencies are forbidden. When a circular dependency appears, do not work around it by reverse trait injection; re-divide the boundaries instead. `cratestack-common` does not depend on any internal crate.
- `cratestack-infra` depends only on `cratestack-common` and `cratestack-config` (the latter only for reading field definitions, such as logging and capacity thresholds) and must not depend on `cratestack-platform` / `cratestack-cargo` / `cratestack-rustup`.
- `cratestack-cargo` and `cratestack-rustup` do not depend on each other; shared capabilities go in `cratestack-platform`.
- Domain crates are unaware of HTTP; `cratestack-api` is the only crate depending on `axum` (except `cratestack-server`, which uses it to start listening), and the HTTP layer only does protocol conversion and authentication.
- Storage and database connections are uniformly provided by `cratestack-infra` (`LocalStorage`, `DatabaseConnection`, migrations and entities); cross-domain reuse decision rules (unique-key conflicts, capacity gates) also sink into `cratestack-infra`. Every crate must have clear responsibility boundaries, and cross-domain collaboration goes through explicit interfaces rather than shared mutable state.

## Domain module index

This lists only responsibilities, not endpoint counts or internal file names—for the endpoint list see [../protocols/api.md](../protocols/api.md); the single source of truth is the `#[utoipa::path]` declaration on route handlers.

`cratestack-platform` is divided into submodules by business domain; each submodule typically consists of `model.rs` (DTOs, enums, and field normalization) + `service.rs` (business orchestration):

| Submodule | Responsibility |
| --- | --- |
| `repository` | Local repository CRUD, proxy aggregate member validation, and configuration aggregate view |
| `proxy` | Proxy repository CRUD, upstream discovery, presets, bindings, connectivity probing, origin cache, cache governance, and background revalidation |
| `dashboard` | Console overview statistics (artifacts, versions, repositories, deduplicated storage bytes; storage bytes cached per `[storage].usage_cache_ttl_ms`) |
| `storage_usage` | Low-IO mode only does `statvfs` + one aggregate SQL; deep scan traverses the directory giving `unregisteredBytes` |
| `environment` | Deployment modes, network environment determination, and direct-upload/online capability checks; probe results are process-level cached with single-flight and stale-while-revalidate |
| `job` | Task lifecycle state transitions, list and detail queries; in-process queue (bounded channel + fixed workers + handlers registered by `JobType` + business-failure backoff retries + startup recovery); the `task` submodule provides the `JobTaskHandler` contract and generic skeleton |
| `admin` | Management authentication, stateless session token issuance, role and account management (protocol see [../protocols/auth.md](../protocols/auth.md)) |
| `artifact` | Artifact catalog search and download preparation |
| `search` | Search result cache `SearchCache<T>`: 7 typed instances, each with a 30-second TTL and 512 entries per instance; LRU capacity eviction is handled by `moka`, TTL is explicitly checked against the write time, and invalidation is triggered by `cratestack-api` write paths |
| `sha256_cache` | SHA-256 computation and mtime cache `Sha256MtimeCache`, including parallel indexing and 30-day expiry cleanup |
| `webhook` | Supply-chain event subscriptions: event types and delivery status, HMAC-SHA256 signatures via the `hmac` crate, subscription cache, due delivery, and backoff retries |
| `local_scan` | Local scan cross-domain delegation protocol, letting `cratestack-cargo` drive inbox traversal and `cratestack-rustup` inject rustup steps without depending on each other |
| `seed` | Startup seeding: fills in proxy repositories, the default local repository, and bindings from built-in presets without overwriting existing configuration |

`cratestack-cargo` and `cratestack-rustup` are internally split by responsibility; the sync tasks of `cratestack-rustup` are split under the `sync_task/` submodule into query, control, main loop, and download.

The definition of a "Rust version" (rolling channels `stable`/`beta`/`nightly`, dated channels `stable-2024-01-01`, exact versions `1.99.0` and `1.99.0-nightly`; allowed character set `[0-9A-Za-z._+-]`, case-insensitive and uniformly lowercased) **has only one implementation**, in `crates/cratestack-rustup/src/version.rs`: `normalize_version`, `is_valid_version`, `extract_version`, plus `is_rolling_channel` / `is_dated_channel` / `is_exact_version` / `ROLLING_CHANNELS`. Both manifest identity parsing in `path.rs` and manifest body parsing in `manifest.rs` call this module; maintaining separate regex or character-set copies is forbidden. Helpers within the same domain also exist only once: `normalize_hash` in `crates/cratestack-rustup/src/digest.rs`, `trim_to_none` and `normalize_keyword` in `crates/cratestack-rustup/src/path.rs`, and `normalize_short_version` (which appends `.0` to short versions in release directories) in `version.rs`; `release_service`, `snapshot_service`, `snapshot_sync`, `local_scan`, and `bundle` all import the above implementations, and each call keeps its own log wording, error codes, and error-handling semantics.

The `routes/` directory of `cratestack-api` corresponds one-to-one with `cratestack-platform` submodules; routes only do parameter extraction and response wrapping, business rules always stay in the platform domain, and writing SQL or transactions directly in handlers is forbidden.

### `cratestack-api` internal structure

- `crates/cratestack-api/src/`: `router.rs` merges all domain routes and applies common middleware and the authentication layer; `auth.rs` management authentication middleware (level gate + permission set dual condition, result written into request extensions); `permission.rs` mapping table `required_permission` (anonymous paths and cargo protocol paths return `None`); `cargo_auth.rs` Cargo publish token authentication and `PUBLIC_PATTERNS`; `local_scan_support.rs` injects the `RustupLocalScanService` delegate; `http_util.rs` provides `header_str` and `public_base_url` / `inferred_base_url` / `fallback_base_url` (the sole entry point for external address derivation, calling `cratestack-cargo`'s `resolve_public_base_url` underneath); `web_assets.rs` hosts the embedded Web management UI (static assets, strong ETag/304, single-page-application fallback; the asset table is generated by `build.rs` at compile time from `web/dist`).
- `crates/cratestack-api/src/background.rs`: background scheduled tasks—chunk upload cleanup, export retention cleanup, import staging cleanup, local scan scheduling, rustup multi-volume cleanup, official release catalog sync, proxy cache governance, SHA-256 cache cleanup, rustup sync task statistics refresh, Webhook event delivery, network environment probe warm-up, runtime metrics sampling; loop timers uniformly use `MissedTickBehavior::Delay` through `new_ticker`, so a round exceeding the period is not run back-to-back.
- `crates/cratestack-api/src/file_response.rs`: binary responses, ETag/304, Range/206/416; `file_response_with_cache` is the sole exit for all download endpoints.
- `crates/cratestack-api/src/openapi/`: OpenAPI 3.1 and Swagger UI (`GET /api/openapi.json`, `/swagger-ui*`), see the "OpenAPI documentation" section of [../protocols/api.md](../protocols/api.md). Components are derived from each crate's DTOs via `#[derive(ToSchema)]` and registered in `schema/mod.rs` with `register::<T>()`; `utoipa` is an optional dependency of `cratestack-platform` / `cratestack-cargo` / `cratestack-rustup`, DTOs declare `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`, and `cratestack-api` enables each crate's `openapi` feature when depending on them (see `docs/decisions/0008-task-openapi-and-test-scope.md`); the path list is sourced from the same axum routes, and component contract drift is covered by the `$ref` resolvability and reachability assertions in `crates/cratestack-api/tests/openapi.rs`.

## Directory conventions

~~~text
cratestack/
  crates/{cratestack-common,cratestack-config,cratestack-infra,cratestack-platform,cratestack-cargo,cratestack-rustup,cratestack-api}/
  apps/cratestack-server/    # binary
  migrations/                # migration scripts, YYYYMMDDHHMMSS_name.sql
    sqlite/                  # SQLite dialect migrations, version numbers correspond one-to-one with the parent
  docs/                      # single source of truth
~~~

## Verification requirements

- After modifying `cratestack-common`, `cargo test --workspace` must be run.
- When adding a crate, its responsibility must be registered in this document and in the crate's `README.md`.
- Property tests are uniformly placed in each crate's `tests/properties.rs`, and **proptest / quickcheck are not introduced**: the offline environment cannot add dependencies, so instead small domains are exhaustively enumerated (pagination parameters, crate names, version numbers, archive formats, path normalization candidates) with invariants asserted one by one, executing deterministically with broader coverage than random sampling. Run with `cargo test -p cratestack-common -p cratestack-cargo -p cratestack-rustup --test properties`.
- Benchmarks run only locally and **do not enter CI**: `crates/cratestack-cargo/benches/hot_paths.rs` and `crates/cratestack-rustup/benches/hot_paths.rs` cover per-request hot paths such as index path derivation, version constraint matching, `Cargo.toml` parsing, multi-volume planning, rustup path normalization, and manifest identity parsing, run with `cargo bench -p cratestack-cargo` / `cargo bench -p cratestack-rustup`. **criterion is not introduced** (it would pull in plotters and rayon); benchmark bodies time directly with `std::time::Instant` and prevent optimization with `std::hint::black_box`, with zero new dependencies; each benchmark first runs a warm-up at 1/10 of the iteration count before formal timing, outputting `ns/op` and `ops/s`; absolute values are not comparable across machines, so only compare values before and after a change on the same machine; CI does not run benchmarks (without a historical baseline, regressions cannot be asserted).
