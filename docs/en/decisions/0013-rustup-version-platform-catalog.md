# ADR 0013: rustup Version-Based Platform Catalog Resolution and Single Platform Selector

What this document answers: Why rustup sync tasks moved from global platform candidates to per-version platform catalog resolution, how the server validates scope, and why the frontend keeps a single platform selector that automatically distinguishes host and target roles.

- Status: Accepted | Date: 2026-12-20

## Background

rustup sync tasks and snapshot supplemental pulls previously used platform candidates from the global `GET /api/rustup/catalog`; that catalog aggregated the entire snapshot matrix (falling back to the built-in platform allowlist when the matrix was empty) without distinguishing the target version. Users could choose platforms that did not actually exist for the target version or components not included, and the task only discovered an empty scope during planning; meanwhile the Web `PlatformPicker` had only one selection, and on submit wrote the same triple into both `hostTriples` and `targetTriples`, losing the distinction between host platforms and cross-compilation target platforms.

## Decision

1. **Versioned platform catalog endpoint**: `GET /api/rustup/versions/{version}/platforms`, returning `hostPlatforms`, `targetPlatforms`, and the available `components` of each platform by version. The resolution order is fixed: available package files of existing snapshots → local `rustup/dist-cache/dist` manifest cache → fetch the upstream manifest via the rustup proxy; upstream manifests are cached in-process by "manifest path + proxy signature", with the TTL taken from `[proxy.cache].rustup_manifest_ttl_ms`.
2. **Server validates sync scope**: `mode = 2` (SELECTED) sync task creation, snapshot supplemental pull pre-check/supplement/cache completion all validate host platforms, target platforms, and components against the target version, returning `40003` (400) when a platform is unsupported or a component is not included; an empty scope also returns `40003`. `mode = 1` (METADATA) and `mode = 3` (FULL) do not validate platform scope; `*` is treated as a wildcard in the platform dimension, skipping platform validation but still validating components.
3. **Readable planning errors**: when the SELECTED scope has no usable files after filtering, the error changes from `40006` (Cargo export registry count limit, semantically mismatched) to `40003` (400, sync scope cannot be empty).
4. **Frontend single platform selector F1**: keep one `PlatformPicker`, with candidates from the versioned catalog carrying `hostAvailable` / `targetAvailable` roles; a triple with the host role automatically counts into both `hostTriples` and `targetTriples`, while a target-only triple counts only into `targetTriples`, no longer requiring the same platform to be selected twice. Switching versions reloads the catalog and removes unavailable platforms; submission is blocked when the catalog fails to load or is not ready; `mode = 3` (FULL) disables the platform selector; supplemental pull prefill preserves host/target semantics separately and deduplicates the display.

## Impact

- Adds 1 path, 1 operation, and 2 component schemas (`RustupVersionPlatformsView`, `RustupVersionPlatformView`); `GET /api/rustup/catalog` remains unchanged, continuing as the export page, global candidate catalog, and fallback source.
- Versioned catalog resolution accesses the upstream proxy when no snapshot covers the version; purely offline deployments must ensure existing snapshots or a local manifest cache.
- Frontend platform role merging/splitting and request body assembly are extracted to `web/src/views/rustup/syncTaskCreateForm.ts` (`fallbackPlatform`, `buildVersionPlatformOptions`, `buildPlatformScope`, `isTargetOnlySelection`, `sameComponentSet`, `buildSupplementRequest`, `buildCreateRequest`), covered by `web/src/views/rustup/syncTaskCreateForm.test.ts`; dialog components only hold UI state and call these pure functions, avoiding duplicated template and platform role rules.
