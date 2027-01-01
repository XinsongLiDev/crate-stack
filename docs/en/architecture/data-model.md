# Data Model

## What this document answers

The column semantics and index inventory of the 24 tables, plus SeaORM migration conventions. **Column types and dialect mappings are not repeated here**; see [database.md](database.md#dialect-differences); the single source of truth for table structures is the migration files, and entity definitions and this document must match the migrations—when inconsistent, change the migrations first and then the document.

## General conventions

- Primary keys uniformly use auto-increment `id` (exception: `rustup_snapshot_scope`, whose primary key is `snapshot_id`); time columns are written by the application (PG `TIMESTAMPTZ` / SQLite RFC 3339 text), uniformly expressed as `DateTimeWithTimeZone` at the entity layer; `sha256_mtime_cache.mtime` / `last_accessed_at` are millisecond timestamps `i64`.
- Enum columns uniformly use `INTEGER`; for values see [../protocols/enums.md](../protocols/enums.md).
- Large files do not enter the database: only `storage_path` (relative to the storage root), `size_bytes`, and `sha256` are stored.
- Migration files are named `YYYYMMDDHHMMSS_name.sql`; manual changes to the production database structure are forbidden.

## Table list

| Table | Columns | Indexes | Table | Columns | Indexes |
| --- | --- | --- | --- | --- | --- |
| `admin_role` | 9 | 1 | `rustup_channel_pointer` | 11 | 2 |
| `admin_user` | 11 | 2 | `rustup_package_file` | 18 | 6 |
| `artifact` | 12 | 7 | `rustup_release_version` | 10 | 3 |
| `cargo_crate_owner` | 6 | 3 | `rustup_snapshot` | 19 | 3 |
| `cargo_user` | 8 | 4 | `rustup_snapshot_scope` | 8 | 0 |
| `crate_version` | 32 | 8 | `rustup_sync_task` | 28 | 2 |
| `job` | 13 | 3 | `rustup_sync_task_file` | 22 | 3 |
| `local_scan_lease` | 6 | 1 | `rustup_sync_task_proxy` | 19 | 1 |
| `proxy_cache_entry` | 24 | 6 | `rustup_target_matrix` | 9 | 5 |
| `proxy_repository` | 24 | 2 | `sha256_mtime_cache` | 6 | 1 |
| `repository` | 8 | 1 | `webhook_endpoint` | 9 | 2 |
| `repository_proxy_binding` | 8 | 2 | `webhook_delivery` | 13 | 3 |

Total 24 tables + 71 indexes. Each section lists only "column name + non-obvious semantics + index"; column types, lengths, and NOT NULL constraints are guaranteed by the migration files and `crates/cratestack-infra/tests/entity_columns.rs` (column counts of the 24 tables must match).

## Table definitions

## admin_role (9 columns, 1 index)

Management role table: a role = access level + permission set; built-in roles cannot be deleted.
Columns (9): `id`, `code` (stable role code, e.g. `super_admin`/`operator`/`viewer`; users and tokens reference it), `name` (display name), `description`, `level` (entry access level code, 0 anonymous / 1 read-only / 2 operator / 3 superuser), `permissions_json` (JSON text of an array of permission int codes, e.g. `[101,401,411]`), `builtin` (whether a built-in role; built-in roles cannot be deleted, and their code and level cannot be modified), `created_at`, `updated_at`.
Indexes (1): `uk_admin_role_code` (UNIQUE `code`).

## admin_user (11 columns, 2 indexes)

Management user table: passwords are stored as Argon2id digests; roles reference admin_role by code.
Columns (11): `id`, `username` (login name, lowercased before storage, length 3–64), `password_hash` (Argon2id password digest PHC string, never returned in responses), `display_name`, `role_code` (role code referencing `admin_role.code`), `enabled`, `description`, `last_login_at` (last login time), `created_at`, `updated_at`, `credential_version` (credential version, default 1; incremented when the password changes, and session tokens whose version does not match become invalid).
Indexes (2): `uk_admin_user_username` (UNIQUE `username`), `idx_admin_user_role` (INDEX `role_code`).

## artifact (12 columns, 7 indexes)

Artifact metadata table.
Columns (12): `id`, `kind` (artifact type code), `source` (artifact source code), `package_name` (package name or toolchain name), `package_version` (package version or toolchain version), `file_name` (original file name), `storage_path` (storage-relative path), `size_bytes` (file size in bytes), `sha256` (file SHA-256), `content_type` (content type), `created_at`, `updated_at`.
Indexes (7): `uk_artifact_kind_sha256` (UNIQUE `kind,sha256`), `idx_artifact_kind_name` (INDEX `kind,package_name`), `idx_artifact_kind_version` (INDEX `kind,package_version`), `idx_artifact_file_name` (INDEX `file_name`), `idx_artifact_sha256` (INDEX `sha256`), `idx_artifact_storage_path` (INDEX `storage_path`), `idx_artifact_created_at` (INDEX `created_at`).

## cargo_crate_owner (6 columns, 3 indexes)

Cargo crate owner relation table.
Columns (6): `id`, `registry_code` (registry code), `crate_name` (crate lowercase name), `cargo_user_id` (Cargo user ID), `owner_login` (Cargo user login name), `created_at`.
Indexes (3): `uk_cargo_owner_registry_crate_login` (UNIQUE `registry_code,crate_name,owner_login`), `idx_cargo_owner_user_id` (INDEX `cargo_user_id`), `idx_cargo_owner_registry_crate` (INDEX `registry_code,crate_name`).

## cargo_user (8 columns, 4 indexes)

Cargo registry user table.
Columns (8): `id`, `username` (username), `token` (API Token), `enabled`, `description` (user description), `created_at`, `updated_at`, `last_used_at` (last used time).
Indexes (4): `uk_cargo_user_username` (UNIQUE `username`), `uk_cargo_user_token` (UNIQUE `token`), `idx_cargo_user_enabled` (INDEX `enabled`), `idx_cargo_user_created_at` (INDEX `created_at`).

## crate_version (32 columns, 8 indexes)

Cargo registry crate version table.
Columns (32): `id`, `registry_code` (registry code), `crate_name` (crate name), `crate_display_name` (crate display name), `crate_version` (crate version), `semver_key` (SemVer unique key ignoring build metadata), `dependencies_json` (Cargo index dependencies JSON), `features_json` (Cargo index features JSON), `features2_json` (Cargo index features2 JSON), `links` (Cargo links field), `rust_version` (rust-version field), `description` (crate description), `license` (license SPDX expression), `license_file` (license file relative path), `readme` (README relative path), `documentation` (documentation URL), `homepage` (homepage URL), `repository` (source repository URL), `keywords_json` (keywords JSON array), `categories_json` (categories JSON array), `publisher` (publisher login name), `downloads` (cumulative download count, default 0), `last_downloaded_at` (most recent download time), `published_at` (upstream publish time, source of the sparse index `pubtime`; local publish uses the publish time, NULL when missing during rebuild/import), `yanked` (whether yanked), `size_bytes` (file size in bytes), `sha256` (crate file SHA-256), `file_name` (original file name), `storage_path` (storage-relative path), `source` (source code), `created_at`, `updated_at`.
Indexes (8): `uk_crate_version_registry_name_semver` (UNIQUE `registry_code,crate_name,semver_key`), `idx_crate_version_name` (INDEX `crate_name`), `idx_crate_version_registry_name` (INDEX `registry_code,crate_name`), `idx_crate_version_sha256` (INDEX `sha256`), `idx_crate_version_storage_path` (INDEX `storage_path`), `idx_crate_version_updated_at` (INDEX `updated_at`), `idx_crate_version_downloads` (INDEX `downloads`), `idx_crate_version_published_at` (INDEX `published_at`).

## job (13 columns, 3 indexes)

Background job table.
Columns (13): `id`, `type` (job type code), `status` (job status code), `title` (job title), `progress` (progress percentage), `request_json` (request parameters JSON), `result_json` (result JSON), `error_message` (failure reason), `attempts` (number of claims; each atomic `Pending → Running` claim increments by 1, used to determine whether the retry budget is exhausted), `lease_expires_at` (run lease expiry time; when empty or expired and `status = Running`, the original process is considered crashed, and startup recovery returns it to `Pending` and redelivers it), `lease_owner` (process-unique identifier of the lease holder, `pid-start time in nanoseconds`; lease renewal and shutdown return apply only to jobs held by this process, avoiding mistakenly modifying other processes' jobs under multiple instances), `created_at`, `updated_at`.
Indexes (3): `idx_job_status_created_at` (INDEX `status,created_at`), `idx_job_type_created_at` (INDEX `type,created_at`), `idx_job_status_lease` (INDEX `status,lease_expires_at`).

## local_scan_lease (6 columns, 1 index)

Local scan global lease table.
Columns (6): `id`, `lock_name` (lease name), `owner_token` (current holder token), `expires_at` (lease expiry time in milliseconds), `created_at`, `updated_at`.
Indexes (1): `uk_local_scan_lease_name` (UNIQUE `lock_name`).

## proxy_cache_entry (24 columns, 6 indexes)

Proxy cache entry metadata table. When reading this table, database errors are returned upward as error code `50001` (`InternalError`, HTTP 500) rather than being disguised as "no metadata": the cache hit path must abort and report the error, avoiding misinterpreting a database failure as a miss, reusing stale state, or wrongly going upstream; metadata write failures still only log, without affecting continued use of files already on disk.
Columns (24): `id`, `namespace` (cache namespace code), `repository_code` (repository code), `cache_key` (cache key), `storage_path` (file storage relative path), `size_bytes` (file size in bytes), `sha256` (file SHA-256), `content_type` (content type), `upstream_etag` (upstream ETag), `upstream_last_modified` (upstream Last-Modified), `source_fingerprint` (source fingerprint), `source_proxy_repository_id` (source proxy repository ID), `source_proxy_code` (source proxy repository code), `source_upstream_root` (source upstream root URL), `state` (entry state code), `verified` (whether verified), `domain_registered` (whether registered in the domain table), `file_modified_at` (file last modified time in milliseconds), `fetched_at` (most recent full download time in milliseconds), `last_validated_at` (most recent validation time in milliseconds), `last_access_at` (most recent access time in milliseconds), `expires_at` (freshness deadline in milliseconds), `created_at`, `updated_at`.
Indexes (6): `uk_proxy_cache_entry_key` (UNIQUE `namespace,repository_code,cache_key`), `idx_proxy_cache_entry_state` (INDEX `state`), `idx_proxy_cache_entry_expires` (INDEX `expires_at`), `idx_proxy_cache_entry_access` (INDEX `last_access_at`), `idx_proxy_cache_entry_registered` (INDEX `domain_registered`), `idx_proxy_cache_entry_proxy` (INDEX `source_proxy_repository_id`).

## proxy_repository (24 columns, 2 indexes)

Proxy repository table.
Columns (24): `id`, `code` (proxy repository code), `name` (proxy repository name), `protocol_types` (comma-separated list of protocol type codes supported by the proxy, e.g. `1,2`, at least one item), `upstream_base_url` (mirror base URL), `cargo_index_url` (Cargo sparse index upstream root URL), `cargo_crates_url` (Cargo crate file upstream root URL), `rustup_dist_url` (rustup dist server upstream root URL), `rustup_update_url` (rustup update root upstream root URL), `enabled`, `connect_timeout_ms` (connection timeout in milliseconds), `read_timeout_ms` (read timeout in milliseconds), `response_timeout_ms` (response timeout in milliseconds), `download_idle_timeout_ms` (download idle timeout in milliseconds), `download_total_timeout_ms` (download total timeout in milliseconds), `retry_count` (failure retry count), `retry_backoff_ms` (retry backoff in milliseconds), `max_redirects` (maximum redirect count), `max_concurrent_downloads` (maximum concurrent downloads), `http_proxy_url` (HTTP proxy URL), `tls_verify` (whether to verify certificates), `user_agent` (custom User-Agent), `created_at`, `updated_at`.
Indexes (2): `uk_proxy_repository_code` (UNIQUE `code`), `idx_proxy_repository_enabled` (INDEX `enabled`).

## repository (8 columns, 1 index)

Repository configuration table.
Columns (8): `id`, `code` (repository code), `name` (repository name), `kind` (repository type code), `description` (repository description), `enabled`, `created_at`, `updated_at`.
Indexes (1): `uk_repository_code` (UNIQUE `code`).

## repository_proxy_binding (8 columns, 2 indexes)

Local repository proxy binding table.
Columns (8): `id`, `repository_id` (local repository ID), `proxy_repository_id` (proxy repository ID), `priority` (priority), `failover_policy` (failover policy), `enabled`, `created_at`, `updated_at`.
Indexes (2): `uk_repository_proxy_binding_pair` (UNIQUE `repository_id,proxy_repository_id`), `idx_repository_proxy_binding_priority` (INDEX `repository_id,priority`).

## rustup_channel_pointer (11 columns, 2 indexes)

rustup intranet channel pointer table.
Columns (11): `id`, `channel` (intranet channel name), `version` (exact Rust version pointed to), `snapshot_id` (rustup snapshot ID pointed to), `status` (pointer status code), `scope_kind` (promotion scope code, `0` full snapshot, `1` only the synced selected scope), `scope_file_count` (number of package files participating in promotion verification), `manifest_path` (storage-relative path of the version manifest pointed to; for partial promotion points to the frozen derived manifest), `description` (pointer operation description), `created_at`, `updated_at`.
Indexes (2): `uk_rustup_channel_pointer_channel` (UNIQUE `channel`), `idx_rustup_channel_pointer_version` (INDEX `version`).

## rustup_package_file (18 columns, 6 indexes)

rustup snapshot package file table.
Columns (18): `id`, `snapshot_id` (owning snapshot ID), `package_name` (package name), `component_kind` (component category), `host_triple` (host triple), `target_triple` (target triple), `file_name` (file name), `upstream_url` (upstream download URL; validated before writing by `is_valid_upstream_url` in `crates/cratestack-rustup/src/manifest.rs`: accepts only `http` / `https` addresses with a host, and any non-empty `username` / `password` / `query` / `fragment` is deemed invalid (credentials would be written into the client manifest and cache key, and query parameters and fragments cannot retain their semantics after URL rewriting); invalid entries are skipped directly when parsing the manifest and are not stored), `storage_path` (storage-relative path), `sha256` (file SHA-256), `size_bytes` (file size), `available` (whether available), `selected` (whether selected by a sync task, used to determine the scope and minimal install closure for partial promotion), `status` (file status code), `retry_count` (retry count), `error_message` (failure reason), `created_at`, `updated_at`.
Indexes (6): `uk_rustup_package_file_snapshot_url` (UNIQUE `snapshot_id,upstream_url`), `idx_rustup_package_file_snapshot_package` (INDEX `snapshot_id,package_name`), `idx_rustup_package_file_snapshot_status` (INDEX `snapshot_id,status`), `idx_rustup_package_file_snapshot_host_target` (INDEX `snapshot_id,host_triple,target_triple`), `idx_rustup_package_file_host_target` (INDEX `host_triple,target_triple`), `idx_rustup_package_file_storage_path` (INDEX `storage_path`).

## rustup_release_version (10 columns, 3 indexes)

rustup official release version catalog table.
Columns (10): `id`, `version` (exact Rust release version), `channel` (channel the version belongs to), `release_date` (release date), `announcement_url` (official release announcement URL), `manifest_path` (rustup channel manifest relative path), `available` (whether selectable), `source` (sync source), `created_at`, `updated_at`.
Indexes (3): `uk_rustup_release_version` (UNIQUE `version`), `idx_rustup_release_date` (INDEX `release_date`), `idx_rustup_release_available` (INDEX `available,release_date`).

## rustup_snapshot (19 columns, 3 indexes)

rustup toolchain version snapshot table.
Columns (19): `id`, `requested_version` (user-requested version), `version` (exact Rust toolchain version), `version_key` (snapshot unique identity), `channel` (channel name), `release_date` (release date), `sync_mode` (sync mode code: `1` metadata, `2` partial, `3` full; subsequent sync may only upgrade by `max(existing mode, requested mode)`, so metadata sync or partial sync will not downgrade a full snapshot), `status` (snapshot status code), `release_status` (release status code), `promoted_channel` (intranet channel it has been promoted to), `total_files` (total files in the effective sync scope; when package files with `available = true` and `selected = true` exist, only selected rows are counted, otherwise all available rows), `downloaded_files` (downloaded files within the effective sync scope), `failed_files` (failed files within the effective sync scope; when greater than 0, snapshot `status = 4` (FAILED); when there are no failures but some files are still not downloaded, `status = 1` (PENDING); `status = 3` (SUCCESS) only after every file has been downloaded), `total_bytes` (total bytes in the effective sync scope), `downloaded_bytes` (downloaded bytes in the effective sync scope), `manifest_path` (manifest storage-relative path), `error_message` (failure reason), `created_at`, `updated_at`.
Indexes (3): `uk_rustup_snapshot_version_key` (UNIQUE `version_key`), `idx_rustup_snapshot_version` (INDEX `version`), `idx_rustup_snapshot_status_created_at` (INDEX `status,created_at`).

## rustup_snapshot_scope (8 columns, 0 indexes)

rustup snapshot explicit sync scope table: records the snapshot's authoritative scope (mode, platforms, components, and the update-root switch), decoupled from `rustup_package_file.selected`, used for refetching, cache completion, and merging into subsequent planning. The primary key is `snapshot_id`, with no secondary business index; the migration backfills existing snapshots: when package files with `selected = true` exist, the mode is `2` and host/target/component are aggregated from selected rows; otherwise the mode is `3` (full scope).
Columns (8): `snapshot_id` (primary key), `sync_mode` (scope mode code, 2 partial, 3 full), `host_triples` (host triple list JSON), `target_triples` (target triple list JSON), `components` (component name list JSON), `include_rustup` (whether update-root resources are included), `last_task_id` (ID of the most recent task that modified this scope), `scope_updated_at` (scope last updated time).
Indexes (0): no secondary index (0 indexes).

## rustup_sync_task (28 columns, 2 indexes)

rustup sync task table.
Columns (28): `id`, `job_id` (associated generic job ID), `jobrunr_job_id` (JobRunr background task ID), `snapshot_id` (associated snapshot ID), `requested_version` (user-requested version), `resolved_version` (resolved exact version), `sync_mode` (sync mode code), `include_rustup` (whether to sync rustup update-root resources), `status` (task status code), `phase` (task phase code), `proxy_selection_mode` (proxy selection mode code), `host_triples_json` (host triple filter JSON), `target_triples_json` (target triple filter JSON), `components_json` (component filter JSON), `total_files` (total file count), `finished_files` (completed file count), `failed_files` (failed file count), `skipped_files` (skipped file count), `total_bytes` (total bytes), `downloaded_bytes` (downloaded bytes), `pause_requested` (whether pause was requested), `stop_requested` (whether stop was requested), `error_message` (error summary), `preserve_selected` (whether to preserve package files already `selected = true` in the snapshot during planning, used by cache-completion tasks), `scope_file_ids` (JSON list of `rustup_package_file.id` that limits the task plan, used by cache-completion tasks), `skip_file_ids` (JSON list of package file IDs skipped as cache hits during task planning), `created_at`, `updated_at`.
Indexes (2): `idx_rustup_sync_task_status_created` (INDEX `status,created_at`), `idx_rustup_sync_task_snapshot` (INDEX `snapshot_id`).

## rustup_sync_task_file (22 columns, 3 indexes)

rustup file-level sync task table.
Columns (22): `id`, `task_id` (task ID), `snapshot_id` (snapshot ID), `rustup_package_file_id` (rustup package file ID), `run_token` (run token), `status` (file task status code), `upstream_url` (upstream URL), `cache_path` (local cache path), `temp_path` (resumable temp file path), `expected_sha256` (expected SHA-256), `expected_size_bytes` (expected size), `downloaded_bytes` (downloaded bytes), `etag` (upstream ETag), `last_modified` (upstream Last-Modified), `accept_ranges` (whether Range is supported), `retry_count` (retry count), `last_proxy_repository_id` (last proxy repository ID), `last_error` (last error), `locked_by` (lock holder), `lock_until` (lock expiry time), `created_at`, `updated_at`.
Indexes (3): `uk_rustup_sync_task_file_package` (UNIQUE `task_id,rustup_package_file_id`), `idx_rustup_sync_task_file_status` (INDEX `task_id,status`), `idx_rustup_sync_task_file_cache` (INDEX `cache_path`).

## rustup_sync_task_proxy (19 columns, 1 index)

rustup sync task proxy snapshot table.
Columns (19): `id`, `task_id` (task ID), `proxy_repository_id` (proxy repository ID), `proxy_code` (proxy code), `priority` (priority), `rustup_dist_url` (rustup dist upstream root URL), `connect_timeout_ms` (connection timeout in milliseconds), `read_timeout_ms` (read timeout in milliseconds), `response_timeout_ms` (response timeout in milliseconds), `download_idle_timeout_ms` (download idle timeout in milliseconds), `download_total_timeout_ms` (download total timeout in milliseconds), `retry_count` (retry count), `retry_backoff_ms` (retry backoff in milliseconds), `max_redirects` (maximum redirect count), `max_concurrent_downloads` (maximum concurrent downloads), `http_proxy_url` (HTTP proxy URL), `tls_verify` (whether to verify certificates), `user_agent` (custom User-Agent), `created_at`.
Indexes (1): `idx_rustup_sync_task_proxy_task` (INDEX `task_id,priority`).

## rustup_target_matrix (9 columns, 5 indexes)

rustup host target matrix table.
Columns (9): `id`, `snapshot_id` (owning snapshot ID), `host_triple` (host triple), `target_triple` (target triple), `component_name` (component name), `component_kind` (component category), `available` (whether available), `created_at`, `updated_at`.
Indexes (5): `uk_rustup_target_matrix_snapshot_host_target_component` (UNIQUE `snapshot_id,host_triple,target_triple,component_name`), `idx_rustup_target_matrix_snapshot` (INDEX `snapshot_id`), `idx_rustup_target_matrix_snapshot_host` (INDEX `snapshot_id,host_triple`), `idx_rustup_target_matrix_snapshot_target` (INDEX `snapshot_id,target_triple`), `idx_rustup_target_matrix_snapshot_component` (INDEX `snapshot_id,component_name`).

## sha256_mtime_cache (6 columns, 1 index)

SHA-256 mtime cache table.
Columns (6): `id`, `file_path` (file relative path), `mtime` (file last modified time in milliseconds), `size_bytes` (file size in bytes), `sha256` (file SHA-256), `last_accessed_at` (last access time in milliseconds).
Indexes (1): `uk_sha256_cache_path` (UNIQUE `file_path`).

## webhook_endpoint (9 columns, 2 indexes)

Webhook subscription endpoint table.
Columns (9): `id`, `name` (subscription name), `url` (callback address, must be an absolute http/https address), `secret` (HMAC-SHA256 signing secret, length 16–256), `events_json` (JSON of the subscribed event type code array), `enabled`, `description` (notes), `created_at`, `updated_at`.
Indexes (2): `uk_webhook_endpoint_url` (UNIQUE `url`), `idx_webhook_endpoint_enabled` (INDEX `enabled`).

## webhook_delivery (13 columns, 3 indexes)

Webhook delivery record table.
Columns (13): `id`, `endpoint_id` (subscription ID), `event_type` (event type code), `event_key` (event business key, e.g. `hosted:demo:1.0.0`), `payload_json` (delivery body JSON, limit 65536 bytes), `status` (delivery status code), `attempts` (number of attempts so far, including the first), `last_error` (most recent failure reason), `response_status` (most recent upstream HTTP status code), `next_retry_at` (next deliverable time; only picked up by the loop when `<= now`), `created_at`, `updated_at`, `lease_expires_at` (delivery lease expiry time; workers atomically claim records with `status = DELIVERING` + `lease_expires_at`; when the lease is empty or expired, other workers may reclaim the record, and it is cleared after delivery ends).
Indexes (3): `idx_webhook_delivery_endpoint` (INDEX `endpoint_id,id`), `idx_webhook_delivery_pending` (INDEX `status,next_retry_at`), `idx_webhook_delivery_lease` (INDEX `status,lease_expires_at`).

## Rust-side implementation

- Migration files are in `migrations/` (PostgreSQL) and `migrations/sqlite/` (SQLite); version numbers on both sides must match (checked by `verify_versions_align`); the initial structure is entirely `IF NOT EXISTS` and can be executed repeatedly.
- Entities: `crates/cratestack-infra/src/entity/`, one file per table, with `Entity` / `Column` / `ActiveModel` generated by `DeriveEntityModel`.
- Migration execution: `cratestack_infra::run_migrations(&db)` selects `migrations/` or `migrations/sqlite/` by `db.get_database_backend()`, reads all `.sql` files sorted by the version-number prefix of the file name, records applied versions in `cratestack_schema_migrations(version, file_name, applied_at)`, and executes each file in its own transaction.
- Reserved-word column: `job.type` maps to the `job_type` field in Rust with `#[sea_orm(column_name = "type")]`.
- Consistency verification: `crates/cratestack-infra/tests/entity_columns.rs` asserts that the column counts of the 24 tables match this document; `crates/cratestack-infra/tests/sqlite_migrations.rs` executes migrations on a temporary SQLite file and verifies tables and idempotency; `crates/cratestack-infra/examples/schema_verify.rs` (`cargo run -p cratestack-infra --features testing --example schema_verify`) executes all migrations in an independent PostgreSQL schema and verifies the column counts of the 24 tables, the 71 secondary business indexes (excluding primary key indexes), and the table count (PG only); a non-zero exit code indicates inconsistency with this document.
