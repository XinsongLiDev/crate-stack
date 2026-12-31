# ADR 0007: Numeric Stable Error Codes and Semantic Merging

What this document answers: The encoding rules for replacing 312 English uppercase error codes with 35 five-digit numeric codes, the rationale for semantic merging, and compatibility handling.

- Status: Accepted | Date: 2026-12-10

## Background

`docs/protocols/errors.md` previously had 312 English uppercase error codes covering Cargo, rustup, proxy, admin, and other domains: the number was excessive, and clients struggled to maintain a huge enum; `*_NOT_FOUND`, `*_INVALID`, `*_EXISTS`, and similar semantics overlapped; the error codes themselves carried no HTTP status information, so troubleshooting required looking back at the catalog. The user requested reducing the count, merging duplicate or similar types, switching to purely numeric codes, and keeping `AppError::with_message` custom descriptions.

## Decision

1. **Numeric encoding**: the `code` in failure responses is a 5-digit decimal number (first 3 digits = default HTTP status code, last 2 digits = semantic sequence within the same status), transmitted as a string in JSON; success responses remain fixed as `OK`; for example `40101` means 401 Unauthorized, and `40402` means 404 resource not found.
2. **Semantic merging**: the 312 old codes are merged into 35 numeric codes by "HTTP status + semantic category" (NOT_FOUND / CONFLICT / INVALID_OR_FORMAT / REQUIRED_OR_LIMIT / FORBIDDEN / UNAUTHORIZED / UPSTREAM_ERROR / SERIALIZATION, etc.); the default message takes the most generic one in the group, and details are preserved at call sites via `with_message`.
3. **Source convergence**: no compatibility layer is kept in the early project stage; `ErrorCode` retains only 35 canonical variants (one numeric code corresponds to one variant), and the original 312 English codes are deleted from Rust source and documentation; `as_code() -> u16` replaces the old `as_str()`; the one-time migration script was completed and deleted.
4. **Protocol documentation**: `docs/protocols/errors.md` is rewritten as a 35-row numeric table (numeric code | HTTP | default message); `docs/protocols/http.md` is synchronized to explain the code field type and the Cargo authentication code.
5. **Compatibility**: this is a breaking protocol change, and old clients must be updated according to `docs/protocols/errors.md`; the old English codes are not kept in responses, documentation, or Rust source; the `code` field in the Web console remains a string and is only displayed, so no type change is needed.

## Consequences

- Positive: error codes go from 312 → 35, the numeric codes carry HTTP status semantics, logs and troubleshooting are more intuitive, and overlapping semantics are no longer ambiguous (later ADR 0009/0010/0015/0016 extended the count to 43).
- Negative: old clients must be upgraded; a single numeric code cannot distinguish fine-grained semantics within a group, so the `message` field is required. The `catalog_matches_documentation` test changes from comparing English codes line by line to comparing numeric codes, HTTP statuses, and default messages, and verifies that the first three digits of the numeric code match the status.

References: `docs/protocols/errors.md`, `docs/protocols/http.md`, `crates/cratestack-common/src/error/code.rs`.
