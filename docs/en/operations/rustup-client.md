# rustup Client Integration

## What this document answers

How an intranet client points `rustup` at this service: which environment variables are required, which route of this service each variable corresponds to, which channel the `rustup-init` bootstrap phase and the toolchain installation phase each use, and how to verify each item after integration. This document covers only the client side; for server-side rustup proxy implementation conventions see `RustupProxyController` in [../protocols/api.md](../protocols/api.md); for the upstream origin URLs and the semantics of `client_dist_server` see `[proxy.rustup]` in [../protocols/config.md](../protocols/config.md); for mandatory reverse proxy changes see [reverse-proxy.md](reverse-proxy.md).

## Two Environment Variables and Two Channels

The official `rustup` client recognizes only two server address environment variables; they are unrelated to the language toolchain itself and must be set explicitly by the user:

| Environment variable | Official default | Corresponding route in this service | Purpose |
| --- | --- | --- | --- |
| `RUSTUP_DIST_SERVER` | `https://static.rust-lang.org` | `GET /api/rustup/dist/{*path}` | Fetch the `dist/channel-rust-*.toml` manifest and toolchain packages referenced in the manifest |
| `RUSTUP_UPDATE_ROOT` | `https://static.rust-lang.org/rustup` | `GET /api/rustup/update/{*path}` | `rustup-init` bootstrap files, `release-stable.toml`, and installers for `rustup self update` |

Both routes are **public endpoints** (public prefixes `/api/rustup/dist/**`, `/api/rustup/update/**` in `crates/cratestack-api/src/auth.rs`), requiring neither a Cookie nor `Authorization`. Both variable values must be base addresses with paths appended to them, without a trailing slash:

```bash
# Site root is https://cratestack.example.com, server route prefix is /api/rustup
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
```

The actual requests composed are `https://cratestack.example.com/api/rustup/dist/channel-rust-stable.toml` and `https://cratestack.example.com/api/rustup/update/dist/x86_64-unknown-linux-gnu/rustup-init`, corresponding one-to-one with the two routes.

## Bootstrap Phase: rustup-init

The official install script `https://sh.rustup.rs` uses only one variable to decide where `rustup-init` is downloaded from: `RUSTUP_UPDATE_ROOT` (the script defaults it to `https://static.rust-lang.org/rustup`); the script then fetches `{RUSTUP_UPDATE_ROOT}/dist/{triple}/rustup-init[.exe]`; when `RUSTUP_VERSION` is set it instead fetches `{RUSTUP_UPDATE_ROOT}/archive/{version}/{triple}/rustup-init[.exe]`. **The script itself does not read `RUSTUP_DIST_SERVER`**, so setting only `RUSTUP_DIST_SERVER` cannot make bootstrap go through the intranet. Complete intranet bootstrap command (the script still must be obtained from the official site or distributed offline beforehand):

```bash
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

`rustup-init` itself and its `.sha256` sidecar are pre-cached to disk by the sync task's update-root pre-cache (`includeRustup = true`, see "update-root pre-cache" in [../protocols/api.md](../protocols/api.md)), so the first intranet installation does not need origin access. **The pre-cache covers only `rustup-init` and `release-stable.toml`, not toolchain packages**; toolchain packages are fetched from origin on demand via the dist channel or hit the cache on the first `rustup toolchain install`.

## Toolchain Installation Phase: dist Channel

Once `rustup-init` is running, all manifest and package downloads use `RUSTUP_DIST_SERVER`:

1. `GET {RUSTUP_DIST_SERVER}/dist/channel-rust-stable.toml` (same for beta/nightly) fetches the rolling channel manifest, or `GET {RUSTUP_DIST_SERVER}/dist/{yyyy-mm-dd}/channel-rust-{channel}.toml` fetches the dated manifest.
2. The `url` / `xz_url` / `zst_url` entries in the manifest have been rewritten by the server to addresses starting with `[proxy.rustup] client_dist_server` (falling back to `server.public_base_url` + `/api/rustup` by default); the client downloads packages from the rewritten addresses and checks the `*_hash` and `*_size` on the same line.
3. The checksum file `channel-rust-stable.toml.sha256` has the same origin as the manifest, with content being one line of `<sha256>  <file_name>` separated by two spaces, consistent with the official format.

`RUSTUP_DIST_SERVER` and `[proxy.rustup] client_dist_server` are two configurations pointing in opposite directions: the former is the address the **client** uses to fetch manifests, and the latter is the prefix the **server** rewrites package addresses in manifests to. It is simplest when both point to the same site; if `client_dist_server` differs from the address the client actually uses, the client downloads packages from the address written in the manifest rather than from `RUSTUP_DIST_SERVER`.

## Viewing the Ready-made Configuration in the Admin UI

The Web admin UI's "Rustup → Client Integration" page (route `/rustup/client`, access level read-only) computes and displays the two environment variables directly—no manual URL assembly needed: the page calls `GET /api/rustup/catalog/client-config` to get `distServer`, `updateRoot`, and `manifestDistServer`; the address inference order matches the server when rewriting manifests: `[proxy.rustup] client_dist_server` → `[server] public_base_url` → current request headers (`X-Forwarded-Proto` / `X-Forwarded-Host` / `Host`) → `http://127.0.0.1:{port}`; the `configured` field in the response indicates whether the first two items are explicitly configured; when `false`, the page displays the inferred value with the hint "由当前访问地址推断，反代变更后需重新确认" (inferred from the current access address; re-confirm after the reverse proxy changes). The page also provides POSIX shell, PowerShell, and "install + switch toolchain" examples, each with a copy button.

## Coordination with Intranet Deployment Mode

`[deployment] mode` determines whether the server allows origin fetching; the client-side environment variables stay unchanged:

| Deployment mode | Client behavior | Prerequisite |
| --- | --- | --- |
| `internet` / `mixed` | On cache miss the server fetches from origin, transparently to the client | Server can reach upstream |
| `intranet` (or `offline_lock = true`) | Only local cache hits; a miss returns an error directly | Have synced the corresponding snapshot and promoted the channel pointer, or imported an offline package |

In intranet mode, `dist/channel-rust-{stable,beta,nightly}.toml` and the same-named `.sha256` must have a promoted channel pointer (`POST /api/rustup/channels/{snapshotId}/promote`), otherwise a numeric code `40402` is returned (HTTP 404, default message "内网 rustup channel 指针未配置"). When not promoted and not cached, the error message suggests syncing the snapshot and promoting the pointer first.

## Integration Verification

Run in order; go back to the corresponding section if any step does not match:

```bash
# 1. Manifest reachable and HTTP 200
curl -sS -o /dev/null -w '%{http_code}\n' "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml"
# 2. Checksum file is 64 hex chars + two spaces + file name, not the manifest body
curl -sS "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml.sha256"
# 3. Package addresses in the manifest point to this service (not static.rust-lang.org)
curl -sS "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml" | grep -m3 -E '^(url|xz_url|zst_url)'
# 4. Bootstrap file reachable (replace triple with the client platform); 5. Actual client installation (intranet mode requires snapshot sync and channel promotion first)
curl -sS -o /dev/null -w '%{http_code}\n' "$RUSTUP_UPDATE_ROOT/dist/x86_64-unknown-linux-gnu/rustup-init"
rustup toolchain install stable
```

If step 2 outputs TOML body, a promoted channel was hit but the checksum-file branch was not taken—this is a server defect, not a client configuration issue. If step 3 still shows `https://static.rust-lang.org/...`, neither `client_dist_server` nor `server.public_base_url` is configured, and the server fell back to `http://localhost:{server.port}/api/rustup`.

## Common Fault Reference

| Symptom | Root cause | Remedy |
| --- | --- | --- |
| `rustup-init` download 404, but `RUSTUP_DIST_SERVER` is configured | Only `RUSTUP_DIST_SERVER` was set; the bootstrap phase uses `RUSTUP_UPDATE_ROOT` | Export `RUSTUP_UPDATE_ROOT` as well |
| Bootstrap succeeds but `rustup toolchain install` still connects to the official site | `RUSTUP_DIST_SERVER` was not exported to the `rustup` process (written only into a single temporary shell command) | Write it into `/etc/environment`, `~/.profile`, or CI environment variables |
| Manifest fetch works but package downloads 404 | The addresses in the manifest were rewritten to a prefix the client cannot reach | Configure `[proxy.rustup] client_dist_server` or `server.public_base_url` |
| Intranet mode returns `40402` with message "内网 rustup channel 指针未配置" | The snapshot was synced but the channel pointer was not promoted | `POST /api/rustup/channels/{snapshotId}/promote` |
| Intranet mode returns `40402` (message contains "内网 rustup channel … 未提升且没有缓存") | The file was never cached and intranet mode forbids origin fetching | Re-run the sync task, promote the channel pointer, or import an offline package |
