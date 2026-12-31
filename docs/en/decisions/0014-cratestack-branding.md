# 0014 CrateStack Brand Naming and Multi-Resolution Icons

What this document answers: Why the external product display name is unified as CrateStack, how technical identifiers were migrated across the repository in one pass, how old-name compatibility is handled, and the maintenance entry points for the Web multi-resolution icons and manifest.

- Status: Accepted | Date: 2026-12-22

## Background

Early on, documentation, the frontend UI, backend protocol descriptions, and code identifiers simultaneously used `RSP Manager`, `Rust RSP`, and the `rsp-*` prefix, and the Web side had no site icon. Inconsistent display names and technical identifiers made UI titles, OpenAPI documentation, CLI help, Cargo login prompts, release package names, environment variables, and internal protocols contradict each other; missing icons made browser tabs, desktop shortcuts, and mobile add-to-home-screen show a default placeholder.

## Decision

- The external brand name is unified as **CrateStack**; the frontend Chinese name is `CrateStack 管理后台`, the English name is `CrateStack Console`, the sidebar brand displays `CrateStack`; the `web/index.html` title is synchronized to `CrateStack 管理后台`.
- Backend-visible display is synchronized to `CrateStack`: CLI `about` / `long_about`, OpenAPI `info.title` (`CrateStack API`) and contact, Swagger UI name, Cargo login prompt, default upstream `User-Agent` (`cratestack/<version>`), the `service` of health and readiness checks (`cratestack-server`), startup/exit logs, release package directory and archive prefix (`cratestack-<version>-<triple>`).
- Technical identifiers are migrated across the repository in one pass, **keeping no old-name compatibility layer**:
  - crate names and directories are `cratestack-common`, `cratestack-config`, `cratestack-infra`, `cratestack-platform`, `cratestack-cargo`, `cratestack-rustup`, `cratestack-api`, and the binary and CLI command name is `cratestack-server`;
  - the environment variable prefix is `CRATESTACK_` (integration tests use `CRATESTACK_TEST_REQUIRE_DB`, `CRATESTACK_TEST_DATABASE_URL`, and `CRATESTACK_MIGRATIONS_DIR`); the default SQLite path is `sqlite://data/cratestack.db`, and the migration version table is `cratestack_schema_migrations`;
  - the admin Cookie is `cratestack_admin`; frontend local storage key prefixes are `cratestack-` (language, theme, admin token, upload/download resume); import/export and chunked upload format identifiers are `cratestack-*` (`cratestack-cargo-repository-v2`, `cratestack-rustup-repository-v2`, `cratestack-chunk-upload-session-v1`, etc.);
  - Webhook request headers are `X-CrateStack-Signature`, `X-CrateStack-Event`, `X-CrateStack-Delivery`, `X-CrateStack-Timestamp`; the audit log tracing target is `cratestack::admin::audit`, the runtime log file name is `cratestack-<YYYY-MM-DD>.log`, and the thread name is `cratestack-log-writer`;
  - the admin-configured credential identifier is `cratestack-admin-config-credential`, the discovery client is `cratestack-discovery`; the container validation Cargo source name is `cratestack`, and validation images and Nginx upstream names use the `cratestack` prefix.

## Icons and Static Assets

- Vector master: `web/public/logo.svg`, copied identically to `web/public/favicon.svg`; the graphic is three stacked crates on a blue rounded-square base. Bitmap assets: `web/public/icons/icon-{16,32,48,64,128,180,192,256,384,512,1024}.png`, `apple-touch-icon.png` (180×180), `icon-maskable-192.png`, `icon-maskable-512.png`; the browser icon `web/public/favicon.ico` embeds 16/32/48 sizes.
- Web App Manifest: `web/public/site.webmanifest`, with paths resolved relative to the manifest, compatible with `VITE_APP_CONTEXT_PATH` subpath deployment; the Web admin sidebar uses `/logo.svg`; `crates/cratestack-api/build.rs` embeds the above assets from `web/dist` into the binary, with no extra hosting needed.

## Impact and Migration

- The old environment variables `RSP_*` no longer take effect; deployment scripts, CI, and local configuration all switch to `CRATESTACK_*`; old configuration file key names are unaffected, but explicit paths such as `/etc/rsp` change to `/etc/cratestack`.
- The old SQLite database `data/rsp.db` is incompatible with the new migration version table: create a new `data/cratestack.db` and reinitialize, or migrate business data via import/export; the old migration table is not read. The old Cookie `rust_rsp_admin` and old localStorage keys `rust-rsp-*` are no longer recognized, so users must log in again and reselect language/theme, and unfinished upload/download resume records are invalidated.
- Old import/export packages, chunked upload sessions, and Webhook request headers are no longer compatible: old packages must be re-exported, and Webhook receivers must check `X-CrateStack-*` headers and update signature verification logic.
- Monitoring that matches on the health response `service` must change to `cratestack-server`; the default User-Agent prefix in upstream logs is `cratestack/`; the release package prefix is `cratestack-`.
