# Database Backends

## What this document answers

Which database backends the Rust version supports, how the backend is chosen, connection and migration execution conventions, and the dialect differences between PostgreSQL and SQLite. For table structures see [data-model.md](data-model.md); for configuration keys see [../protocols/config.md](../protocols/config.md).

## Support matrix

| Backend | Driver | Version requirement | Status |
| --- | --- | --- | --- |
| PostgreSQL | `sea-orm`'s `sqlx-postgres` | 14 and above | Implemented |
| SQLite | `sea-orm`'s `sqlx-sqlite` + `sqlx/sqlite-bundled` | bundled SQLite 3 (`libsqlite3-sys` 0.40) | Implemented (single-process deployment) |

SQLite is statically compiled via `bundled`, so neither building nor running depends on the system `libsqlite3.so`, `sqlite3.dll`, or pkg-config; Linux and Windows artifacts are therefore self-contained single files.

Why two backends rather than keeping only one: single-machine intranet scenarios (offline repository, evaluation environment, personal development machine) should not be forced to prepare a database instance; SQLite makes it possible to run with "one executable + one `.db` file". Multi-process and highly concurrent sync tasks must use PostgreSQL (SQLite has only a single writer and does not support `SELECT ... FOR UPDATE`); the backend is determined by the URL scheme rather than adding a new `backend` configuration key, avoiding conflicting dual sources of truth; migrations are split into two dialect-specific sets rather than rewriting SQL at runtime (textual differences in autoincrement, time, booleans, and placeholders cannot be reliably converted automatically), and the two explicit scripts are readable, diffable, and directly verifiable in the `sqlite3` CLI. The cost is that each new migration must submit both dialect scripts with matching version numbers (for packaging target triples see [../operations/packaging.md](../operations/packaging.md)).

## Backend selection

The backend **is determined by the scheme of `database.url`**; no additional `backend` configuration key is provided:

| URL prefix | Backend | Example |
| --- | --- | --- |
| `postgres://` | PostgreSQL | `postgres://cratestack:cratestack@127.0.0.1:5432/cratestack` |
| `sqlite:`, `sqlite://` | SQLite | `sqlite://data/cratestack.db` |

Constraints:

- Any other scheme fails at startup with error message `database.url 的 scheme 不受支持` (the scheme of database.url is not supported). SQLite relative paths are resolved relative to the **process working directory**; parent directories are created automatically when missing.
- SQLite URL path separators are uniformly `/`: `cratestack_infra::connect` first normalizes `\` in the `sqlite:` connection string to `/`, so on Windows `sqlite://C:\data\cratestack.db` and `sqlite://C:/data/cratestack.db` are equivalent; PostgreSQL connection strings are passed through as-is.
- A single SQLite file is the whole database; business tables and `cratestack_schema_migrations` live in the same file.
- File paths in business tables (`artifact.storage_path`, `crate_version.storage_path`, `rustup_package_file.storage_path`, `proxy_cache_entry.storage_path`, etc.) and `sha256_mtime_cache.file_path` always store `/`-separated paths relative to `storage.root`; they are validated before writing and after reading through `normalize_relative_slash_path` / `storage_relative_slash_path`, and writing platform absolute paths is forbidden. `LocalStorage::resolve` additionally constrains the relative path with `StorageRelativePath::from_path` before joining it for the platform.
- The default is SQLite (`DatabaseConfig::default()` and `config/default.toml` both use `sqlite://data/cratestack.db`), so single-machine intranet deployments can start out of the box; to switch to PostgreSQL, replace `database.url` with a `postgres://` connection string or override it with `CRATESTACK_DATABASE__URL`. SQLite is a single-process backend: multi-instance or highly concurrent publishing/sync deployments must switch to PostgreSQL.

### Externalized credentials

There are two mutually exclusive ways to write the account: **inline** `url = "postgres://user:pass@host:5432/db"`; or **externalized** `url = "postgres://host:5432/db"` + two separate keys `username` / `password`. The externalized form moves the password out of the configuration file into environment variables or secret injection (`CRATESTACK_DATABASE__USERNAME` / `CRATESTACK_DATABASE__PASSWORD`), keeping the password out of `config/default.toml` and `--print-config` output.

`DatabaseConfig::resolved_url()` performs the merge: external values are percent-encoded according to RFC 3986 userinfo rules, written into `url`, and then handed to the driver; special characters in the password such as `@`, `:`, `/`, `#`, `?`, spaces, and a literal `%` do not need manual escaping (the driver-side `sqlx` `parse_from_url` performs percent-decoding). Non-empty external values **override** the inline credentials in `url`; whitespace strings are treated as unset; when neither is set, `url` is returned as-is, not parsed or rewritten, and `sqlite:` is unaffected. External credentials are supported only for `postgres`: setting them on `sqlite:` fails at startup with error message `database.url 的 scheme \`sqlite\` 不支持 database.username / database.password，账号只能写在 url 里` (the `sqlite` scheme of database.url does not support database.username / database.password; credentials can only be written in the url); if `url` cannot be parsed as a valid URL, startup fails with error message `database.url 无法解析为连接串: <原因>` (database.url cannot be parsed as a connection string: <reason>); when rendering with `--print-config`, `database.password` is always replaced with `***`, consistent with the redaction rule for the inline password in `url`.

## Connection parameters

| Parameter | PostgreSQL | SQLite |
| --- | --- | --- |
| `database.url` | `postgres://` connection string (userinfo may be omitted) | `sqlite://<path>` |
| `database.username` | Optional, external username, overrides the inline value in `url` | Not supported; startup fails if set |
| `database.password` | Optional, external password, overrides the inline value in `url` | Not supported; startup fails if set |
| `database.max_connections` | Connection pool upper limit, default config 8; 20 recommended for PostgreSQL | Connection pool upper limit, default config 8; 4 to 8 recommended |
| `database.min_connections` | Default config 1; 8 recommended for PostgreSQL | Forced to normalize to 1 |
| `database.acquire_timeout_ms` | Connection acquisition timeout, default 3000 | Connection acquisition timeout, default 3000, also used as `busy_timeout` |
| `search_path` | Fixed `public` | Not set (SQLite has no schema concept) |
| Logging | `sqlx_logging(false)` | `sqlx_logging(false)` |

SQLite connections are opened with the following fixed settings:

- `create_if_missing = true` auto-creates the database on first startup; `journal_mode = WAL` allows one writer and multiple readers to proceed in parallel (the `-wal` and `-shm` side files must be in the same directory as the main file); `synchronous = NORMAL` (the recommended level under WAL; committed transactions are not lost on crash); `foreign_keys = ON` (current migrations do not declare foreign keys; enabling it keeps behavior consistent with PostgreSQL).
- `busy_timeout = database.acquire_timeout_ms`: upper bound for waiting on the write lock; on timeout it returns a database busy error rather than failing immediately.
- Write transactions are uniformly initiated through `cratestack_infra::db::transaction_write`: under SQLite they start with `BEGIN IMMEDIATE` (`TransactionOptions.sqlite_transaction_mode = Immediate`), acquiring the write lock before reading, avoiding concurrent writers causing `BUSY_SNAPSHOT` when a default `DEFERRED` transaction "reads then upgrades to write" (SQLite 517 `database is locked`, where `busy_timeout` does not apply); PostgreSQL ignores this option and semantics are unchanged.

`min_connections` is normalized to 1 under SQLite by `cratestack_infra::db::connect` after configuration loading completes: the single-file backend does not need resident connections, and idle connections only amplify WAL checkpoint jitter; the effective value is recorded in logs.

## Migration execution

| Item | PostgreSQL | SQLite |
| --- | --- | --- |
| Directory | `migrations/*.sql` | `migrations/sqlite/*.sql` |
| Record table | `cratestack_schema_migrations(version PK, file_name, applied_at TIMESTAMPTZ)` | Same structure, `applied_at TEXT` |
| Time default | `DEFAULT now()` | No default; written by the application as RFC3339 text |
| Statement execution | Split by top-level `;` and executed one by one | Split by top-level `;` and executed one by one |
| Transaction | One transaction per file; inside the transaction first acquires `pg_advisory_xact_lock(7583492751)` and re-checks the version | One transaction per file |

Constraints:

- Version numbers (the segment before `_` in the file name) in the two directories must be exactly the same; a missing file on either side fails at startup with error message `迁移版本不一致: 缺少 ...` (migration versions are inconsistent: missing ...). New migrations must submit both copies; `CRATESTACK_MIGRATIONS_DIR` overrides the migration root directory, and SQLite appends a `sqlite` subdirectory under it.
- Migration statements are split by top-level `;`: semicolons inside single/double-quoted literals, `--` line comments, nestable `/* */` block comments, and `$$` / `$tag$` dollar-quoted bodies are ignored; semicolons inside SQLite `CREATE TRIGGER ... BEGIN ... END` bodies are still not supported, so migration files must avoid that structure.
- When multiple PostgreSQL instances start at the same time, each migration transaction first acquires a transaction-level advisory lock and re-checks whether `cratestack_schema_migrations` already has the version recorded; if so, it rolls back and skips, avoiding duplicate execution and primary key conflicts.
- Migration directory enumeration and version alignment verification run through `spawn_blocking` rather than synchronous file IO directly on async threads; the header comment of migration files must state 「由 docs/architecture/data-model.md 机械生成」 (mechanically generated from docs/architecture/data-model.md), and manual changes to the production database structure are forbidden.
- SQLite migrations always run on a single one-shot connection that is closed immediately afterwards (`run_sqlite_migrations_in` in `crates/cratestack-infra/src/db/migrate.rs`): sqlx-sqlite 0.9 caches column metadata at prepare time, so performing `SELECT *` or `INSERT ... RETURNING *` on the same connection after executing `ALTER TABLE` fetches columns by the old column count and triggers `index out of bounds` (`sqlx-sqlite-0.9.1/src/row.rs`); business connection pools therefore never hold connections that have run migrations.

## Dialect differences

| Concern | PostgreSQL | SQLite | Code location |
| --- | --- | --- | --- |
| Auto-increment primary key | `BIGINT GENERATED BY DEFAULT AS IDENTITY` | `INTEGER PRIMARY KEY AUTOINCREMENT` | Both migration files |
| Time columns | `TIMESTAMPTZ` | `TEXT` (RFC3339, including timezone offset) | Migration files; entities uniformly use `DateTimeWithTimeZone` |
| Boolean | `BOOLEAN` | `INTEGER` (0/1) | Migration files; entities uniformly use `bool` |
| Strings | `VARCHAR(n)` | `TEXT` (length not enforced) | Migration files |
| Placeholders | `$1`, `$2` | `?` | `cratestack_infra::db::placeholder_of` |
| Row-level lock | `SELECT ... FOR UPDATE` | Not supported | `cratestack_infra::db::supports_row_lock` |
| Aggregate return type | `SUM(bigint)` returns `NUMERIC` | Returns `INTEGER` | Aggregates must explicitly `CAST(... AS BIGINT)` |

Constraints:

- Native SQL must obtain the dialect via `db.get_database_backend()`; hardcoding `DbBackend::Postgres` is forbidden; `lock_exclusive()` is called only when `supports_row_lock(backend)` is true (SQLite relies on single-writer transactions and WAL write exclusion, semantically equivalent to the serialization effect of `FOR UPDATE`).
- Business code must not directly use `DatabaseConnection::transaction` / `begin()` (except migration execution) and must use `cratestack_infra::db::transaction_write`; for idempotent inserts prefer `ON CONFLICT DO NOTHING` (e.g. `uk_artifact_kind_sha256`), and do not "check then insert" inside a transaction relying on a unique-index error.
- Calling auxiliary services that write to the database through another connection inside a write transaction is forbidden (e.g. `Sha256MtimeCache::sha256(write_cache=true)`, Webhook delivery): under SQLite's single writer, while the outer `BEGIN IMMEDIATE` holds the lock, the inner connection waits until `busy_timeout` and then returns `database is locked` (SQLite 5/517), which is same-process self-locking. Reuse decisions that need to read from disk to compute digests must be precomputed outside the transaction (e.g. rustup import's `precompute_reusable_digests`).
- Large-file integrity verification, per-file disk reads for SHA-256, or generating large manifests and other time-consuming I/O inside write transactions is forbidden: SQLite's single write lock would be held for a long time and other connections would report `database is locked` after `busy_timeout`. Such verification must be done outside the transaction; inside the transaction only short queries, fingerprint re-checks, and pointer writes are performed (`prepare_snapshot_ready` / `inspect_snapshot_ready` in `crates/cratestack-rustup/src/channel_service.rs`).
- The read/write paths of rustup sync tasks apply backoff retries on SQLite busy errors (`retry_database_busy`, default 60 attempts, exponential backoff starting at 200ms and capped at 2s); when download progress writes encounter busy, they only log a warning and skip this progress update without interrupting the download; failure status and package file status are updated in the same write transaction, avoiding partial updates or orphan files stuck in `RUNNING`; the background statistics refresh loop, every 30 cycles, reclaims `RUNNING` files not updated for over 5 minutes and reschedules them, while startup recovery still resets all `RUNNING` tasks.
- `Sha256MtimeCache` writes the cache with a single upsert for the single-file `sha256` path; the batch interface `index_file_digests` returns `IndexedFileDigest { path, size_bytes, sha256 }` in input order, and `index_files_by_sha256` keeps the compatible sha→first-path mapping on top of it. Both process a whole batch with a fixed number of blocking workers, and database cache reads, access-time refreshes and upserts are chunked at 500, 500 and 100 rows respectively (keys are deduplicated before writing). On database read/write failure it degrades to `warn` (reads treated as misses, writes skipped) without affecting digest computation results; the persistence key is the `/` path relative to `storage.root`; the root directory is injected at construction via `with_storage_root`; the in-memory key carries the root directory prefix to isolate multiple storage instances; absolute-path records written by historical versions no longer hit and are recomputed as misses and upserted as relative paths. The Cargo/Rustup path indexes produced by local scan retain duplicate paths with identical content; Cargo artifact/version reconciliation and sparse index rebuild reuse the scan's digest and size instead of recomputing them per file. Webhook claiming under SQLite waits for the write lock via `transaction_write`, while PostgreSQL keeps `FOR UPDATE SKIP LOCKED`.
- Aggregate queries must explicitly `CAST(COALESCE(SUM(...), 0) AS BIGINT)`: PostgreSQL's `SUM(bigint)` returns `NUMERIC`, and without `CAST` decoding into `i64` fails; boolean and time columns are uniformly represented by the entity layer, business code is unaware of backend differences, and backend-specific branching in business logic is forbidden.

## Limitations

| Limitation | Description |
| --- | --- |
| Single process | SQLite supports only single-process deployment; when multiple processes are needed (splitting API and Worker; `--worker-only` not yet implemented), PostgreSQL must be used |
| Single writer | Only one write transaction at a time; high-concurrency publishing and sync tasks should use PostgreSQL |
| No cross-backend migration | No data transfer from PostgreSQL → SQLite is provided; switching backends requires re-importing Cargo / rustup offline bundles |
| Backup | Copy the `.db` plus `-wal`, `-shm`; when stopping writes is not feasible, use `VACUUM INTO` to produce a consistent snapshot file |
| Capacity | A single SQLite database is limited by the filesystem and page size; not suitable for TB-scale artifact metadata |

## Verification

Integration tests depend on the following environment variables:

| Variable | Default | Effect |
| --- | --- | --- |
| `CRATESTACK_TEST_BACKEND` | unset (PostgreSQL) | When set to `sqlite`, integration test fixtures switch to a per-case independent temporary SQLite database; the same switch applies when `CRATESTACK_TEST_DATABASE_URL` starts with `sqlite:` |
| `CRATESTACK_TEST_DATABASE_URL` | `postgres://cratestack:cratestack@127.0.0.1:5432/postgres` | Admin database the integration tests connect to; each test creates an independent schema in it (unused under the SQLite backend) |
| `CRATESTACK_MIGRATIONS_DIR` | `migrations/` found by searching upward from the current working directory and `CARGO_MANIFEST_DIR` | Migration script directory |
| `CRATESTACK_TEST_REQUIRE_DB` | unset | When set to `1`, any "skip integration test" becomes a failure |

When `CRATESTACK_TEST_REQUIRE_DB` is unset, an unavailable database causes integration tests to print 「跳过…」 (skipping…) and count as passed; this is a local development convenience, not an acceptable acceptance state. CI and pre-delivery must:

~~~bash
CRATESTACK_TEST_REQUIRE_DB=1 \
CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres \
CRATESTACK_MIGRATIONS_DIR=$PWD/migrations \
cargo test --workspace
~~~

- Test coverage: the `crates/cratestack-infra/src/db/migrate.rs` unit test `collect_finds_repository_migrations` (running `cargo test` from any crate directory can locate the repository-level `migrations/`); `crates/cratestack-infra/tests/entity_columns.rs` (the column counts of the 24 tables match [data-model.md](data-model.md), backend-agnostic); `crates/cratestack-infra/tests/sqlite_migrations.rs` (runs migrations on a temporary SQLite database, verifies the 24 tables exist and a second run is idempotent); `crates/cratestack-platform/tests/sqlite_write_contention.rs` (concurrent SHA-256 cache writes do not conflict, write-lock contention degrades, Webhook claiming queues); `crates/cratestack-api/tests/sqlite_backend.rs` (starts the application on the SQLite backend, covering health checks, repository CRUD, dashboard statistics, Cargo search counts, and the `FOR UPDATE` degradation path for rustup channel promotion).
- The PostgreSQL regression `CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace` and the SQLite regression `CRATESTACK_TEST_BACKEND=sqlite CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace` must both be all green; `.github/workflows/ci.yml` and `.github/workflows/release.yml` split the two backends into two parallel jobs, `check` (PostgreSQL 17) and `sqlite`, both setting `CRATESTACK_TEST_REQUIRE_DB=1`.

### Creation and cleanup of test schemas

Each integration test case owns an exclusive schema named like `cratestack_<domain>_it_<pid>_<seq>`, uniformly created by `cratestack_infra::testing::create_schema`:

- Before creating a schema, first `DROP SCHEMA IF EXISTS ... CASCADE` to ensure the case starts from an empty database; once created it is registered in a process-level cleanup list, and an exit hook registered by `libc::atexit` uniformly runs `DROP SCHEMA ... CASCADE` when the test process ends—case panics, assertion failures, and early returns will not leave schemas behind in the database;
- On the process's first schema creation, it scans `pg_namespace` for historical leftovers shaped like `cratestack_*_it_<pid>_<seq>` and deletes only those whose creator process no longer exists (on Unix judged by `kill(pid, 0)` returning `ESRCH`, on Windows judged by `OpenProcess` + `GetExitCodeProcess`); still-live processes (including other concurrent test processes) are always skipped;
- When early release is needed, call `cratestack_infra::testing::drop_schema`; the server does not create schemas: `cratestack_infra::connect` fixes `search_path=public` for PostgreSQL.

The SQLite test backend (`CRATESTACK_TEST_BACKEND=sqlite`) is handled by `cratestack_infra::testing::connect_test_database`, which creates an independent database directory `cratestack-<prefix>-it-<pid>-<seq>/cratestack.db` under the system temp directory and executes all `migrations/sqlite` scripts, likewise deleting the whole directory via `libc::atexit` when the test process exits. `crates/cratestack-infra/examples/schema_verify.rs` (`cargo run -p cratestack-infra --features testing --example schema_verify`) follows the same lifecycle: schema name `cratestack_verify_<pid>_0`, deleted on both success and failure.
