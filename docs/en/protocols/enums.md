# Enum Protocol

## What this document answers

Enum value conventions transferred across the API, database, and GUI.

## Rules

- Enums **always use stable `int code`** in JSON, the database, and cross-service transport; persisting or transmitting enum names is forbidden; published codes must not be modified or reused, and deprecated enums keep their code and are marked deprecated.
- On the Rust side, use `#[repr(i32)]` enums and provide `from_code(i32)` parsing (unknown values return `None` or `AppError`); database columns use `INTEGER`, not PG enum types.

## Value tables

### Admin permissions

| Enum | code |
| --- | --- |
| `AccessLevel` | ANONYMOUS=0, VIEWER=1, OPERATOR=2, SUPER_ADMIN=3 |
| `AdminRole` | SUPER_ADMIN=1, OPERATOR=2, VIEWER=3 |

- `AccessLevel` is the unified scale for "how much permission a request needs" and "how much permission the current account has"; a larger numeric value means higher permission, comparison uses `allows` (owned level ≥ required level), and the level only determines **page entry** and frontend menu pruning.
- `AdminRole` is the value of `users[].role` in the config file, mapped to the built-in role codes `super_admin` / `operator` / `viewer`; database roles are defined by `admin_role.code` and can be any custom code.

`Permission` is not a persisted enum; it is a permission catalog composed of stable int codes, segmented by domain: 100 repositories & proxy, 200 Cargo, 300 Rustup, 400 operations, 500 configuration & integration, 600 users & roles; new permissions may only be appended at the end of the corresponding domain; inserting in the middle or reusing deprecated numbers is forbidden. For the full code table, `categoryCode` grouping, built-in role permission sets, and the "path → permission" mapping, see section 2 of [auth.md](auth.md).

### Repositories and artifacts

| Enum | code |
| --- | --- |
| `RepositoryKind` | CARGO=1, RUSTUP=2 |
| `ArtifactKind` | CARGO_CRATE=1, RUSTUP_FILE=2, EXPORT_BUNDLE=3 |
| `ArtifactSource` | WEB_UPLOAD=1, CLI_UPLOAD=2, PROXY_CACHE=3, SYNC=4, CARGO_PUBLISH=5, LOCAL_SCAN=6 |
| `CrateVersionSource` | CARGO_PUBLISH=1, WEB_UPLOAD=2, CLI_UPLOAD=3, PROXY_CACHE=4, SYNC=5, LOCAL_SCAN=6 |

### Jobs

| Enum | code |
| --- | --- |
| `JobStatus` | PENDING=1, RUNNING=2, SUCCESS=3, FAILED=4, CANCELED=5 |
| `JobType` | RUSTUP_SYNC=1, CARGO_PROXY_PREFETCH=2, IMPORT=3, EXPORT=4, LOCAL_IMPORT_SCAN=5, METADATA_REBUILD=6, STORAGE_RECONCILE=7, CARGO_EXPORT=8, RUSTUP_IMPORT=9, CARGO_CRATE_IMPORT=10, CARGO_BUNDLE_PACK=11 |

### Proxy

| Enum | code |
| --- | --- |
| `ProxyProtocolType` | CARGO=1, RUSTUP=2 |
| `ProxyEndpointKind` | CARGO_INDEX=1, CARGO_CRATES=2, RUSTUP_DIST=3, RUSTUP_UPDATE=4 |
| `ProxyCacheNamespace` | GENERIC=1, CARGO_INDEX=2, CARGO_CRATE=3, RUSTUP_DIST=4, RUSTUP_UPDATE=5, RUSTUP_MANIFEST=6 |
| `ProxyCacheEntryState` | READY=1, STALE=2, REVALIDATING=3, INVALID=4 |
| `ProxyDiscoverySource` | PRESET=1, CARGO_CONFIG=2, CONVENTION=3 |
| `ProxyDiscoveryConfidence` | HIGH=1, MEDIUM=2, LOW=3 |

### rustup

| Enum | code |
| --- | --- |
| `RustupSnapshotMode` | METADATA=1, SELECTED=2, FULL=3 |
| `RustupSnapshotStatus` | PENDING=1, RUNNING=2, SUCCESS=3, FAILED=4 |
| `RustupChannelPointerStatus` | DISCOVERED=1, MIRRORING=2, READY=3, PROMOTED=4 |
| `RustupChannelScope` | FULL=0, SELECTED=1 |
| `RustupPackageFileStatus` | PENDING=1, DOWNLOADING=2, DOWNLOADED=3, FAILED=4 |
| `RustupSyncTaskStatus` | PENDING=1, RUNNING=2, PAUSED=3, STOPPING=4, STOPPED=5, SUCCESS=6, PARTIAL_FAILED=7, FAILED=8, CANCELED=9, CANCELING=10 |
| `RustupSyncTaskPhase` | METADATA=1, PLANNING=2, DOWNLOADING=3, VERIFYING=4, COMPLETED=5, UPDATE_ROOT=6 |
| `RustupSyncTaskAction` | PAUSE=1, RESUME=2, STOP=3, CANCEL=4, RETRY_FAILED=5, DELETE=6 |
| `RustupSyncFileStatus` | PENDING=1, QUEUED=2, RUNNING=3, PAUSED=4, DOWNLOADED=5, FAILED=6, SKIPPED=7 |
| `RustupExportSelectionMode` | ALL=1, VERSIONS=2, CHANNEL_POINTERS=3 |
| `RustupProxySelectionMode` | AUTO=1, INCLUDE=2 |
| `RustupVersionChainScope` | FULL=1, SELECTED=2 |

### Local scan and chunked upload

| Enum | code |
| --- | --- |
| `LocalScanType` | IMPORT_INBOX=1, REBUILD_METADATA=2, STORAGE_RECONCILE=3 |
| `LocalScanFileType` | CARGO_CRATE=1, CARGO_REPOSITORY_BUNDLE=2, RUSTUP_FILE=3, RUSTUP_REPOSITORY_BUNDLE=4, METADATA_RECORD=5 |
| `LocalScanItemStatus` | IMPORTED=1, SKIPPED=2, FAILED=3, MOVED=4, COPIED=5, DELETED=6 |
| `ChunkUploadType` | REPOSITORY_BUNDLE=5 |

### Deployment and network environment

| Enum | code |
| --- | --- |
| `DeploymentMode` | AUTO=1, INTRANET=2, INTERNET=3, MIXED=4 |
| `NetworkEnvironment` | UNKNOWN=0, INTRANET=1, INTERNET=2, MIXED=3, LOCKED_OFFLINE=4 |

The two enums have different meanings: `DeploymentMode` is the configuration value of `[deployment] mode` (1 means automatic determination, and the server derives the actual environment from it), while `NetworkEnvironment` is the derived result, with `0` meaning not yet determined. Their codes overlap but are not interchangeable: `GET /api/system/network-environment` returns both the `deploymentMode` and `environment` fields.

### Supply-chain governance and event subscription

| Enum | code |
| --- | --- |
| `WebhookEventType` | CRATE_PUBLISHED=1, CRATE_YANKED=2, CRATE_UNYANKED=3, OWNER_ADDED=4, OWNER_REMOVED=5 |
| `WebhookDeliveryStatus` | PENDING=1, DELIVERING=2, SUCCEEDED=3, FAILED=4 |

The protocol names of `WebhookEventType` (values of the `X-CrateStack-Event` request header) are, in order, `crate.published`, `crate.yanked`, `crate.unyanked`, `owner.added`, `owner.removed`; the numeric codes are used for the database column `webhook_delivery.event_type` and the subscription `events` array, while the protocol names appear only in HTTP headers; the two are not interchangeable.

## Adding a new enum

1. Register the name and code in this document.
2. Add the `#[repr(i32)]` definition and `from_code` parsing in the protocol module of the corresponding crate (admin levels/roles/permissions are in `crates/cratestack-common/src/auth.rs` and `permission.rs`; business enums are in their respective domain crates).
3. Database columns use `INTEGER`; migration scripts only add columns, never enum constraints.
4. If it is a breaking change, a new ADR must be added.
