# Admin Authentication and Authorization

What this document answers: how admins log in, what format tokens take, how accounts bind to roles, what rules decide whether each endpoint is allowed, and how to register permissions when adding an endpoint.

This document is the single source of truth for the permission catalog, built-in roles, and the "path → permission" mapping; for endpoint implementation conventions see the AdminSessionController / AdminRoleController / AdminUserController subsections of [api.md](api.md), and for `[admin.auth]` configuration items see [config.md](config.md).

## 1. Model: role = access level + permission set

| Dimension | Carrier | Purpose | Defined in |
| --- | --- | --- | --- |
| Access level `AccessLevel` | `level` column of the role row | Determines **page entry**: frontend route `meta.level` and sidebar menu pruning | `crates/cratestack-common/src/auth.rs` |
| Permission set `PermissionSet` | `permissions_json` column of the role row | Determines **whether an endpoint is allowed**: evaluated per request by backend middleware | `crates/cratestack-common/src/permission.rs` |

The level is used both for frontend page entry and as the backend fallback gate: registered paths first require the level to be at least the baseline for that method (read-only methods `VIEWER`, write methods `OPERATOR`), then require the permission set to contain the corresponding permission; unregistered paths only check the level. Both conditions must hold (see section 7), so a custom role with "low level but some write permission" can neither enter the page nor call the endpoint, and a role with a sufficient level but missing the permission likewise gets `403`. The level keeps the page-entry responsibility because frontend routes and menus need a comparable ordering, not 23 booleans.

Why not a single four-level access level: a four-level total order cannot express combinations like "can view the operations dashboard but cannot trigger sync", and tightening can only downgrade the whole role; a new business domain would have to go back to the middleware path table, coupling business and authorization in the same file; accounts could only be written in the configuration file, and changing one account required restarting the process.

Access level values (stable int code, total order, larger numeric value means more permission, `allows` uses numeric comparison):

| Level | code | Built-in role code | Description |
| --- | --- | --- | --- |
| `ANONYMOUS` | 0 | `anonymous` (not a real role) | Can only access anonymous prefixes and health checks |
| `VIEWER` | 1 | `viewer` | Read-only |
| `OPERATOR` | 2 | `operator` | Daily operations write actions |
| `SUPER_ADMIN` | 3 | `super_admin` | All permissions |

## 2. Permission catalog

Permissions are stable int codes segmented by domain: 100 repositories & proxy, 200 Cargo, 300 Rustup, 400 operations, 500 configuration & integration, 600 users & roles. **New permissions may only be appended at the end of the corresponding domain**; inserting in the middle or reusing deprecated numbers is forbidden.

| code | Name | Group key `categoryCode` | Description |
| --- | --- | --- | --- |
| 101 | `REPOSITORY_READ` | `repository` | View repositories and proxy source configuration |
| 102 | `REPOSITORY_WRITE` | `repository` | Add, modify, delete repositories and proxy sources |
| 201 | `CARGO_USER_READ` | `cargo` | View Cargo users |
| 202 | `CARGO_USER_WRITE` | `cargo` | Manage Cargo users and their publish tokens |
| 211 | `CARGO_REPOSITORY_READ` | `cargo` | View Cargo repository import/export jobs |
| 212 | `CARGO_REPOSITORY_WRITE` | `cargo` | Execute Cargo repository import/export and local packaging |
| 301 | `RUSTUP_READ` | `rustup` | View rustup snapshots, channels, and sync jobs |
| 302 | `RUSTUP_WRITE` | `rustup` | Trigger rustup sync, modify channel pointers |
| 311 | `RUSTUP_REPOSITORY_READ` | `rustup` | View rustup repository import/export jobs |
| 312 | `RUSTUP_REPOSITORY_WRITE` | `rustup` | Execute rustup repository import/export and upload sessions |
| 401 | `JOB_READ` | `operations` | View the job center |
| 402 | `JOB_WRITE` | `operations` | Cancel, retry jobs |
| 411 | `SYSTEM_READ` | `operations` | View dashboard, metrics, memory, logs, and network probes |
| 412 | `SCAN_WRITE` | `operations` | Trigger local scans |
| 421 | `ARTIFACT_READ` | `operations` | View artifacts |
| 422 | `ARTIFACT_WRITE` | `operations` | Delete or register artifacts |
| 501 | `WEBHOOK_READ` | `integration` | View webhook endpoints and delivery records |
| 502 | `WEBHOOK_WRITE` | `integration` | Manage webhook endpoints and redelivery |
| 511 | `CHUNK_UPLOAD` | `integration` | Use chunked upload sessions |
| 601 | `USER_READ` | `identity` | View admin users |
| 602 | `USER_WRITE` | `identity` | Add, modify, disable, delete admin users |
| 611 | `ROLE_READ` | `identity` | View roles |
| 612 | `ROLE_WRITE` | `identity` | Add, modify, delete roles |

Group keys correspond one-to-one with domain prefixes: `1xx` → `repository`, `2xx` → `cargo`, `3xx` → `rustup`, `4xx` → `operations`, `5xx` → `integration`, `6xx` → `identity`, returned by `Permission::category_code()`; once released, the values must not be rewritten. The description column of the table above corresponds to the frontend copy keys `system.roles.permission.<code>.name` and `.desc`; permissions are an ascending int code array in JSON (e.g. `[101,401,411]`), persisted as `admin_role.permissions_json`, and checked in-process via `PermissionSet` (64-bit bitmap) `contains`; unknown codes always return `400` + `40003`.

`GET /api/admin/permissions` returns the three items `{ code, name, categoryCode }`, **with no display copy**: `name` is the stable English identifier (e.g. `REPOSITORY_READ`), `categoryCode` is the group key from the table above. Group titles, permission short names, and descriptions are all fetched by the frontend from language packs by `code` (`system.roles.category.<key>`, `system.roles.permission.<code>.name|desc`), so a new permission must also add both Chinese and English copy in `web/src/i18n/locales/{zh-CN,en-US}/system-roles.ts`, otherwise the page falls back to displaying the English identifier.

The role edit dialog renders the permission catalog as a two-level checkbox tree (aligned with RuoYi's role permission assignment interaction): root nodes are the groups corresponding to `categoryCode`, leaves are the permissions themselves; the tree aggregates by `categoryCode` only on the frontend, and the backend does not send parent-child relationships or ordering; group nodes use synthetic key `group:<categoryCode>`, and leaf node keys are the string form of the permission code. Checking a group equals authorizing the whole group (with parent-child linkage enabled, it cascades checking/unchecking all leaves); on submit only leaves are taken and restored to an ascending int code array, so `group:*` never enters `permissions`. After disabling "parent-child linkage", group nodes degenerate into plain titles (no checkbox rendered), and permissions can only be checked one by one. The whole tree is disabled for the `super_admin` role, and the edit dialog still shows the `system.roles.permissionLocked` hint at the top.

## 3. Built-in and custom roles

At startup `AdminRoleService::ensure_builtin_roles` writes the three built-in roles into `admin_role` (existing ones are left untouched):

| Code | Name | Level | Permission count | Permission scope |
| --- | --- | --- | --- | --- |
| `super_admin` | Super user | 3 | 23 | Full permission catalog |
| `operator` | Operator | 2 | 19 | `OPERATOR_SCOPE`: all read-only + all write operations, excluding 601/602/611/612 |
| `viewer` | Read-only | 1 | 11 | `READ_ONLY`: 101/201/211/301/311/401/411/421/501/601/611 |

Custom roles are created via `POST /api/admin/roles`: code 2–64 characters of lowercase letters, digits, underscores, and hyphens, `level` takes 0–3, `permissions` any subset of the permission catalog. Constraints:

- Built-in roles have `builtin = true`: cannot be deleted, `level` cannot be modified; `super_admin` permissions cannot be trimmed. Name, description, and permissions of non-super built-in roles can be adjusted (adjustments take effect immediately for all accounts holding the role).
- Deleting a custom role still referenced by any `admin_user` returns `409` + `40901`, with the reference count in the message; duplicate code returns `409` + `40901`; missing returns `404` + `40402`.
- Modifying a built-in role's level, deleting a built-in role, or trimming super user permissions all return `400` + `40002`.

## 4. Admin users

The `admin_user` table stores accounts; passwords are Argon2id PHC strings (`password_hash` column), never returned in responses.

| Field | Constraint |
| --- | --- |
| `username` | 3–64 characters: lowercase letters, digits, underscore, hyphen; `trim` + `to_ascii_lowercase` before persistence |
| `password` | 8–128 characters, present only on write; never in display or logs in plaintext |
| `displayName` | Optional, max 128 |
| `roleCode` | Must exist in `admin_role` (including built-in roles), otherwise `404` + `40402` |
| `enabled` | Once disabled, existing sessions of the account become invalid immediately (the auth layer re-checks account status per request) |
| `description` | Optional, max 512 |

Constraints and error codes:

- Duplicate login name `409` + `40901`; account missing `404` + `40402`.
- Disabling or deleting the last enabled `super_admin` account returns `400` + `40008`, with the message "The system must retain at least one enabled super user".
- Password digest computation and verification are CPU-intensive operations and are always wrapped in `tokio::task::spawn_blocking`.

`GET /api/admin/users` is paginated, `page` starts at 1; returns `{items, page, size, total, hasNext}`, each item contains `username`, `displayName`, `roleCode`, `roleName`, `enabled`, `description`, `lastLoginAt`, `createdAt`, `updatedAt`.

## 5. Login and credential priority

`POST /api/admin/session` accepts only one request body shape: `{username, password}`. After trimming leading and trailing whitespace, `username` must be 1–128 Unicode characters, and `password` must be 1–1024 bytes; out of range or empty returns `400` + `40008`. This field validation runs before the rate limiter reservation and does not count toward the failure count. When authentication is enabled, matching proceeds in the following order; only a failure at the previous level moves on to the next:

| Priority | Source | Credential | Verification | Resulting role |
| --- | --- | --- | --- | --- |
| 1 | Database `admin_user` | `username` + `password` | Argon2id digest verification; `enabled = false` counts as failure | The account's `role_code` |
| 2 | Config `[admin.auth].users` | `username` + `password` | Constant-time comparison of raw bytes | `role` field mapped to a built-in code |
| 3 | Config `[admin.auth].username` / `password` | `username` + `password` | Same as above | Fixed `super_admin` |

- `users[].role` in config only accepts `super_admin` / `operator` / `viewer` (case-insensitive, no aliases); custom roles can only come from the database.
- When the role row is missing, fall back to `fallback_permissions(role_code)` / `fallback_level(role_code)`: built-in codes take their presets, unknown codes are treated as read-only; when the role service is not wired (pure config accounts) they are likewise resolved as built-in roles.
- Database failures during role lookup always return `500` + `50001` and must not fall back to built-in role permissions: protected endpoints deny access, `GET /api/admin/session` returns a server error rather than an anonymous view, and database account login does not issue a session.
- After a successful login, `last_login_at` is written back asynchronously; all failures return `401` + `40101`; when the account does not exist, an isochronous verification is still performed (fixed dummy digest) to prevent enumerating usernames via response time. When authentication is disabled (`admin.auth.enabled = false`), the super user view is returned directly without writing a Cookie.

### Login rate limiting and audit

- When authentication is enabled, `POST /api/admin/session` first queries the in-process rate limiter by `client_ip + username.trim().to_ascii_lowercase()`. The same key is locked for 5 minutes after 5 consecutive failures within 15 minutes; the same client IP is likewise locked for 5 minutes after 20 accumulated failures across usernames within 15 minutes, preventing username rotation from bypassing the single-key limit; during lockout it returns `429` + `42902`, the message includes the remaining seconds, the response carries a `Retry-After` header, and even a correct password is rejected.
- After the nth failure for the same IP + username, the next attempt is delayed by `min(100ms × 2^(n-1), 2000ms)` (n starts at 1); a successful login clears the key's failure count and lock, and expiry of the 15-minute window or the lock also clears the key's failure count; the IP-level accumulated failure count is not cleared by a single success, only by window or lock expiry.
- When checking, the rate limiter also reserves in-flight login attempts (in both dimensions: per IP + username and per IP); concurrent attempts count toward the current failure budget, and when the threshold is reached it immediately returns `429`, so extra requests are not let through before authentication completes.
- Only credential errors `40101` count as failures; empty usernames, empty passwords and other `40008` validation errors and internal errors do not count as failures, but all write audit logs.
- The client IP comes from TCP connection information `ConnectInfo<SocketAddr>`; `X-Forwarded-For` is not trusted; in tests or when connection information is absent it is recorded as `unknown`.
- Rate-limit state is in-process memory: cleared on restart, not shared across instances; at most 4096 IP + username keys and 1024 IP keys are tracked; when full, expired entries are pruned first, and if still under pressure the oldest entry without in-flight attempts is evicted. In multi-instance deployments without gateway rate limiting, each instance counts independently.
- Login audit uses `tracing`, target `cratestack::admin::audit`, with fixed fields `event = "admin_login"`, `outcome` (`success` / `failure` / `locked`), `username`, `client_ip`, `subject` (`database` / `config` / `disabled`), `reason` (`validation_failed` / `invalid_credentials` / `internal_error`), `request_id`, plus `retry_after_secs` when rate-limited; **no field ever records the password**.
- Rate-limit parameters are code constants (`crates/cratestack-platform/src/admin/throttle.rs`); no configuration items or audit tables are currently provided; see `docs/decisions/0010-admin-login-throttle-and-audit.md` for the trade-offs.

## 6. Session token

Cookie: `{cookie_name}=v2.{expires_at}.{subject}.{credential_version}.{hex(role_code)}.{hex(username)}.{hex(hmac_sha256)}`, attributes `HttpOnly; SameSite=Strict; Path=/; Max-Age={session_ttl_ms / 1000}`; when `cookie_secure = true`, `Secure` is appended (rendered by the `cookie` crate, positioned before `Path`); logout writes `Max-Age=0`. The request side parses the `Cookie` header via the `cookie` crate's `Cookie::split_parse` (no percent-decoding).

- `subject` is `db` (database `admin_user`) or `config` (`admin.auth.users` or the preset super user); `credential_version` is `admin_user.credential_version` in `db` tokens, and the keyed fingerprint of the current password in `config` tokens.
- When a database account token is replayed, it is verified against the current row: a missing row, a disabled account, or a mismatched `credential_version` is rejected outright, **never falling back to the role in the token or to a config account**; after a password change only that account's old sessions become invalid.
- When a config account token is replayed, the account is looked up again from the current config, the password fingerprint is recomputed, and the current role is taken; after account deletion or password change, old sessions become invalid, and role changes take effect on the next request.
- The `hmac_sha256` key is fixed to `admin.auth.session_secret` (at least 32 bytes when authentication is enabled, independent of the login password); rotating this key invalidates all old sessions. The default config is an empty string; when authentication is enabled it must be provided via the config file or `CRATESTACK_ADMIN__AUTH__SESSION_SECRET`, and configuration validation rejects values shorter than 32 bytes.
- The role code `hex(role_code)` is UTF-8 hex (not an int code); after decoding, `admin_role` is looked up to obtain the level and permissions — therefore **role permission reduction, account disabling, or deletion take effect immediately on the next request**, without waiting for session expiry.
- Tokens are stateless and not persisted; tokens whose `expires_at` has passed are invalid. The admin side only accepts same-origin session cookies and not the `Authorization` header; `Authorization` on the Cargo protocol path only carries Cargo publish tokens; the two paths are not interchangeable.

`GET /api/admin/session` returns, for example, `{"enabled": true, "authenticated": true, "username": "audit", "role": "VIEWER", "roleCode": "auditor", "level": 1, "permissions": [101, 401, 411, 421]}`. `role` is the level name, `roleCode` is the role code, `permissions` is ascending. The anonymous view is `{authenticated: false, username: null, role: "ANONYMOUS", roleCode: "anonymous", level: 0, permissions: []}`.

## 7. Allow rules: level gate + permission set

The middleware is in `crates/cratestack-api/src/auth.rs`, the mapping table in `crates/cratestack-api/src/permission.rs`:

1. Unauthenticated: `ALWAYS_PUBLIC_PATTERNS` (`/api/admin/session`) and `ANONYMOUS_PATTERNS` are allowed, everything else `401`.
2. Authenticated: first compute the minimum level via `required_level(method, path)` (read-only methods `VIEWER`, write methods `OPERATOR`, and `SUPER_ADMIN` when hitting `SUPER_ADMIN_PATTERNS`); if `principal.level().allows(required)` is false, `403` + `40303`.
3. After the level passes, if `required_permission(method, path)` returns `Some(p)` and the permission set does not contain `p`, likewise `403` + `40303` (message "Insufficient permissions for the current account"; `40301` is only used when a Cargo owner modification is rejected). Both conditions must hold for the request to be allowed, so even a super-user-level account must actually hold the permission; the level cannot bypass the permission check. Paths with no registered permission only check the level in step 2.

Outside the anonymous prefixes, the "path → permission" mapping covers all business prefixes; the only paths returning `None` are anonymous segments and `/api/cargo/**` protocol paths (the latter protected by Cargo's own publish token mechanism):

| Path prefix | Read-only methods | Write methods |
| --- | --- | --- |
| `/api/admin/cargo-users` | 201 | 202 |
| `/api/admin/users` | 601 | 602 |
| `/api/admin/roles`, `/api/admin/permissions` | 611 | 612 |
| `/api/repositories`, `/api/proxy-repositories` | 101 | 102 |
| `/api/cargo-repositories`, `/api/cargo/*/versions`, `/api/cargo/*/indexes/rebuild` | 211 | 212 |
| `/api/rustup-repositories` | 311 | 312 |
| `/api/rustup` (rest) | 301 | 302 |
| `/api/jobs` | 401 | 402 |
| `/api/local-scans` | 411 | 412 |
| `/api/artifacts` | 421 | 422 |
| `/api/webhooks` | 501 | 502 |
| `/api/chunk-uploads` | 511 | 511 |
| `/api/dashboard`, `/api/system` | 411 | 411 |

"Read-only methods" are `GET` / `HEAD` / `OPTIONS`. When computing the level, first check `SUPER_ADMIN_PATTERNS` and `SUPER_ADMIN_CARGO_PATTERNS`, then `ANONYMOUS_PATTERNS` (allowed for all methods), `ANONYMOUS_READ_PATTERNS` (allowed for read-only methods only), and Web static assets; for the remaining paths, `GET` and the like require `VIEWER` and the rest require `OPERATOR`. Write endpoints under snapshot prefixes (delete, backfill, completion, and preview) are not anonymous paths. `SUPER_ADMIN_PATTERNS` only keeps the account and role management paths covered by `USER_*` / `ROLE_*` (neither is in `OPERATOR_SCOPE`); repositories, proxy sources, import/export, chunk uploads, and webhooks belong to the operations scope and are decided by the permission set, so both `operator` and custom roles holding the corresponding write permission can operate them.

| Pattern set | Paths |
| --- | --- |
| `ALWAYS_PUBLIC_PATTERNS` | `/api/admin/session` |
| `ANONYMOUS_PATTERNS` (all methods) | `/api/health`, `/api/health/ready`, `/api/admin/session`, `/api/cargo/**` |
| `ANONYMOUS_READ_PATTERNS` (GET/HEAD/OPTIONS only) | `/api/rustup/dist/**`, `/api/rustup/update/**`, `/api/rustup/snapshots/**` |
| `SUPER_ADMIN_PATTERNS` | `/api/admin/users/**`, `/api/admin/roles/**` |
| `SUPER_ADMIN_CARGO_PATTERNS` | `/api/cargo/*/versions`, `/api/cargo/*/indexes/rebuild` |

## 8. How to register permissions when adding an endpoint

1. Append the code at the end of the corresponding domain in the `Permission` enum in `crates/cratestack-common/src/permission.rs`, also add `category_code()` (if crossing into a new domain), `READ_ONLY` / `OPERATOR_SCOPE` (if it falls in the read-only or daily operations scope), and add the name and description copy for that code in both frontend `system-roles.ts` files.
2. Register the new path prefix and method distinction in `required_permission` in `crates/cratestack-api/src/permission.rs`, and update sections 2 and 7 of this document (permission catalog and "path → permission" mapping).
3. On the frontend, declare `meta.level` for the new page in `web/src/router/index.ts`, and gate write action buttons with `session.can(permission)` (see "Access levels and menu filtering" in `web/AGENTS.md`).
4. Integration tests must cover at least: allowed with permission, `403` without permission, `401` unauthenticated.
