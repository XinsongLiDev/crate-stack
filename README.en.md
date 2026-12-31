# CrateStack

[简体中文](README.md)

Enterprise-grade Rust dependency repository platform providing a private Cargo registry, rustup mirror, upstream proxy, offline import/export, and operations management capabilities.

- Toolchain: Rust 2024 edition, requires `rustc >= 1.94`, `rust-toolchain.toml` pins `1.99.0`
- Server: axum 0.8 + tokio 1 + SeaORM 2, SQLite by default, PostgreSQL optional
- Admin UI: [web/](web/), Vue 3.5 + TypeScript + Vite + Element Plus
- Documentation entry: [docs/en/README.md](docs/en/README.md)
- Configuration sample: [config/default.toml](config/default.toml) (English annotated version: [config/default.en.toml](config/default.en.toml))
- Collaboration guidelines: [AGENTS.md](AGENTS.md), [web/AGENTS.md](web/AGENTS.md)

## Capability domains

| Capability | Description |
| --- | --- |
| Cargo registry | Private crate publishing, sparse index, downloads, yank, owner management |
| rustup mirror | dist / update channel mirroring, snapshots, multi-proxy sync |
| Proxy cache | Upstream index and artifact caching for crates.io / rsproxy, etc., stale-while-revalidate |
| Import/export | Multi-volume import/export of Cargo repository bundles and rustup snapshot bundles |
| Operations management | Task queue, local scanning, dashboard, system environment probing |

## Quick start

~~~bash
cargo build --workspace
cargo run -p cratestack-server
~~~

The default database is SQLite (`sqlite://data/cratestack.db`); on first start it is created automatically and the `migrations/sqlite/` migrations are executed. To switch to PostgreSQL, override the connection string (the backend is determined by the scheme):

~~~bash
CRATESTACK_DATABASE__URL=postgres://cratestack:cratestack@127.0.0.1:5432/cratestack cargo run -p cratestack-server
~~~

SQLite is a single-process backend; use PostgreSQL for multi-instance, high-concurrency publishing and synchronization scenarios.

## Testing

Integration tests use PostgreSQL by default (each test case gets an isolated schema); setting `CRATESTACK_TEST_BACKEND=sqlite` switches to an isolated temporary SQLite database per test case:

~~~bash
export CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres
export CRATESTACK_MIGRATIONS_DIR=$PWD/migrations
cargo test --workspace

# SQLite
CRATESTACK_TEST_BACKEND=sqlite CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace
~~~

- When no database is configured, tests print "skipped..." and are counted as passed; CI (`.github/workflows/ci.yml`, `release.yml`) must set `CRATESTACK_TEST_REQUIRE_DB=1`, and fails directly when the database cannot be reached.
- `CRATESTACK_MIGRATIONS_DIR` defaults to searching upward from the current working directory and `CARGO_MANIFEST_DIR` for `migrations/`; setting it explicitly avoids ambiguity in multi-copy scenarios.
- PostgreSQL and SQLite both run the full suite in CI; after modifying database migrations, execute all migrations on an empty database and run them once more to confirm idempotency.

## Web admin UI

In development, access the backend through the Vite proxy (the backend does not configure CORS, so requests must go through the proxy):

~~~bash
cd web
npm ci
npm run dev     # listens on http://localhost:8090, /dev-api is proxied to http://localhost:8080/api
~~~

Production build and checks:

~~~bash
cd web
npm run build
npm run test
npm run check:bundle
npx vue-tsc --noEmit
~~~

`web/dist` is not committed to the repository. Before building `cratestack-server`, run `npm run build --prefix web`: `crates/cratestack-api/build.rs` embeds the entire `web/dist` into the binary via `include_bytes!`, so the artifact does not need an extra Nginx to serve static files; if `web/dist` is missing, compilation still succeeds, just without the admin UI.

## Release packages

Supports 6 targets in total: Linux (glibc / musl, x86_64 and aarch64) and Windows (GNU, x64 and ARM64). They can be produced with `tools/build.py` or `scripts/package.sh` / `scripts/package.ps1` together with `.github/workflows/release.yml`; see [docs/en/operations/packaging.md](docs/en/operations/packaging.md) and [tools/README.en.md](tools/README.en.md) for details.

## License

This project is licensed under the [MIT License](LICENSE).
