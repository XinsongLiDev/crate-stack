# ADR 0009: Splitting Liveness and Readiness Probes

What this document answers: Why `GET /api/health` remains liveness-only, why `GET /api/health/ready` is added to check the database and storage, and why readiness failure adds error code `50302` instead of reusing `50301`.

- Status: Accepted | Date: 2026-12-17

## Background

In the original implementation `GET /api/health` always returned `status: "ok"` without querying the database or storage; however, the deployment documentation described it as returning `503` when the database is unavailable and also called it a liveness probe. The two semantics conflict: putting dependency checks into `/api/health` would let a brief database hiccup trigger the orchestrator to restart a process that could still serve normally; without dependency checks, operations lack a readiness signal. `docs/operations/deployment.md` requires aborting startup if any startup check fails, but during runtime the database can still disconnect, the storage directory can be unmounted, or permissions can change.

## Decision

1. **Keep `GET /api/health` as the liveness probe**: it returns only the service name, version, and startup time, does not access the database, storage, or any external service, and always returns `200` on success; this endpoint must not perform heavy queries.
2. **Add the anonymous endpoint `GET /api/health/ready` as the readiness probe**:
   - Database: executes `SELECT 1` with a fixed 2-second timeout budget (`READINESS_DATABASE_TIMEOUT`); an uninitialized database connection, query failure, or timeout is all treated as not ready.
   - Storage: creates a unique probe file `.cratestack-readiness-probe-{pid}-{nanos}` under `storage.root`, writes and flushes it, then deletes it; a missing root directory, a non-directory, or an unwritable directory is treated as not ready; this filesystem operation runs through `spawn_blocking` and does not block async threads.
   - When both pass, it returns `200`, the unified response envelope, `data.status = "ready"`, and `data.checks = { database: "ok", storage: "ok" }`; when either fails, it returns `503` with the stable error code `50302` and no `data`. Underlying errors are recorded only as internal diagnostic sources, without exposing driver or path details to clients.
3. **Add error code `50302 ServiceNotReady`** (HTTP 503, default message "服务未就绪"), without reusing `50301 JobQueueUnavailable` (whose semantics are limited to job queue unavailability, and reusing it would force monitoring to distinguish failures by message text); `crates/cratestack-common/src/error/code.rs` and `docs/protocols/errors.md` are extended in sync.
4. **Both endpoints are anonymously accessible** (`ANONYMOUS_PATTERNS` in `crates/cratestack-api/src/auth.rs`); otherwise the probes cannot be used when authentication is enabled.

## Consequences

- Orchestrators should use `/api/health` to decide whether to restart a container and `/api/health/ready` to decide whether to route traffic; the two must not be interchanged.
- Each readiness probe call incurs one database round trip and one temporary file create/delete; the call frequency is controlled by the operations probe interval; the database query is bounded by a 2-second timeout and will not hang indefinitely.
- Endpoint and error code count assertions are pinned by `crates/cratestack-api/tests/openapi.rs`, `docs/protocols/api.md`, and `docs/protocols/errors.md`, so any change fails explicitly.
