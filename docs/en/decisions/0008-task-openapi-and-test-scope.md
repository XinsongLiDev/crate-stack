# ADR 0008: Trade-offs for Task Orchestration, OpenAPI Components, and Test Infrastructure

What this document answers: Why local scanning and chunked uploads are not migrated to `JobTaskHandler`, why OpenAPI components are uniformly derived with `#[derive(ToSchema)]`, why benchmarks run only locally and not in CI, why several process-level singletons are retained, and why duplicate versions remain among dependencies.

- Status: Accepted | Date: 2026-12-12

## 1. Local scanning and chunked uploads are not migrated to `JobTaskHandler`

- Local scanning (`crates/cratestack-cargo/src/local_scan/runner.rs`) accepts only tasks with `Pending` status and a `JobType` among the three scan types; its progress starts at 1 (the skeleton starts at 5), success depends on the result `failed > 0` rather than returning `Err`, and the failure text is fixed as "存在失败条目，请查看任务结果明细"; chunked upload (`crates/cratestack-cargo/src/chunk_upload/mod.rs`) is driven by the **upload session**, the task `request_json` only contains `uploadId`, completion determination must read the session manifest, and `dispatch` and `remove_completing` have additional side effects.
- Forcing unification would require adding three kinds of hooks to the skeleton — "whether start is allowed", "success determination", and "additional side effects" — and the skeleton would degenerate into a collection of branches. **Conclusion**: both keep hand-written lifecycles, and the skeleton (`crates/cratestack-platform/src/job/task.rs`) carries only tasks driven by pure `job`.

## 2. OpenAPI components are derived from DTOs and isolated by feature

- External DTOs use `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`, no longer hand-writing schemas or `use utoipa::ToSchema;`; `utoipa` is an optional dependency of `cratestack-platform`, `cratestack-cargo`, and `cratestack-rustup`, disabled by default, each declaring `openapi = ["dep:utoipa"]`; `cratestack-api` enables `features = ["openapi"]` on the three, and `components()` in `openapi/schema/mod.rs` registers them with `register::<T>()`.
- Request bodies for each domain use `json_body(reference("DTO name"), required)`; health check responses with no corresponding Rust structure (`routes/system.rs`) keep inline hand-written schemas; internal intermediate structures such as `CargoRepositoryExportSelection` are neither derived nor registered. The domain layer does not depend on axum, and schema field names, optionality, and `required` are guaranteed by the same structure definition.
- `openapi_references_are_resolvable`, `openapi_schemas_are_reachable_from_paths`, and `openapi_document_exposes_all_paths` in `crates/cratestack-api/tests/openapi.rs` pin resolvability, reachability, and path/operation/schema counts. Cost: when building the API with `openapi` enabled, domain crates still compile `utoipa`, and new DTOs need `cfg_attr`.

## 3. Benchmarks run only locally, with no CI gate

- No `criterion` is introduced and benchmarks are not put into CI: without historical baselines, benchmarks cannot assert regressions. `crates/cratestack-cargo/benches/hot_paths.rs` and `crates/cratestack-rustup/benches/hot_paths.rs` use `std::time::Instant` + `std::hint::black_box`, with zero new dependencies (`criterion` would pull in plotters and rayon); both crates' `Cargo.toml` each declare `[[bench]]` (`name = "hot_paths"`, `harness = false`).
- They cover per-request hot paths: sparse index path derivation and reverse parsing, `semver` constraint matching, `Cargo.toml` parsing, multi-volume planning, rustup proxy path normalization, and manifest identity parsing; they output `ns/op` and `ops/s`, and **absolute values are not comparable across machines**. Property tests are implemented by exhaustive enumeration over small domains, without introducing `proptest`.

## 4. Process-level state boundary (revised 2026-12-27)

To prevent multiple application instances in the same process (integration tests each with their own database schema) from contaminating each other, the original `OnceLock` singletons are changed to be held by `AppState` or service state objects and injected via `with_*` constructors; domain services constructed standalone get a private instance by default. State remains within the process and is not shared across instances; rate limiting consistent across instances still requires a database or an external coordination component.

| State | Current ownership | Description |
| --- | --- | --- |
| `Sha256MemoryCache` (formerly `GLOBAL_MEMORY`) | `AppState::sha256_memory` / `Sha256MtimeCache::with_memory_cache` | Shared in-memory digest cache within the same application instance, isolated between instances |
| `DUMMY` (`crates/cratestack-platform/src/admin/user.rs`), `LEASE_OWNER` (`crates/cratestack-platform/src/job/lifecycle.rs`) | `LazyLock<String>` process constants | Fixed dummy hash for timing-attack protection; process lease identity (isolated in tests with `with_lease_owner`) |
| `ChunkUploadSharedState` (formerly `COMPLETING` and `MANIFEST_LOCK`) | `AppState::chunk_upload_state` / `ChunkUploadService::with_shared_state` | Protects concurrent submission of the same upload session and read-modify-write of `manifest.json` |
| `RustupUploadSharedState` (formerly `COMPLETING`) | `AppState::rustup_upload_state` / `RustupMultiVolumeUploadService::with_shared_state` | rustup multi-volume upload completion set |
| `RustupDownloadLimiter` (formerly `DOWNLOAD_SEMAPHORES`) | `AppState::rustup_download_limiter` / `RustupSyncTaskService::with_download_limiter` | Caches semaphores per `rustup_download.max_concurrent_downloads`; the same concurrency limit shares one quota within an application instance, and after the configured value changes the new limit takes effect immediately for new tasks (in-flight tasks under the old limit finish first) |
| `ProxyRuntime` (formerly `limiter` / `active_paths` / `revalidation_queue` / `presets`) | `AppState::proxy_runtime` | Includes limiter, active paths, revalidation queue, upstream presets, `probe_cache`, and shared HTTP client pool; domain services share the same instance via injection |

## 5. Handling boundaries for duplicate dependencies

`sha2` and `hmac` have been unified to the 0.11 / 0.13 generation; `zip` has been upgraded from 2.6.1 to 9.8.1 (same generation as `utoipa-swagger-ui`'s build-dependency), and `crates/cratestack-cargo/Cargo.toml` enables only `deflate-flate2` (reusing the workspace's existing `flate2` and `miniz_oxide` backends), without pulling `zopfli` into the runtime dependency tree. The remaining duplicates are upstream-pinned: `base64` 0.22.1/0.23.1 (`reqwest`/`sqlx-core` and `hyper-util`/`utoipa-swagger-ui`), `syn` 2.0/3.0, `rand`/`rand_core`/`getrandom` 0.9/0.10 and 0.2/0.3/0.4, and two versions each of `hashbrown`/`heck`/`zeroize`. **Conclusion**: unify generations only when "the project declares the dependency directly and the upgrade cost is controllable"; never touch upstream-pinned versions.

## Consequences and References

- Positive: the above five items need not be re-argued; the skeleton keeps a single responsibility; all OpenAPI components are derived from DTOs (including platform and request DTOs), so adding a field changes one place, and contract changes are explicitly exposed by integration tests; the rationale for retaining process-level singletons is documented.
- Negative: local scanning and chunked uploads remain a second lifecycle style parallel to the skeleton, so improving progress semantics requires looking at both places; `utoipa` exists only in builds with the `openapi` feature enabled.
- References: `crates/cratestack-platform/src/job/task.rs`, `crates/cratestack-platform/src/proxy/runtime.rs`, `crates/cratestack-api/tests/openapi.rs`, [../protocols/api.md](../protocols/api.md), [../architecture/overview.md](../architecture/overview.md).
