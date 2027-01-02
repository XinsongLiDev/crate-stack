# Storage Layout

## What this document answers

The directory structure under the storage root, the ownership and lifecycle of each file category, and the unified path semantics of this repository.

## Root and resolution

- The root directory is specified by configuration `storage.root`, default `./data`. `LocalStorage::new` makes a relative root absolute against the current working directory and calls `path_clean::clean()` from `path-clean 1.0.1` for purely lexical normalization (without accessing the filesystem); on Windows, path equality and containment checks use `comparison_platform_path`, which strips the `\\?\` prefix unconditionally (normalizing `\\?\UNC\` to `\\`) regardless of path length, and comparison is case-insensitive; `simplify_platform_path` is retained for display and other callers and only strips the prefix when `dunce::simplified` deems it safe and the path does not exceed 260 characters.
- All relative paths are resolved relative to the storage root: `StorageRelativePath::from_path` validates and normalizes to a `/`-separated relative path, and `to_path(&root)` joins using the current platform's separator and performs lexical normalization. Before resolution, a cross-platform path segment check is performed, then the result is confirmed to fall within the root directory; absolute paths, `..` segments, symlink escapes, or illegal path segments return `40003` (400). On Windows, backslashes in a `Path` split into native segments and are normalized to `/` and accepted; on non-Windows, backslash is an illegal path segment character and is rejected. The database stores only normalized `/` relative paths; on Windows newly written cache/storage paths are lowercase, while historical records written on Linux retain their original case.
- On Windows, ordinary path segments of relative paths are uniformly lowercased when constructing `StorageRelativePath` (`normalize_platform_relative_path` / `normalize_platform_slash_path`), avoiding multiple cache keys/storage aliases for the same file on case-insensitive filesystems; non-Windows preserves original case. The proxy cache request's `cache_path` and `cache_key()` are likewise lowercase on Windows, but `upstream_path` and the rewritten client URL always preserve the upstream's original case (rustup dist generates URLs with `dist_relative_path` and cache keys with `dist_cache_path`).
- Actual filesystem access on Windows uniformly goes through `io_path`: when the simplified absolute path exceeds `240` characters, drive paths become `\\?\<drive and path>` and UNC paths become `\\?\UNC\<server and share>`; the symlink escape check calls `dunce::canonicalize` on the `io_path` result, then compares components case-insensitively per platform (`path_is_within`, stripping the verbatim prefix regardless of length during comparison) to confirm it is still within the root directory.
- The temporary directory is fixed at `<root>/tmp`; cross-device moves first write to tmp then atomically rename: when rename returns `CrossesDevices`, it instead creates a unique staging name in the target directory (`upload-staging-<pid>-<nanos>[-<seq>].tmp`), copies the content and `sync_all`, then renames to the target and deletes the source temp file, so no partial file appears at the target path. Temp files are always created with `create_new(true)` (on name collision append a sequence and retry, up to 32 times), never truncating existing files. Size or SHA-256 mismatch returns `50201` (502), and a source that is not a regular file returns `40003` (400).

## Directory structure

~~~text
data/
  cargo/
    hosted/{registry}/{crate}/{file}.crate    # privately published crates; hosted/imports/ is the import landing area
    index/{registry}/{index-path}              # sparse index files
    proxy-cache/{registry}/{index,crates}/...  # upstream index and crate cache
    {registry}/{uploads,imports,imports/staging}/   # upload staging, import landing, and import staging; mirror/{registry}/ is the full mirror
  rustup/
    dist-cache/{dist-path}, update-cache/{update-path}   # dist / update channel caches
    uploads/, imports/staging/                 # upload staging, snapshot import staging
  imports/{uuid}-{filename}                    # generic import staging
  exports/{filename}                           # export artifacts (Cargo multi-volume {prefix}-volume-{i}.zip, rustup multi-volume {prefix}-volume-{i}.tar, each accompanied by {prefix}-manifest.json)
  import-inbox/                                # local scan inbox (overridable via local_scan.import_inbox_root)
    cargo-crates/, cargo-bundles/              # .crate / Cargo v2 offline bundles awaiting import
    rustup-files/, rustup-snapshots/           # rustup single files / offline bundles awaiting import (single-volume *.tar, or multi-volume *-manifest.json plus same-prefix *-volume-{i}.tar)
    processed/{yyyyMMdd}/, failed/{yyyyMMdd}/   # import success / failure archives
  tmp/                                         # temporary files
    cargo-import/{uuid}/{bundle.zip,manifest.json,volume-{i}.zip}, cargo-pack-{uuid}/   # Cargo import and packaging staging (deleted on import/finish)
    chunk-upload/{uploadId}/manifest.json      # chunk upload session manifest (format=cratestack-chunk-upload-session-v1, version=1, contains uploadedChunks progress)
    chunk-upload/{uploadId}/chunks/{i}.part    # chunk files (during upload {i}.part.tmp-{uuid}); bundle.zip is the offline bundle after 4-way concurrent merge (deleted after import)
    rustup-multivolume-upload/{uploadId}/{manifest.json,selection.json}   # multi-volume session manifest and optional filter criteria
    rustup-multivolume-upload/{uploadId}/volumes/{i}.tar   # volume files (deleted after merge; chunk inside the volume {i}.tar.part; upload staging {i}.tar.part.tmp-{uuid})
~~~

## Path rules

### Cargo sparse index paths

Derived from the crate name with fixed rules:

| crate name length | Path |
| --- | --- |
| 1 | `1/{name}` |
| 2 | `2/{name}` |
| 3 | `3/{first character}/{name}` |
| ≥4 | `{name[0..2]}/{name[2..4]}/{name}` |

- The name is first `trim`med then lowercased; maximum length 64, character set `[A-Za-z0-9_-]`. The name must also pass the unified cross-platform path segment validation: reject Windows reserved device names (`CON`, `NUL`, `COM1`, etc., case-insensitive and ignoring extensions) as well as trailing dots/spaces.
- When parsing in reverse, the path must be **exactly identical** to the derived result, otherwise return `40401`; reject paths starting with `..`, containing `/../`, or `//`.

### Cross-platform path validation and file name sanitization

Unified implementation in `crates/cratestack-common/src/path.rs`; Linux and Windows use the same stricter rule set, ensuring artifacts produced on Linux remain usable on Windows:

| Function | Rule |
| --- | --- |
| `validate_path_segment` | Reject empty segments, `.`, `..`, control characters, Windows illegal characters (`<`, `>`, `:`, `"`, `/`, `\\`, pipe, `?`, `*`), names ending with a dot or space, Windows reserved device names (`CON`/`PRN`/`AUX`/`NUL`/`CONIN$`/`CONOUT$`/`COM1`-`COM9`/`LPT1`-`LPT9`, case-insensitive and ignoring extensions) |
| `validate_relative_path(&Path)` | Allows `.` segments but rejects absolute paths, `..`, non-UTF-8, and invalid ordinary segments; an empty path is treated as invalid |
| `validate_relative_slash_path(&str)` | Strictly validates `/`-separated relative paths, additionally rejecting empty segments (`a//b`, leading or trailing `/`), `.`, `..`, and backslashes |
| `normalize_relative_slash_path(&str)` | Converts backslashes to `/`, skips empty segments and `.`, rejects `..` and invalid path segments, returns a `/`-separated path |
| `sanitize_file_name(raw, fallback)` | Replaces illegal and control characters with `_`, truncates at UTF-8 character boundaries to at most 255 bytes, strips trailing dots and spaces, prefixes reserved device names, `.`, and `..` with `_`, and when empty after sanitization falls back to the similarly sanitized `fallback` (or `file` if still empty) |
| `StorageRelativePath` | Wrapper type around `relative-path 2.x`'s `RelativePathBuf`; `from_path(&Path)` validates via `validate_relative_path` then normalizes using the library, `from_slash(&str)` via `normalize_relative_slash_path`; internally always a `/`-separated relative path, `to_path(root)` joins per the current platform separator, `as_str`/`into_string` return `/` paths |

The illegal/control character replacement, Windows reserved name recognition, and 255-byte truncation of `sanitize_file_name` are performed by `sanitize-filename 0.6.0` (`Options { windows: true, truncate: true, replacement: "_" }`); before calling it, this module first prefixes names matching `is_windows_reserved_device_name` (including `CONIN$` / `CONOUT$` which the library does not recognize) with `_`, and after truncation strips any remaining trailing dots/spaces and handles reserved names again, ensuring the output satisfies `validate_path_segment`. The generic relative path parsing and platform separator joining of `StorageRelativePath` are provided by `relative-path 2.x`, while policies for absolute paths, `..`, Windows reserved device names/illegal characters, etc. are still validated first by this module, ensuring consistent behavior between Linux and Windows. Business entry points call the above functions before parsing/persisting: Cargo index and crate names, Cargo offline bundle zip entries and file names, rustup proxy paths and bundle entries, proxy cache request and cache key paths, local_scan inbox and storage reconciliation, `LocalStorage::resolve`; error codes are mapped by callers to existing stable error codes (e.g. `40003`) without adding new ones. `LocalStorage::resolve` already uses this type to generate target paths, and the `String`/`PathBuf` field signatures in the database and API remain unchanged.

### rustup dist paths

- dist preserves the upstream dist's original relative path structure (`dist/{yyyy-mm-dd}/{component}-{version}-{host}.tar.xz`, etc.), with cache directory prefix `rustup/dist-cache`; the update channel prefix is `rustup/update-cache`, and files land at `rustup/update-cache/{path}`, consistent with the upstream relative path.
- Upstream channel manifests land at `rustup/dist-cache/dist/channel-rust-{channel}.toml` and `rustup/dist-cache/dist/{yyyy-mm-dd}/channel-rust-{channel}.toml`. The proxy's dist cache key is always `dist/{rel}`, so **only manifests under `rustup/dist-cache/dist/` can be read**. Storage reconciliation (`POST /api/local-scans/storage-reconcile`) rebuilds snapshots only from that directory; manifests placed elsewhere under `rustup/dist-cache/` (for example `rustup/dist-cache/{yyyy-mm-dd}/channel-rust-{channel}.toml` missing `dist/`) are recorded as failures with the canonical path indicated, rather than silently creating an undownloadable snapshot.
- Rewritten client manifests land in the `client-manifests/` directory alongside, with checksum files `{fileName}.sha256` whose content format is `{sha256}  {fileName}\n`. Rewriting only changes the addresses inside the quotes of the three keys `url` / `xz_url` / `zst_url`, and only when the address's `path` contains a `dist` path segment (starts with `/dist/` or contains a `/dist/` segment in the middle) is it replaced with `{distServer}/dist/{cachePath}`; indentation, quote style, and trailing comments are preserved byte-for-byte, and other addresses and non-address fields (e.g. `hash`) are output as-is. For the implementation see `crates/cratestack-rustup/src/client_manifest.rs`.
- When the sync task enables `includeRustup`, pre-cache the update-root directory structure: `rustup/update-cache/release-stable.toml`, `rustup/update-cache/archive/{rustup-version}/{triple}/rustup-init[.exe]` and its `.sha256`, `rustup/update-cache/dist/{triple}/rustup-init[.exe]` and its `.sha256`. These four file types are also registered as artifacts (`kind = 2`, `source = 3`), so they are not reclaimed as orphans.

## Lifecycle

| Directory | Cleanup strategy |
| --- | --- |
| `tmp/` | Retained 24 hours, periodically cleaned |
| `tmp/chunk-upload/`, `tmp/rustup-multivolume-upload/`, `cargo/*/uploads`, `rustup/uploads` | When a session manifest has been inactive longer than `chunk_upload.session_ttl_ms` (default 24 hours), the whole session is deleted; rustup multi-volume imports are deleted immediately after success; chunk sessions are cleaned after expiry |
| `exports/` | Entire groups are cleaned per `export_retention.ttl_ms` (default 7 days); multi-volume tar/zip and its `-manifest.json` are deleted together (the group anchor is the file name suffix `-manifest.json`, and referenced `fileName`s are deleted as well); when `max_total_bytes > 0`, groups are additionally deleted from oldest to newest until the limit is not exceeded; temp files starting with `.` do not participate in capacity cleanup; writes are protected by `export_capacity` beforehand |
| `imports/`, `rustup/imports/staging/`, `cargo/*/imports/staging/` | Expired regular files are cleaned per `import_staging.ttl_ms` (default 24 hours) |
| `import-inbox/processed/`, `import-inbox/failed/` | Not cleaned automatically; archived manually as needed |
| `rustup/dist-cache`, `rustup/update-cache` | dist immutable cache is retained long-term; manifest and update are evicted by TTL and SWR, see [../protocols/config.md](../protocols/config.md) |
| `cargo/proxy-cache` | Evicted by TTL and capacity, see [../protocols/config.md](../protocols/config.md) |
| Artifact bodies | Referenced by metadata; deletion removes metadata first and then the file; orphan files are reclaimed by the storage reconciliation task |

## Constraints

- File writes must first write to `tmp/`, verify SHA-256, then atomically move to the target location. Paths always use `/` separation (relative path strings); writing Windows backslashes is forbidden; new code should prefer `StorageRelativePath` to express relative paths at storage boundaries. The database stores only relative paths; absolute paths are forbidden.
- The SHA-256 mtime cache likewise uses the `/` path relative to the storage root as the persistence key; the in-memory key carries the storage root prefix, isolating multiple storage instances in the same process. The batch interface `index_file_digests` returns each file's `size_bytes` and `sha256` in input order, and `index_files_by_sha256` keeps the compatible sha→first-path mapping on top of it. Both process a whole batch with a fixed number of blocking workers, avoiding per-file tasks and blocking threads; cache reads, refreshes and writes are merged into chunks, keys are deduplicated within a batch. The Cargo/Rustup indexes produced by local scan store a path→(sha256, size) map, keeping multiple paths for identical content and letting artifact reconciliation and sparse index rebuild reuse it instead of rereading every file. Expiry cleanup deletes records with `last_accessed_at` earlier than the 30-day cutoff in batches of 500 in a loop, invalidating only the in-process cache keys of deleted entries rather than clearing the entire in-memory cache; cache hits refresh `last_accessed_at` throttled to once per hour, preventing still-in-use files from being cleaned as expired records.
- Deleting a file must first confirm that no other metadata references the same `storage_path`. Proxy cache cleanup acquires exclusive deletion rights for the path and waits for active downloads to finish before deleting the file; when the download side registers an active path and the same path is being cleaned, it waits; metadata deletion matches on `id/updated_at/last_access_at/state/size_bytes` conditions, so stale cleanup snapshots will not delete entries that were concurrently refreshed, and the file is removed only after the conditional deletion succeeds. When deduplicating the same content by SHA-256, registration in the `artifact` table is allowed only once (unique index `uk_artifact_kind_sha256`).
- Heavy exports (Cargo repository bundles, rustup single/multi-volume bundles) must acquire an `ExportCapacityGuard` lease before writing files: the concurrency permit is limited by `export_capacity.max_concurrent_jobs`, and the space check requires available space to be no less than `estimated bytes × safety_factor + min_free_bytes + already reserved bytes`; if not satisfied, `40902` and `40903` are returned respectively.

## Rust-side implementation

`cratestack-infra::storage::LocalStorage` is the only local file storage implementation; all its methods are **blocking IO**, and callers must wrap them in `tokio::task::spawn_blocking`.

| Method | Behavior |
| --- | --- |
| `LocalStorage::new(root, fsync)` | Constructs the handle; `root` and `fsync` come from `storage.root` / `storage.fsync`; a relative root is made absolute against the current working directory and normalized by `path_clean::clean` |
| `resolve(&Path)` | Validates and normalizes the relative path with `StorageRelativePath::from_path`, then joins with `to_path(root)`; absolute paths, `..` segments, illegal path segments, and symlink escapes (`dunce::canonicalize`) return `40003` |
| `save(&Path, &mut dyn Read)` | Writes a temp file in `<root>/tmp` then atomically renames, returning `StoredObject` |
| `save_verified(rel, reader, size, sha256)` | Same as above plus verifies the expected size and SHA-256 |
| `save_file(rel, source)` / `save_file_verified(rel, source, known, sha256)` | Copies a local regular file, computing the digest while copying; a non-regular source returns `40003`; the verified version checks the expected digest, and when `known` provides an already-computed `FileDigest` it is reused without re-reading the source file |
| `exists(&Path)` / `remove(&Path)` | Checks existence, deletes; deleting a nonexistent path counts as success |

In `StoredObject { relative_path, size, sha256 }`, `sha256` is lowercase hexadecimal and `relative_path` is the relative path under the storage root (absolute paths are not stored). `cratestack_infra::storage::storage_relative_slash_path(path, root)` maps an absolute file path to the `/` relative path under the storage root (verifying out-of-root, illegal segments, and non-UTF-8; returns `None` on failure); `paths_equal(left, right)` compares two paths with platform semantics (after absolutizing and `path_clean::clean`, normalized via `comparison_platform_path`: on Windows the `\\?\` prefix is stripped regardless of path length, `\\?\UNC\` is normalized to `\\`, and comparison is case-insensitive). Modules that read `storage_path` from the DB or write disk paths back to the database must first normalize through these two helpers, and must not directly concatenate or save raw absolute paths. Failed writes delete the temp file, leaving no partial result. With `fsync = true`, `sync_all` runs before rename (including the `save_file_verified` path that reuses known digests); staging files on the cross-device fallback path always `sync_all` before rename. When `collect_files` / `collect_files_with_depth` traversal fails, entries are not silently dropped: each failed entry emits a `warn` log and is skipped, and finally a `warn` summary with a `skipped` count is emitted.

`cratestack-infra::storage::digest` is the only "read file and compute digest" implementation in the repository; `file_digest` / `sha256_file` in other crates all delegate here: `digest_file(&Path) -> FileDigest` reads sequentially once to obtain both `size` and `sha256`; `sha256_file(&Path) -> String` returns only `sha256`; `HashingWriter<W: Write>` wraps a writer and tracks `size` and `sha256` while writing (`finish()` returns the inner writer and statistics, with flushing and fsync left to the caller); `copy_with_digest(reader, writer)` transfers in chunks of `DIGEST_BUFFER_SIZE` (1 MiB) and computes the digest, returning `(writer, size, sha256)`; `copy_stream(reader, writer)` is the same but without digest, used for pure transfer when the digest has already been computed by the caller. Buffers uniformly use `DIGEST_BUFFER_SIZE = 1 MiB`; `WRITE_BUFFER_SIZE` in `storage/mod.rs` is of the same order; it does not use the default 8 KiB buffer of `std::io::copy` (which inflates the number of system calls by two orders of magnitude for large files). `AppState::storage()` exposes the `LocalStorage` constructed from configuration; business domains must not concatenate storage paths themselves.

## Occupancy statistics

`GET /api/system/storage` has two measures: **actual filesystem usage** (Unix `statvfs` / Windows `GetDiskFreeSpaceExW`) and **database-registered bytes** (aggregate SQL). By default it uses the low-IO path `mode = "fast"`, which only performs one filesystem capacity probe, one aggregate SQL, and seven `is_dir()` checks, with cost independent of `data/` size, and caches the snapshot per `[storage].usage_cache_ttl_ms` (default `60000`; `0` disables caching); only with explicit `scan=true` does it recursively traverse the directory tree to obtain real bytes (`mode = "scan"`). `cratestack-infra::storage::usage` and `cratestack-infra::storage::capacity::filesystem_space` are both **blocking IO** and must be called in `spawn_blocking`. `ExportCapacityGuard::acquire` internally reuses the `available_bytes` of `filesystem_space` for space validation, so the capacity check before export and the report of `GET /api/system/storage` use the same measure.

| Function | Behavior |
| --- | --- |
| `scan_directory(root, UsageLimits)` | Explicit-stack depth-first traversal accumulating `metadata().len()` of regular files; does not follow symlinks (only counted in `skipped_count`); the budget is `UsageLimits { max_entries: 200000, max_depth: 12 }`, exceeding it sets `truncated` and returns immediately; a nonexistent directory returns `exists = false` rather than an error |
| `filesystem_space(dir) -> FilesystemSpace` | On Unix reads `f_blocks / f_bfree / f_bavail / f_frsize` via `libc::statvfs`; on Windows uses `GetDiskFreeSpaceExW`; both provide `total_bytes`, `used_bytes` (total capacity − free blocks) and `available_bytes` (remaining writable space for the current process); other platforms return all zeros |

By definition, the database-side `storage_bytes` (`distinct_storage_bytes`) is only a registered value and necessarily differs from actual disk usage: unregistered orphan files, indexes and manifests, `tmp/` staging, and log directories are not counted. The low-IO mode presents both side by side (without fabricating a difference); only the deep scan mode additionally gives `unregisteredBytes = managedBytes − databaseBytes`. The aggregate SQL is the private constant `DIRECTORY_STORAGE_SQL` inside `cratestack-platform` (`crates/cratestack-platform/src/storage_usage/mod.rs`, used by `totals.rs` in the same directory, not exported): the inner layer follows the dashboard's deduplication measure (taking the maximum `size_bytes` for the same `storage_path`), and the outer layer groups by the top-level directory prefixes `cargo/`, `rustup/`, `exports/`, `imports/`, `import-inbox/`, `tmp/`; unmatched paths are counted only in the total, not in directory details. For field definitions see the "Local storage usage" section of `docs/protocols/api.md`.

### Path normalization and result caching

`cratestack_platform::storage_usage` performs `absolutize` once for each of the three entry paths (`storage.root`, inbox, log directory) before scanning: it prefers `dunce::canonicalize`; when the path does not exist yet or permissions are insufficient, it takes the absolute path, canonicalizes the nearest existing ancestor with `dunce::canonicalize`, and appends the missing tail (unifying Windows 8.3 short names, symlinks, and case aliases); if both fail it keeps the absolute path. Then it is unified into platform form via `cratestack_infra::simplify_platform_path` (`dunce::simplified` strips the `\\?\` drive prefix when safe, `\\?\UNC\` is normalized to `\\`). The `external` check reuses `cratestack_infra::path_is_within` (platform-aware component comparison, case-insensitive on Windows and stripping the verbatim prefix regardless of length). The normalized root is used for both the `external` check and path display, so `storageRoot` and `entries[].path` in responses are always absolute paths, and symlink configuration will not cause entries within the root to be misjudged as "outside the root".

`StorageUsageCache` is the in-process single-entry cache for storage usage snapshots (internally a generic `SnapshotCache<StorageUsageView>`, recording `Arc<StorageUsageView>` and the write time), with validity from `[storage].usage_cache_ttl_ms`. `AppState` holds both the deep scan cache (`storage_usage_cache()`) and the low-IO cache (`storage_usage_fast_cache()`), and the two instances do not overwrite each other: the low-IO cache avoids repeating the aggregate SQL and `statvfs` on every poll, while the deep cache avoids repeated disk traversal. The same TTL is also used for the dashboard's `storageBytes` aggregation (four registration tables `UNION ALL` then a deduplicated sum by `storage_path`, a full table scan), so `AppState` additionally holds a `SnapshotCache<i64>`, and the three instances do not overwrite each other; the caches, like `SearchCache`, are isolated per application instance, and integration tests use separate schemas without interfering. On a hit it returns the last real statistics, with `duration_ms` and `scanned_at` retaining their original values (so the data timestamp is visible); on a hit the API layer sets `cached` to `true` and no longer accesses disk or database; `refresh=true` triggers re-statistics and overwrites the cache for the current mode; `invalidate()` is provided for subsequent write paths to actively invalidate.
