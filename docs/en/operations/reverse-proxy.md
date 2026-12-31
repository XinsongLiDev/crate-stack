# Reverse Proxy Configuration

## What this document answers

Which defaults must be changed when `cratestack-server` runs behind Nginx (or similar OpenResty, Traefik, Apache), why the default configuration causes hard-to-diagnose failures in large uploads, chunked uploads, resumable downloads, and Cargo package pulls, and a ready-to-copy HTTPS reverse proxy configuration example. This document covers only the reverse proxy layer; for the process's own deployment mode, ports, and graceful shutdown see [deployment.md](deployment.md), and for the Web admin UI's development proxy see [../../../web/README.en.md](../../../web/README.en.md).

## Why the Defaults Must Be Changed

`cratestack-server`'s core function is moving large files: crate artifacts reach nearly 1 GiB, rustup multi-volume exports are split by the query parameter `maxVolumeSizeBytes`, Cargo multi-volume exports are split by `maxVolumeSizeBytes` in the export task request body, and the default chunk size for chunked upload is 64 MiB (`[chunk_upload] default_chunk_size`). Neither multi-volume export type has a configuration item—parameters are passed explicitly on every export—so the reverse proxy layer does not tune for a fixed size, but requires that request bodies are not truncated. Nginx defaults are designed for "ordinary web pages"; four defaults conflict with this chain:

| Nginx default | Consequence | Must change to |
| --- | --- | --- |
| `client_max_body_size 1m` | Any request over 1 MiB immediately returns `413 Request Entity Too Large`, with Nginx's HTML error page as the body rather than the unified error model | `0` (unlimited, with the server-side `server.request_body_limit_bytes` as the backstop) or a value consistent with the configuration |
| `proxy_request_buffering on` | Nginx first buffers the entire request body to disk and then forwards it to the backend all at once. The "store as you upload" benefit of chunked uploads is lost, and on weak networks the progress bar stays at 100% while the backend still does not respond | `off` |
| `proxy_read_timeout 60s` | A 64 MiB chunk takes about 54 seconds at 10 Mbps uplink; combined with slow start and retransmissions it easily exceeds 60 seconds, manifesting as `504 Gateway Time-out` mid-upload | No less than `[chunk_upload] request_timeout_ms` (default 300000); `600s` recommended |
| `proxy_buffering on` | When downloading large files Nginx buffers the response to `proxy_temp`, which both consumes disk and increases the time-to-first-byte of `Range` resume | `off` |

Two other common pitfalls: `proxy_http_version` defaults to 1.0 with `Connection: close`, so each chunk opens a new TCP connection—3 concurrent chunks mean 3 handshakes plus 3 TLS handshakes; always write `proxy_http_version 1.1` and clear the `Connection` header. A globally applied `gzip on` would re-compress `.crate` (already gzip-compressed), `.zip`, and `.tar.gz`, wasting CPU, turning `Content-Length` into chunked, and breaking `Range` semantics; use a `gzip_types` allowlist to exclude binaries.

## Mandatory Settings

| Setting | Value | Effect |
| --- | --- | --- |
| `client_max_body_size` | `0` | Do not truncate request bodies at the reverse proxy layer |
| `proxy_request_buffering` | `off` | Stream request body directly to the backend |
| `proxy_buffering` | `off` | Stream response directly to the client, preserving `Range` and low latency |
| `proxy_http_version` | `1.1` | Reuse connections, supporting chunk concurrency |
| `proxy_set_header Connection` | `""` | Clear the close marker to keep long-lived connections |
| `proxy_read_timeout` | `600s` | Cover slow uploads of a single chunk |
| `proxy_send_timeout` | `600s` | Cover slow client downloads |
| `proxy_connect_timeout` | `10s` | Fail fast when the backend is unreachable |
| `proxy_set_header X-Forwarded-For` | `$proxy_add_x_forwarded_for` | Preserve the real client IP |
| `proxy_set_header X-Forwarded-Proto` | `$scheme` | Let the server use the real scheme when composing `public_base_url` |

`X-Request-Id` **must not** be generated at the reverse proxy layer. Server middleware injects this header uniformly; if the reverse proxy overwrites it, the trace ID passed in by the frontend is lost; to only pass it through, write `proxy_set_header X-Request-Id $http_x_request_id;`.

Key value rationale: `client_max_body_size` is `0` rather than some large number because the real limit is controlled by `[server] request_body_limit_bytes` (default `8589934592`, i.e. 8 GiB), which returns `413` in the unified error model when exceeded—better for frontend display than Nginx's HTML error page; if compliance requires limiting at the reverse proxy layer too, use the same value as `request_body_limit_bytes`. `proxy_read_timeout` is `600s` rather than just `300s`: `[chunk_upload] request_timeout_ms` defaults to 300000 milliseconds and is the **server-side processing** budget, whereas the reverse proxy clock starts when request headers are received and includes network transfer time, so headroom is required. The cost of `proxy_request_buffering off` is that the backend must withstand slow-connection read timeouts itself, which is consistent with the design of `[chunk_upload] request_timeout_ms`; enabling buffering instead results in stacked dual timeouts—"Nginx has finished receiving while the backend is still waiting".

## Complete Configuration Example

Minimal working HTTPS reverse proxy configuration; replace `cratestack.example.com` with the real domain. The Web admin UI build output is embedded into the `cratestack-server` binary at compile time (see [Packaging and Release](packaging.md)), and the backend itself serves `/`, `/assets/**`, and the single-page application fallback, so the reverse proxy only needs to forward **all** requests to the backend; there is no need for `root` to point at `web/dist` or for `try_files` in Nginx.

```nginx
upstream cratestack_backend { server 127.0.0.1:8080; keepalive 32; }
# Web and API must be same-origin, otherwise cross-origin will be triggered.
server {
    listen 443 ssl;
    http2 on;
    server_name cratestack.example.com;
    ssl_certificate     /etc/nginx/certs/cratestack.crt;
    ssl_certificate_key /etc/nginx/certs/cratestack.key;
    client_max_body_size 0;          # Large uploads are not truncated at the reverse proxy layer
    gzip on;                         # Do not compress binary artifacts; preserve Content-Length and Range semantics
    gzip_types text/plain text/css application/javascript application/json application/xml image/svg+xml;
    gzip_min_length 1024;

    # Web admin UI, Swagger UI, all APIs, and Cargo protocol paths (/api/cargo/{registryCode}/**) all go to the backend
    location / {
        proxy_pass http://cratestack_backend;
        proxy_http_version 1.1;
        proxy_set_header Connection "";
        proxy_set_header Host              $host;
        proxy_set_header X-Real-IP         $remote_addr;
        proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_request_buffering off;
        proxy_buffering         off;
        proxy_connect_timeout   10s;
        proxy_send_timeout      600s;
        proxy_read_timeout      600s;
    }
}
server { listen 80; server_name cratestack.example.com; return 301 https://$host$request_uri; }
```

To expose the Cargo registry on a separate domain (e.g. `crates.example.com`), add another `location /` forwarding requests to `http://cratestack_backend/api/cargo/` with the same configuration; the four key switches must be repeated, since `location` blocks do not inherit from each other.

### Backend-hosted Static Assets Only (Recommended)

In embedded mode the frontend and API are naturally same-origin: `VITE_APP_BASE_API` in `web/.env.production` is `/api`, and browser requests to `https://cratestack.example.com/api/...` are answered directly by the backend, with no prefix rewriting and no need for Nginx to host `web/dist`; simply keep `[server] embed_web` at its default `true`. To host the frontend with an existing static asset service (e.g. via a CDN), set `[server] embed_web` to `false` (environment variable `CRATESTACK_SERVER__EMBED_WEB=false`); then the backend provides only `/api` and `/swagger-ui`, and the root path returns the unified JSON 404; the frontend is instead served by the static server with `try_files $uri $uri/ /index.html` fallback, but `/api/` and `/swagger-ui` must be reverse-proxied to the backend, otherwise the API receives `index.html` and manifests as "all APIs return HTML". `location /swagger-ui` must be accessed with a trailing slash (`/swagger-ui/`): the Swagger UI landing page references resources such as `swagger-ui.css` and `swagger-ui-bundle.js` by relative path; removing the trailing slash makes those resources resolve to the site root and 404. The Web admin UI's "System → API Docs" page already embeds the URL with the trailing slash, so no extra handling is needed.

### rustup Client

`/api/rustup/dist/**` and `/api/rustup/update/**` are already covered by `location /`, so the reverse proxy layer needs no extra `location`. On the client side, just point the two environment variables at this site; for their values and composition rules see [rustup-client.md](rustup-client.md):

```bash
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
```

These two prefixes must match the download prefix derived from `[proxy.rustup] client_dist_server` or `server.public_base_url`; if the reverse proxy rewrites the `/api` prefix (e.g. mounts under a subpath), the package URLs rewritten into the manifest will not match what the client can actually reach, in which case explicitly specify the external prefix with `client_dist_server`.

## Upload and Download Chain Verification

After configuring, verify in order; go back to the table above if any step does not match:

```bash
# 1. The reverse proxy layer no longer truncates: it should return the server response, not Nginx's 413
curl -sS -o /dev/null -w '%{http_code}\n' -X POST -H 'Content-Type: application/octet-stream' --data-binary @/dev/null 'https://cratestack.example.com/api/chunk-uploads'
# 2. Range works: it should return 206 with Content-Range
curl -sS -D- -o /dev/null -H 'Range: bytes=0-1023' 'https://cratestack.example.com/api/openapi.json'
# 3. Docs reachable: confirm the reverse proxy does not block subpaths
curl -sS 'https://cratestack.example.com/api/openapi.json' | head -c 200
```

If step 2 returns `200` without `Content-Range`, `proxy_buffering on` or `gzip` is swallowing `Range`.

## Common Fault Reference

| Symptom | Root cause | Remedy |
| --- | --- | --- |
| Upload fails immediately above 1 MiB, response is HTML | `client_max_body_size` is still the default `1m` | Set to `0` |
| Chunked upload progress completes but the server stays pending | `proxy_request_buffering on`, the backend has not actually received the data yet | Set `off` |
| Single chunk upload has `504` mid-way | `proxy_read_timeout` is less than the single-chunk transfer time | Raise to `600s` |
| Resumable download cannot get `206` | `gzip` compressed the binary or `proxy_buffering on` | Use a `gzip_types` allowlist plus `proxy_buffering off` |
| Concurrent chunks are overall slow | `proxy_http_version` defaults to 1.0, new connection per chunk | Write `1.1` and `Connection ""` |
| Server logs show the same `request_id` for everything | The reverse proxy overwrites `X-Request-Id` | Remove generation on the proxy side and only pass through `$http_x_request_id` |
| Frontend refresh gives 404 | `[server] embed_web` was disabled and the static server lacks the `/index.html` fallback | Keep `embed_web = true`, or add `$uri $uri/ /index.html` |
| Home page works but all APIs return HTML | The static server applies the SPA fallback to `/api/` too | Reverse-proxy `/api/` and `/swagger-ui` to the backend |
