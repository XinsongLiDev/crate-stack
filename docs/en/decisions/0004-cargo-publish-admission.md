# ADR 0004: Cargo Publish Concurrency Admission and Index Cache Invalidation

What this document answers: The concurrency admission policy for Cargo publish, the error code and sparse index cache invalidation granularity, and the cache eviction policy.

- Status: Accepted
- Date: 2026-12-05

## Background

- Concurrent publishing of different versions of the same crate: the `uk_crate_version_registry_name_semver` unique index guarantees version uniqueness; concurrent owner registration and artifact registration both use `ON CONFLICT DO NOTHING` to idempotently handle duplicate sha256 values.
- 1w+ concurrent submissions: each publish requires multiple database round trips (authentication, authorization, duplicate checks, transactional writes) and two blocking thread-pool tasks (extracting Cargo.toml, persisting to disk with SHA-256), while the database connection pool defaults to 8 connections (20 recommended for PostgreSQL) with a 3-second acquire timeout; without admission control, the 9th concurrent request queues and returns 500 after timing out. Batch publishing also repeatedly invalidates the registry-level index cache in full, collapsing the hit rate.

## Decision

1. Process-level admission: `AppState` holds an `Arc<Semaphore>`, with the permit count at 60% of `database.max_connections` (rounded down, at least 1; 4 with the default 8 connections, 12 with the 20 connections recommended for PostgreSQL); the publish handler attempts to acquire a permit before parsing the request body and immediately returns HTTP 429 with error code `42901` if it cannot.
2. The gate is process-level; multiple deployment instances count independently; no distributed rate-limiting component is introduced.
3. The sparse index cache is invalidated precisely per crate: `invalidate_crate(registry, crate)` deletes only the `{registry}:{index_path}` entry; publish and yank use precise invalidation, and only index rebuilds still invalidate in full.
4. `42901` (HTTP 429) is a stable error code, synchronized with `docs/protocols/errors.md` and the catalog test in `crates/cratestack-common/src/error/code.rs`.
5. Index cache eviction is changed to LRU: `IndexCache` maintains a monotonically increasing clock, and entries record `last_used`; before writing, expired entries are cleaned up, then when "entry count ≥ 512 or bytes + new entry > 64 MiB", entries with the smallest `last_used` are evicted one by one until the new entry fits; a hit refreshes `last_used`, and the TTL still starts from the write time.

## Rationale and Consequences

- Failing fast with 429 instead of returning 500 after waiting 3 seconds for a timeout lets clients back off and retry, and the server does not exhaust the connection pool; 40% of connections are reserved for read requests and background tasks, so index, search, and download are not starved during batch publishing.
- Precise invalidation briefly invalidates only a single key, avoiding the hit-rate collapse and doubled DB queries during batch publishing; LRU evicts only the coldest entries, avoiding `clear()` wiping hot indexes together with cold entries, keeping steady-state hit rate and memory usage predictable.
- Single-instance deployment is the primary case, and the in-process gate has zero dependencies; with multiple instances the global concurrency limit = number of instances × per-instance permits, which must be rate-limited at the reverse proxy.
- Cost: clients must back off and retry on 429 (a one-off 1w+ concurrent burst requires client-side rate limiting or switching to import/task queues); a single index entry exceeding 64 MiB cannot be cached and is rebuilt from the source on every read (normal crate indexes are far below this threshold).
