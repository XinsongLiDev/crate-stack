# 0015 Separate Error Codes for Admin Insufficient Permission and Unknown Routes

What this document answers: Why `40303` and `40403` are added, which scenarios each covers, and how the boundaries of the old error codes are adjusted.

- Status: Accepted | Date: 2026-12-31

## Background

Admin permission check failures previously reused `40301` (`CargoOwnerForbidden`, default message "当前用户无权修改 Cargo owner"), and unknown API routes previously reused `40402` (`ArtifactFileNotFound`, default message "制品文件不存在"); the default messages of both did not match the actual scenarios, and clients could not distinguish Cargo protocol errors from admin framework errors by stable error code alone.

## Decision

- Add `ErrorCode::AdminForbidden` (`40303`, HTTP 403, default message "当前账号权限不足"), used when the admin access level is insufficient or a required permission set is missing; `40301` is retained solely for denied Cargo owner modification.
- Add `ErrorCode::RouteNotFound` (`40403`, HTTP 404, default message "请求的接口不存在"), used for unified route misses and the fallback 404 for Cargo optional prefixes; missing business objects, files, or snapshots continue to use their respective existing error codes (such as `40402`).
- The total error code count increases from 37 to 39, with sequence numbers continuing within the corresponding HTTP status, without changing the semantics of existing error codes.

## Impact

- The admin insufficient-permission response changes from `40301` to `40303`; the Web side only displays based on HTTP 403 and `message`, with no hardcoded `40301`.
- Clients that used `40301` to identify admin authentication failures must switch to `40303`; those that used `40402` to identify unknown API routes must switch to `40403`; OpenAPI, the error code catalog, and permission documentation are updated in sync.
