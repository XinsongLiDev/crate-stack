# Error Code Catalog

What this document answers: the complete catalog of stable numeric error codes, HTTP statuses, and default messages.

Error codes are stable protocol values shared by the API, the Web admin UI, and the CLI: `code` in a failure response is a 5-digit number (first 3 digits = HTTP status, last 2 = semantic sequence within that status), and a success response is always `OK`. Numeric codes, default HTTP statuses, and default messages are governed by the `error_codes!` table in `crates/cratestack-common/src/error/code.rs`; changes must update this document and be recorded in `docs/decisions/`.

| Numeric code | HTTP | Default message |
| --- | --- | --- |
| 40001 | BAD REQUEST | Cannot delete the last owner of a crate |
| 40002 | BAD REQUEST | The default proxy binding is maintained automatically by the system and cannot be deleted; disable it instead |
| 40003 | BAD REQUEST | Invalid Cargo export artifact file name |
| 40004 | BAD REQUEST | The ZIP is missing an entry declared in the manifest |
| 40005 | BAD REQUEST | A Cargo endpoint must specify a download root address; templates {crate} or {version} cannot be saved |
| 40006 | BAD REQUEST | The number of Cargo export registries exceeds the limit |
| 40007 | BAD REQUEST | The rustup v2 bundle feature is not supported |
| 40008 | BAD REQUEST | Request parameter validation failed |
| 40009 | BAD REQUEST | The current operation is not allowed |
| 40101 | UNAUTHORIZED | Admin credentials are missing or invalid |
| 40301 | FORBIDDEN | The current user is not allowed to modify Cargo owners |
| 40302 | FORBIDDEN | The Cargo token is invalid or the user is disabled |
| 40303 | FORBIDDEN | The current account has insufficient permissions |
| 40401 | NOT FOUND | The Cargo index path does not match the crate name |
| 40402 | NOT FOUND | The artifact file does not exist |
| 40403 | NOT FOUND | The requested endpoint does not exist |
| 40404 | NOT FOUND | The resource does not exist |
| 40501 | METHOD NOT ALLOWED | The request method is not supported |
| 40801 | REQUEST TIMEOUT | Request processing timed out |
| 40901 | CONFLICT | The artifact already exists |
| 40902 | CONFLICT | A heavy export task is already running; please retry later |
| 40903 | CONFLICT | Insufficient export directory capacity or disk space |
| 40904 | CONFLICT | Insufficient free disk space at the import target |
| 40905 | CONFLICT | The Cargo export source file is corrupted |
| 40906 | CONFLICT | The Cargo export source file is missing |
| 40907 | CONFLICT | rustup binary downloads must create a background task via /api/rustup/sync-tasks |
| 40908 | CONFLICT | The resource already exists |
| 40909 | CONFLICT | The resource is still referenced by other configurations |
| 41601 | REQUESTED RANGE NOT SATISFIABLE | The requested file Range cannot be satisfied |
| 42201 | UNPROCESSABLE ENTITY | The crate license is not allowed |
| 42202 | UNPROCESSABLE ENTITY | Invalid crate metadata discovered by the local scan |
| 42901 | TOO MANY REQUESTS | The Cargo publish concurrency limit has been reached; please retry later |
| 42902 | TOO MANY REQUESTS | Too many failed login attempts; please try again later |
| 50001 | INTERNAL SERVER ERROR | Unexpected server error |
| 50002 | INTERNAL SERVER ERROR | Failed to serialize the Cargo export task JSON |
| 50003 | INTERNAL SERVER ERROR | The built-in rustup release catalog is missing |
| 50004 | INTERNAL SERVER ERROR | Archive target names are exhausted |
| 50005 | INTERNAL SERVER ERROR | Failed to download the Cargo export file |
| 50201 | BAD GATEWAY | Invalid proxy upstream configuration or response |
| 50202 | BAD GATEWAY | The proxy upstream text response exceeds the size limit |
| 50203 | BAD GATEWAY | The proxy upstream request failed |
| 50301 | SERVICE UNAVAILABLE | The job queue is unavailable; please retry later |
| 50302 | SERVICE UNAVAILABLE | The service is not ready |

## Constraints

- Numeric codes are 5 decimal digits: the first 3 digits equal the default HTTP status code, and the last 2 are the semantic sequence within that status; the default HTTP status is determined by this table; numeric codes and default HTTP statuses must not be reused once published.
- There are 43 canonical `ErrorCode` variants in total, one variant per numeric code; the Rust side keeps no legacy English aliases. `AppError::with_message` may retain a custom message; the default message is only a fallback, and clients should preferably display `message` from the response.
- `error_codes!` generates the `ErrorCode` enum, `ALL` (in the same order as the rows above), `as_code()`, `status()`, `default_message()`, and `from_code(code)` (returns the unique corresponding variant; unknown codes return `None`).
- `tests::catalog_matches_documentation` embeds this document via `include_str!` at compile time and checks the numeric code, HTTP status, and default message line by line; any mismatch between code and the table below fails the test directly.
