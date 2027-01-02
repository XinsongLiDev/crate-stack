# HTTP Protocol Conventions

## What this document answers

Common conventions for all external HTTP endpoints: response wrapper, pagination, error model, request correlation, upload/download, and Cargo compatibility.

## Unified response

Regular JSON endpoints return:

~~~json
{
  "code": "OK",
  "message": "操作成功",
  "requestId": "9f1c2a5e-...",
  "timestamp": "2026-11-28T12:00:00Z",
  "data": {}
}
~~~

| Field | Type | Description |
| --- | --- | --- |
| `code` | string | Success is always `OK`; failure uses a 5-digit numeric error code from [errors.md](errors.md), transmitted as a string |
| `message` | string | Success is always `操作成功`; failure is a readable description, not guaranteed to be stable |
| `requestId` | string | Request correlation ID, matching the response header `X-Request-Id` |
| `timestamp` | RFC 3339 | Server generation time, UTC |
| `data` | any | Business payload; omitted on failure (null fields are not serialized) |

Failure responses use the same structure; the HTTP status is the error code's default status. Cargo protocol errors and download `416` are exceptions (see below); all other failures return the unified JSON error body.

## Pagination

~~~json
{
  "items": [],
  "page": 1,
  "size": 20,
  "total": 0,
  "hasNext": false
}
~~~

- The pagination object is placed in `data` of the unified response; `page` starts at **1**, and `size` defaults to 20.
- `hasNext` is computed as `size > 0 && page * size < total`; clients must not infer it themselves.

## Request correlation ID

- If an inbound request carries `X-Request-Id` whose trimmed length is 1–128 bytes and contains only ASCII letters, digits, `-`, `_`, and `.`, it is reused; if blank, too long, or containing other characters, the server generates a new UUID v4.
- The ID is injected into the response body `requestId` and the response header `X-Request-Id`, and written into the `tracing` span for log correlation; it is present in all unified JSON responses, including authentication failures, rate limiting, and parse failures.
- Requests rejected by `Json` / `Query` / `Path` extractors are converted to the project error model: admin endpoints return a unified `ApiResult` (error code `40008`, preserving the original 4xx status such as 400/413/415/422, with `requestId` matching the header); Cargo protocol endpoints return native `{"errors":[{"detail":"..."}]}` and preserve the original status; Axum's plain-text 400/415/422 responses are no longer exposed directly.
- Middleware order: requestId → access log → CORS → authentication → routing.
- Access logs are emitted on demand: 4xx/5xx failures and successful write requests (non-`GET`/`HEAD`/`OPTIONS`) each emit one log line; successful read-only requests are logged only when latency reaches 3000 milliseconds, so successful static assets, session checks, and polling `GET` requests no longer flood the log. Log fields include `method`, `uri`, `status`, `latency_ms`, and `request_id`.
- CORS is disabled by default; when browser cross-origin access is needed, configure an explicit origin allowlist in `[server.cors].allowed_origins` (see [config.md](config.md)); wildcards and permissive configurations are forbidden.

## File downloads

- Return a binary stream directly, without the unified JSON wrapper; set `Content-Length`, `ETag` (content SHA-256), and `Last-Modified`.
- Large files must support single-range `Range` requests, returning `206` and `Content-Range`; when the syntax is valid but the range lies entirely beyond the file size, return `416` with `Content-Range: bytes */<size>`. Units other than `bytes`, invalid syntax, or multiple ranges in one request cause `Range` to be ignored per RFC 9110 and the full content returned with `200`.
- Support `If-None-Match` / `If-Modified-Since` conditional caching; return `304` on a match.
- Download failures (such as a missing file) still return the unified JSON error body; `416` has an empty body and carries `Content-Range: bytes */<size>`, `Accept-Ranges: bytes`, `ETag`, and `Last-Modified`, so clients do not mistake a JSON error body for a server failure.

## File uploads

- Single-file uploads use `multipart/form-data`.
- Large files use chunk sessions: `POST /api/chunk-uploads` creates a session → upload each chunk with `POST /api/chunk-uploads/{uploadId}/chunks/{chunkIndex}` → `POST /api/chunk-uploads/{uploadId}/complete` merges them.
- Chunks are idempotent by `chunkIndex`; re-uploading the same chunk overwrites it instead of returning an error.
- Uploads must never read the entire file into memory; they must stream to disk.

## Cargo client compatibility

Endpoints under `/api/cargo/{registry}/...` must satisfy the Cargo client protocol:

- Index and download successes return the raw content Cargo expects, **without** the unified JSON wrapper.
- Errors return `{"errors":[{"detail":"..."}]}`: `detail` contains the stable numeric code (such as `40302`), with no `code` / `requestId` / `timestamp` — Cargo does not parse those fields, and adding them breaks compatibility; correlate requests using the `X-Request-Id` response header.
- Authentication failures return `403` with `WWW-Authenticate: Cargo login_url="..."` (an invalid Cargo token and missing credentials are both `40302`, HTTP status 403).
- A Cargo token definitively judged invalid is recorded in an in-process negative cache keyed by its SHA-256 digest (TTL 10 seconds, at most 1024 entries): repeated requests with the same invalid token within the TTL return 403 without querying the database; database errors are not cached, a successful validation clears the entry; a revoked token still takes effect immediately on the next request.

## Conventions

- All time fields use RFC 3339 UTC; local timezone strings are forbidden. All IDs are strings; do not rely on auto-increment numeric IDs.
- Unknown fields are ignored during deserialization (new fields must not break older clients); null fields are not serialized.
