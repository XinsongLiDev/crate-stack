# ADR 0001: Rust Server Architecture Baseline

What this document answers: The technology choices, layering boundaries, and external protocol principles for implementing the CrateStack server in Rust.

- Status: Accepted
- Date: 2026-11-28 (rewritten in Rust-native terms on 2026-12-04)

## Background

The server requires a runtime form suitable for intranet offline deployment, single-binary delivery, fast startup, and low memory usage. Cargo / rustup repositories involve large numbers of file streams, concurrent downloads, and verification, so the asynchronous model needs to be explicit and constraining.

## Decision

- Language: Rust edition 2024; `rust-toolchain.toml` pins 1.99.0, and the MSRV is determined by SeaORM 2 and sqlx 0.9 as `rustc 1.94`.
- Web: axum 0.8 + tokio 1; only `cratestack-api` / `cratestack-server` depend on axum.
- Data: SeaORM 2, supporting both PostgreSQL and SQLite backends (the backend is determined by the scheme of `database.url`, see [../architecture/database.md](../architecture/database.md)).
- Errors: unified `AppError` (`crates/cratestack-common/src/error/mod.rs`, hand-written `Display`/`Error` impl), with `cratestack-api` implementing the `IntoResponse` response mapping; `thiserror` is used only for module-level error types in `cratestack-platform`, `cratestack-infra`, and `cratestack-config`.
- Documentation: utoipa generates OpenAPI; logging: tracing, plain text by default and configurable as JSON; enums: a stable `int code` is used uniformly across JSON, the database, and cross-service transport.
- Directories: the database stores only relative paths; large files are staged through `tmp/`, verified with SHA-256, and atomically persisted.
- Deployment: `deployment.mode` uses `auto|intranet|internet|mixed` to express the operating boundary, and intranet mode forcibly disables online capabilities.

External protocols (HTTP paths, response structures, error codes, enum int codes, storage path semantics, import/export formats) take `docs/protocols/` as the single source of truth; when implementation and documentation disagree, they are updated together in the same change.

## Rationale and Alternatives

- Single-binary delivery, fast startup, and low memory suit intranet offline deployment; tokio's explicit asynchronous model suits constraining blocking calls and shared-state boundaries; the type system and `Result` propagation check error paths at compile time; using the same language as the Cargo / rustup ecosystem unifies protocol implementation and the test toolchain.
- Rejected a JVM server (deployment size and startup overhead do not satisfy intranet single-machine requirements) and replacing only the storage layer (cannot solve runtime model and delivery form issues).

## Consequences

- Positive: the deployment artifact is a single file; error paths are mostly discoverable at compile time; layered crate boundaries are clear, and domain logic does not depend on the HTTP framework.
- Negative: each migration for dual backends requires two dialect scripts, and native SQL must obtain the dialect through `db.get_database_backend()`; the team needs Rust async and ownership experience; SeaORM migrations require explicit scripts and idempotency tests.
