# Rust Coding Standards

## What this document answers

The repository's unified requirements for Rust code in naming and formatting, data types and strings, error handling, public API and macros, memory and concurrency, async and performance, dependencies and deprecated APIs, type safety, serialization compatibility, testing, and feature flags. It applies to additions and modifications under `crates/**` and `apps/**`, and works alongside [AGENTS.md](../../../AGENTS.md)'s async discipline, SQLx rules, and protocol constraints; more specific or stricter clauses prevail. Recommendations in reference standards that conflict with this repository or depend on crates that have not been introduced are not mandatory (for example, the trade-off of using `expect()` instead of `unwrap()`, the `G_` static prefix, and mandatory replacement with `crossbeam`/`parking_lot`).

## 1. Naming, Formatting, and Documentation

- Modules, files, functions, and variables use `snake_case`; types, traits, and enums use `CamelCase` with acronyms capitalized as words (e.g. `HttpClient`); constants and statics use `SCREAMING_SNAKE_CASE` without a `G_` prefix.
- Simple field getters are just `fn name(&self)` without a `get_` prefix; collection iterators use `iter()` / `iter_mut()` / `into_iter()`; conversions are named by semantics: `as_` is a cheap borrowed conversion, `to_` may copy or have obvious cost, and `into_` consumes ownership.
- Formatting follows `rustfmt` only, and lints follow the workspace `clippy -- -D warnings`; each individual `#[allow]` must state its reason explicitly (see AGENTS). Public items use `///` doc comments and modules use `//!`; comments explain constraints, invariants, side effects, and why—not repeat the code implementation.

## 2. Data Types, Strings, and Ownership

- Identifiers and measures with domain semantics should preferably be wrapped in newtypes (e.g. `CrateName`), validated in the constructor and mapped transparently with serde at protocol boundaries; do not mechanically wrap every primitive type. When the length is known, preallocate with `Vec::with_capacity` / `String::with_capacity`; use arrays for fixed lengths; prefer the slice pattern `if let [first, .., last] = slice` over hand-written index checks when it is clearer.
- Accept `&str` / `&[T]` only when ownership is not needed; avoid unjustified `clone()`; use `Cow<'_, str>` when borrowed data may be modified; conversions may use variable shadowing (`let x = x.parse()?`).
- Use `bytes()` rather than `chars()` when the data is known to be ASCII; use `chars()` when Unicode character semantics are needed, and never mix the two. Prefer `format!` over repeated `+` for string concatenation; avoid nested `contains()` or linear searches on hot paths, switching to `HashMap` / `HashSet` at larger scales.
- Use semantic names for multiple lifetime parameters (e.g. `'src`, `'ctx`) instead of stacking meaningless `'a` / `'b`; omit lifetimes only when there is a single one with clear context. `RefCell` is only for genuinely needed single-threaded interior mutability; call `try_borrow()` / `try_borrow_mut()` and handle failure, never hold a borrow across `.await`, and never use it as an async shared-state solution.

## 3. Error Handling and Invariants

- Each crate expresses failures with typed errors; external boundaries uniformly funnel into `AppError` in `crates/cratestack-common/src/error/mod.rs`, which `cratestack-api` maps to HTTP status codes and stable error codes. Never expose low-level errors such as `sqlx::Error` or `std::io::Error` directly to clients.
- Library public APIs must not return `anyhow::Result`; new domain errors should preferably be matchable enums defined with `thiserror` and aggregated with `#[from]`; do not implement `From<anyhow::Error>` to swallow structured errors.
- Propagate errors with `?`; do not use the deprecated `try!()`. Business runtime code must not use `unwrap()` / `expect()`, and `expect()` must not be used as a substitute for `unwrap()` to circumvent this constraint; tests may use `expect` with failure context, and `main` startup paths that genuinely need fail-fast may use `expect` only in startup code with the invariant stated. Preserve diagnostic information on internal errors via `AppError::with_source`, logging it only and never returning it to clients.
- `assert!` / `debug_assert!` are only for internal program invariants (a violation is a bug), never for external input or recoverable failures; fallible construction, parsing, and conversion return `Result` rather than using panic for business validation. When adding error variants or error codes, synchronize [../protocols/errors.md](../protocols/errors.md) and the error-code tests; do not build custom error response bodies inside business modules.

## 4. Public API and Macros

- New extensible public enums must have `#[non_exhaustive]`; protocol enums keep a centralized stable `int code` mapping (see [../protocols/enums.md](../protocols/enums.md)), and new variants must not change existing numeric values.
- Minimize derives by semantics: `Debug` is mandatory; comparable/testable types derive `PartialEq` and `Eq`; serialization, configuration, or cross-task types derive `Clone` (unless there is a clear reason not to); `Debug` on types containing sensitive fields must be implemented manually with redaction.
- Within the same crate, do not use same-named types to express different concepts; type names should convey business semantics; custom method names must not conflict with standard trait method names (e.g. `to_string`, `into_iter`). Constructors uniformly accept `&str` or `impl Into<String>`; builder methods validate invalid input when set and return `Result`, never allowing an invalid intermediate state to be constructed.
- Keep `&self` / `&mut self` choices consistent across trait methods; when interior state is mutated through `&self` (e.g. `Arc<RwLock<_>>`), document the side effects in the doc comment.
- Prefer `pub(crate)` for internal modules; organize the public surface with explicit `pub use` in `lib.rs`, never indiscriminately exporting all implementation modules with `pub mod`; provide `prelude` only on demand when public types are numerous and reused in multiple places.
- Prefer functions, generics, or traits over macros; use macros only for genuine syntax transformation or repeated boilerplate, keep input close to Rust syntax (identifiers, paths, expressions, blocks), document usage and hygiene limitations, and never hide error handling or control flow in macros.

## 5. Memory and Concurrency

- For multithreaded shared state, prefer immutable data, message passing, or locks with clear ownership; use atomic types such as `AtomicBool` / `AtomicUsize` / `AtomicU64` for independent counters/flags rather than using `Mutex` as an atomic variable, and do not use atomics to maintain a shared invariant across multiple fields.
- When multiple locks must be held in a nested fashion, document the global lock order in module comments or near the function and always follow it; shorten critical sections and never do I/O, hashing, or network requests while holding a lock. When lock ordering cannot be proven safe or complex condition variables are needed, go back to message passing or a single-owner model instead of patching with more locks.
- Choose atomic memory ordering by synchronization semantics: `Relaxed` for pure statistics/sequence numbers, `Release` / `Acquire` for publish-subscribe, and `SeqCst` only when a global total order is required; non-default ordering must state its reason in a nearby comment.
- Prefer message passing or `tokio::sync` for mutable state shared across async tasks; `std::sync::Mutex` is only for short critical sections that do not cross `.await`, and `std::sync::MutexGuard` must never be held across `.await`.

## 6. Async and Performance

- `async` is only for real I/O or waiting; CPU-intensive computation stays synchronous, executed with rate limiting via `tokio::task::spawn_blocking`, a dedicated thread, or a dedicated blocking thread pool, without occupying async workers; blocking operations in `async fn` are isolated with `tokio::task::spawn_blocking` per AGENTS. This repository pins Rust 1.99; trait async methods should preferably use native `async fn in trait` and not add `#[async_trait]`; use an explicit wrapper only when dyn compatibility or object safety is needed, and state the reason.
- Regexes, parsers, static configuration, and other objects with high compile or initialization cost must be cached with `LazyLock` or `OnceLock`; for process-level singleton instance boundaries see [../architecture/overview.md](../architecture/overview.md). Timestamp generation must be centralized in a single time utility or entry point; expiry, leases, scheduling, retry, and similar logic must allow injecting time (via a parameter or clock trait), so tests do not depend on real sleep or the system clock.
- Do not reinvent the wheel: use the mature crates already selected by the repository for Base64, digests/encryption, HTTP, range parsing, and so on; before adding or replacing a dependency, evaluate maintenance status, license, version, and compile cost, and obey AGENTS's dependency-installation loop limit. Measure before optimizing; avoid meaningless `async` wrappers, repeated parsing on hot paths, and unjustified allocation.

## 7. Dependencies and Deprecated APIs

- Do not add deprecated APIs; when old usage is found, replace it within the same change. Explicitly forbidden to reintroduce `try!`, `lazy_static!`, `once_cell::Lazy`, `failure`, and `error-chain`; use `?`, `LazyLock` / `OnceLock`, and `thiserror` instead.
- `std::sync::mpsc -> crossbeam::channel` and `std::sync::Mutex -> parking_lot::Mutex` in the references are not mandatory replacements in this repository; synchronous channels and locks use `std` or `tokio`, and new dependencies are introduced only after measuring a hot spot and evaluating maintenance/compile cost. Manage dependency versions uniformly in `[workspace.dependencies]` and reference them via `workspace = true`; adding a dependency must synchronize `Cargo.lock` and relevant documentation.

## 8. Type Safety and Correctness

- Do not abuse `serde_json::Value` for data expressible with concrete structs or enums; do not use `Box<dyn Any + Send + Sync>` as general-purpose storage—prefer generics or business-oriented trait objects. Parse open JSON only at protocol boundaries and convert it to concrete types as soon as possible.
- Numeric conversion must explicitly handle overflow and truncation: prefer `TryFrom` + `?`, or use `checked_*` / `saturating_*`; do not silently truncate with `as`, and justified bit-width conversions need a nearby note on the invariant.
- Manual implementations of `Ord` / `Eq` must have unit tests for all branches; if they can be simplified with `derive` or discriminant ordering, do not write them by hand.

## 9. Serialization and Compatibility

- JSON protocols use `serde` DTOs; field names, omission of empty values, and error structures follow [../protocols/http.md](../protocols/http.md) and [../protocols/api.md](../protocols/api.md). Cross-service and database enums use stable `int code` (see [../protocols/enums.md](../protocols/enums.md)).
- Any binary format, import/export package, or snapshot format must carry an explicit version marker (field, file header, or equivalent metadata) and validate it on read; new fields are backward-compatible by default (default values or ignoring unknown fields), and breaking changes must bump the version and provide migration and compatibility tests. Introduce abstractions such as `Serializer` only when there truly are multiple serialization backends or pluggable requirements; current REST/JSON uses unified DTOs directly and does not pre-build abstraction layers for hypothetical extensions.
- Changes to public protocols, directory structures, or import/export formats must synchronize the corresponding `docs/protocols/` or `docs/architecture/` documentation, and add an ADR when necessary.

## 10. Testing

- Core logic must have unit tests; cross-module, protocol, and database paths must have integration tests. Follow AGENTS's verification commands and the `CRATESTACK_TEST_BACKEND`, `CRATESTACK_MIGRATIONS_DIR` environment constraints uniformly. Tests must cover boundary values, empty values, invalid input, error paths, and concurrency/races (where applicable); covering only happy paths is forbidden.
- External dependencies (clock, randomness, network, filesystem) must be replaceable/injectable via traits, parameters, or existing test fixtures; tests must not access the real external network, depend on real waiting, or hard-code local absolute paths. When fixing a defect, first add a failing test that reproduces the problem, then fix it; fixes involving concurrency, leases, locks, and protocol changes must keep regression cases.

## 11. Feature Flags

- Dependencies controlled by feature switches must be marked `optional = true` in `Cargo.toml`; feature declarations use `dep:<crate>`; it is forbidden for code to be gated while the dependency still compiles unconditionally.
- Features must be additive and must not change existing public API semantics when a feature is enabled; default features must remain the minimal usable set. New features must verify the default configuration and the compile/test combinations with the feature enabled, and document their purpose in relevant documentation or manifests.
