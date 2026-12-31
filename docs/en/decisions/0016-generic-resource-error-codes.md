# 0016 Generic Operation-Not-Allowed and Resource Error Codes

What this document answers: Why `40009`, `40404`, `40908`, and `40909` are added, which cross-module scenarios each covers, and how the boundaries of the old error codes are adjusted.

- Status: Accepted | Date: 2026-12-31

## Background

Non-artifact resources such as admin users and roles, Webhook subscriptions, tasks, local repositories, proxy repositories, and bindings previously borrowed artifact error codes: missing resources reused `40402` (`ArtifactFileNotFound`, default message "制品文件不存在"), duplicate resources reused `40901` (`ArtifactDuplicate`, default message "制品已存在"), unmodifiable or protected operations reused `40002` (`DefaultProxyBindingDeleteDenied`, whose default message only describes default proxy bindings), and reference conflicts reused `40901`. Clients could not distinguish resource categories by stable error code, and default messages did not match actual scenarios.

## Decision

- Add `ErrorCode::OperationNotAllowed` (`40009`, HTTP 400, default message "当前操作不被允许"), used for protected operations such as modifying/deleting built-in roles, trimming superuser permissions, operations forbidden by deployment mode, deleting the default proxy repository, deleting the default local repository, and changing repository type/code.
- Add `ErrorCode::ResourceNotFound` (`40404`, HTTP 404, default message "资源不存在"), used when non-artifact resources such as admin users/roles, tasks, Webhook subscriptions, local repositories, proxy repositories, and proxy bindings do not exist; artifact files still use `40402`, and unknown routes still use `40403`.
- Add `ErrorCode::ResourceDuplicate` (`40908`, HTTP 409, default message "资源已存在"), used for uniqueness conflicts of non-artifact resources such as admin usernames, role codes, repository codes, proxy repository codes, proxy bindings, and Webhook configurations; duplicate artifacts still use `40901`.
- Add `ErrorCode::ResourceInUse` (`40909`, HTTP 409, default message "资源仍被其他配置引用"), used for reference conflicts such as deleting a role still referenced by users or changing a proxy repository protocol that breaks existing bindings.
- Duplicate list entries (duplicate proxy members in a repository) use `40008` (`ValidationFailed`); request field errors such as protocol mismatch and invalid role code also use `40008`.
- Default proxy binding deletion protection (`proxy/service/binding.rs`) still uses `40002`; `40001`, `40003`, and `40905` continue to be used for artifact and file path semantics. Admin and platform configuration validation uniformly uses `40008`; existing path/filename validation in the Cargo/rustup domains and `cratestack-infra` temporarily retains `40003`.
- The total error code count increases from 39 to 43, with sequence numbers continuing within the corresponding HTTP status, without changing the semantics of existing error codes.

## Impact

- Admin resource-not-found responses change from `40402` to `40404`; duplicate resources change from `40901` to `40908`; protected operations change from `40002` to `40009`; role-in-use and proxy repository protocol change conflicts change from `40901`/`40905` to `40909`; invalid role codes, platform configuration validation, and proxy protocol mismatches change from `40003` to `40008`.
- Clients that used `40402` to identify any missing business resource must distinguish artifact files (`40402`) from generic resources (`40404`); the admin Web side displays by `message` with no hardcoding needed; OpenAPI, the error code catalog, and admin tests are updated in sync.
