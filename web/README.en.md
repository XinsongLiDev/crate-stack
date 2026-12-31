# Web Admin UI

[简体中文](README.md)

## What this document answers
The CrateStack web admin backend, built with Vue 3.5 + TypeScript 6 + Vite 8 + Element Plus 2.14 + Pinia 4 + Vue Router 5 + axios 1.21 + vue-i18n 11 + UnoCSS 66 (utilities dayjs, nprogress, @vueuse/core), covering all backend management APIs: Cargo registries and protocol debugging, Rustup snapshots/sync/channels, registry and proxy configuration, import/export, task center, local scanning, Webhook subscriptions, runtime monitoring (`/system/metrics`: CPU / memory / disk / load / QPS / error rate / latency) and system runtime status; requires Node 22.12+ or 24.

## Commands
~~~bash
npm ci                  # install dependencies
npm run dev             # dev server, default http://localhost:8090
npm run typecheck       # vue-tsc --noEmit, must be 0 errors
npm run build           # production build to dist/
npm run preview         # preview build artifacts
npm run check:styles    # style convention check, wired into CI
~~~

## Connecting to the backend
The backend does not configure CORS (`[server.cors].allowed_origins` defaults to empty); development must go through the Vite proxy, production must be same-origin with the backend, and direct cross-origin connections are forbidden:

| Environment | Variable / path | Value | Description |
| --- | --- | --- | --- |
| Development | `VITE_APP_BASE_API` | `/dev-api` | Vite proxy rewrites it to `/api` |
| Development | `VITE_APP_PROXY_TARGET` | `http://localhost:8080` | Backend address |
| Development | `/swagger-ui`, `/api` | Same target | Passes straight through to the embedded Swagger UI and its hardcoded `/api/openapi.json`, without prefix rewriting |
| Production | `VITE_APP_BASE_API` | `/api` | Same-origin, same prefix; `/`, `/assets/**` are served directly by the backend (`dist/` embedded at compile time, see the next section) |

## Embedding build artifacts into the backend
`crates/cratestack-api/build.rs` converts `web/dist/` at compile time into an `include_bytes!` resource table (with content SHA-256 as strong ETag), distributed with `cratestack-server`: `npm run build --prefix web` → `cargo build --release -p cratestack-server` → `./target/release/cratestack-server` (`http://localhost:8080/` is the admin UI).

- The backend serves `/` (`index.html`), `/assets/**` (`public, max-age=31536000, immutable`) and the SPA fallback; `/api/**`, `/swagger-ui/**` and unmatched paths with file extensions do not fall back and keep the unified JSON 404. Frontend static assets are anonymously accessible (otherwise the login page itself would return 401); `/api/**` still enforces the four access levels (0 anonymous / 1 read-only / 2 operations / 3 superuser).
- When `dist/` does not exist, `build.rs` only prints `cargo:warning` and generates an empty resource table; disable embedding with `[server] embed_web = false` (`CRATESTACK_SERVER__EMBED_WEB=false`), in which case the frontend needs a separate static server and `/api/` and `/swagger-ui` must be reverse-proxied to the backend.

## Directory structure
src/api/ HTTP clients, DTO types (types.ts), enum mappings (enums.ts), APIs per domain; src/components/ PanelHeading, FilePicker, PlatformPicker; src/i18n/ locales/<locale>/<domain>.ts; src/layout/ app shell, sidebar, navbar, tabs; src/router/ static routes index.ts, menu derivation menu.ts; src/store/ session, app shell, UI preferences; src/styles/ index.css only theme tokens and Element Plus global overrides; src/utils/ common utilities; src/views/ pages organized in subdirectories by business domain

## Styling (UnoCSS)
- All styles come from `uno.config.ts`: `theme` defines the px spacing scale, border radii, shadows, and `colors.app.*`/`colors.el.*` semantic colors; `shortcuts` defines design-system classes (`page-card`, `section-bar`, `metric-card`, `tags-contextmenu`, etc., 126 in total); `src/styles/index.css` only holds the `--app-*` tokens for `:root`/`html.dark`, the base reset, and Element Plus global overrides.
- Templates use class names directly: `<style>`/`<style scoped>` and new `.scss`/`.css` files are forbidden; widths and spacing use `w-full`, `w-[220px]`, `mt-3`, `flex-1`; static `style="..."` is forbidden (only runtime-computed values such as coordinates use `:style`); colors use only semantic colors (`text-app-muted`, `bg-app-surface`, `border-app-border`, `text-el-primary`), so dark mode works automatically; when overriding Element Plus internal structure, double underscores in any variant must be written with four backslashes (`[&_.el-card\\\\_\\\\_header]:px-4`). `npm run check:styles` verifies there are no `<style>` blocks, no extra style files, no literal color values, and no static `style`; after changing `uno.config.ts`, run `npm run build` to verify.

## Internationalization and theme
- Language packs live in `src/i18n/locales/zh-CN/` and `src/i18n/locales/en-US/`, one flat "dot-separated key → text" map per domain, auto-merged by `src/i18n/index.ts` via `import.meta.glob`; the two key sets must be identical. Components use `useI18n().t`/`$t`, non-component modules (interceptors, enum mappings, route guards) use `translate(key, named?)`; enum labels store i18n keys in `src/api/enums.ts`, and rendering uniformly goes through `labelOf`/`tagTypeOf`/`textOf`. Language preference is persisted in `localStorage` under `cratestack-locale` (`zh-CN`/`en-US`, Chinese by default); theme `light`/`dark`/`auto` (follows `prefers-color-scheme`) is persisted in `cratestack-theme`; dark mode overlays `element-plus/theme-chalk/dark/css-vars.css` via `html.dark`; the switcher is fixed at the right side of the navbar, with state held centrally by `src/store/preference.ts`, and pages must not implement their own.

## API conventions and constraints
- Regular APIs return `ApiResult<T>` (`{code, message, requestId, timestamp, data}`), unwrapped uniformly by `http.ts`, with `code !== "OK"` rejecting; paginated APIs return `PageResult<T>` (`{items, page, size, total, hasNext}`), with `page` starting at 1; business enums always use stable `int code`, pages decide only by `code`, and different enums each maintain their own label mapping even when their codes overlap.
- Cargo protocol APIs (`/api/cargo/{registryCode}/**`) are not wrapped in `ApiResult`; the token is the raw `Authorization` value rather than `Bearer`: they must go through `rawAuthorization` and set `skipErrorMessage`; download APIs return binary streams, the filename is parsed from `Content-Disposition`, and when the error body cannot be parsed only the HTTP status code is shown.
- Every request automatically carries `X-Request-Id`; admin authentication prefers the same-origin cookie obtained from `POST /api/admin/session`, falling back to `Authorization: Bearer <token>` (`localStorage` key `cratestack-admin-token`) only when not logged in but a shared token is stored locally. The API docs page `/system/api-docs` uses `fetchOpenApiDocument()` from `src/api/docs.ts` to fetch `/api/openapi.json` (first with the `VITE_APP_BASE_API` prefix, falling back to the same-origin absolute path on failure); `src/utils/openapi.ts` handles schema parsing and endpoint grouping; the Swagger UI tab embeds `/swagger-ui/` in a same-origin `iframe` (trailing slash required).
- Pages only call functions exposed by `src/api`; writing raw `axios` or concatenating URLs directly is forbidden; large files must use chunked upload (`chunkUpload.uploadFileInChunks`, chunk size taken from the `chunkSize` returned by the server session, default 64 MiB, corresponding to `[chunk_upload] default_chunk_size`) and must not be read into memory all at once; polling uniformly uses `window.setInterval` + `onBeforeUnmount` cleanup, with no leftover timers; new pages must be registered in both `src/router/index.ts` and the business domain grouping; menus are derived automatically from `constantRoutes`.

## Known toolchain pitfalls and verification requirements
When a literal `//` appears in a template attribute value, `vue-tsc` misjudges `ref` as already unwrapped, causing the whole template block's `v-model` to report `Property 'value' does not exist`; literals containing `//` such as URLs must be defined as constants in `<script setup>` before binding.

1. `npx vue-tsc --noEmit` 0 errors; 2. `npm run build` succeeds; 3. Page changes must be verified against a real backend to confirm data backfilling; do not rely only on type checking.
