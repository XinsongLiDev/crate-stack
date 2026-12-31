# Documentation Index

[简体中文](../README.md)

This directory is the single source of truth for CrateStack. Code, configuration, API contracts, and operational constraints must stay consistent with it; when an inconsistency is found, fix the documentation first or update both together—changing only code is not allowed.

The Chinese documentation set under `docs/` contains 28 documents plus this English index (28 docs plus the English mirror); the English index itself is not counted among the 28. **Each fact is written in exactly one place**: content of the same kind is maintained in only one file, and other files link to it.

## Reading order

Architecture first, then protocols, then operations:

1. [architecture/overview.md](architecture/overview.md) —— System positioning, capability boundaries, runtime topology, deployment modes, crate layout, and dependency direction
2. [architecture/database.md](architecture/database.md) —— Dual database backends, connection parameters, migration execution, and dialect differences
3. [architecture/data-model.md](architecture/data-model.md) —— Column semantics of the 24 tables and 71 indexes
4. [architecture/storage.md](architecture/storage.md) —— Storage directory layout and file lifecycle
5. [development/rust-coding-standards.md](development/rust-coding-standards.md) —— Rust coding standards and checklist
6. [protocols/http.md](protocols/http.md) —— Unified responses, pagination, requestId, uploads/downloads, and Cargo-compatible format
7. [protocols/api.md](protocols/api.md) —— API implementation conventions for each business domain, and how OpenAPI / Swagger UI is maintained
8. [protocols/auth.md](protocols/auth.md) —— Admin login, roles, permission catalog, and "path → permission" allow rules
9. [protocols/errors.md](protocols/errors.md) —— 43 stable numeric error codes
10. [protocols/enums.md](protocols/enums.md) —— Stable int enum protocol
11. [protocols/config.md](protocols/config.md) —— Configuration items, load order, and constraints
12. [operations/deployment.md](operations/deployment.md) —— Deployment modes, startup checks, runtime metrics, and troubleshooting
13. [operations/reverse-proxy.md](operations/reverse-proxy.md) —— Must-change Nginx reverse proxy defaults, complete configuration, and link verification
14. [operations/packaging.md](operations/packaging.md) —— Builds and release packages for 6 target triples
15. [operations/rustup-client.md](operations/rustup-client.md) —— Client onboarding, the two channels, onboarding verification, and troubleshooting matrix

Architecture Decision Records (ADRs) are added only when "why this choice was made and what was given up" cannot be naturally carried by the documents above:

16. [decisions/0001-rust-architecture.md](decisions/0001-rust-architecture.md) —— Rust server architecture baseline
17. [decisions/0004-cargo-publish-admission.md](decisions/0004-cargo-publish-admission.md) —— Cargo publish concurrency admission, index cache invalidation, and LRU eviction
18. [decisions/0005-cli-overrides.md](decisions/0005-cli-overrides.md) —— Startup parameters and external configuration sources
19. [decisions/0007-numeric-error-codes.md](decisions/0007-numeric-error-codes.md) —— Numeric stability of error codes and semantic merging
20. [decisions/0008-task-openapi-and-test-scope.md](decisions/0008-task-openapi-and-test-scope.md) —— Task orchestration skeleton, OpenAPI components, and tradeoff boundaries of testing infrastructure
21. [decisions/0009-readiness-probe.md](decisions/0009-readiness-probe.md) —— Split of liveness and readiness probes, and the 50302 error code
22. [decisions/0010-admin-login-throttle-and-audit.md](decisions/0010-admin-login-throttle-and-audit.md) —— Admin login throttling, lockout, and structured audit
23. [decisions/0011-openapi-utoipa-route-migration.md](decisions/0011-openapi-utoipa-route-migration.md) —— Migration of OpenAPI route declarations to `utoipa::path` and typed response markers
24. [decisions/0012-rustup-snapshot-supplement-scope.md](decisions/0012-rustup-snapshot-supplement-scope.md) —— rustup snapshot supplementary fetch, cache backfill, and explicit scope model
25. [decisions/0013-rustup-version-platform-catalog.md](decisions/0013-rustup-version-platform-catalog.md) —— rustup versioned platform catalog, scope validation, and single platform selector
26. [decisions/0014-cratestack-branding.md](decisions/0014-cratestack-branding.md) —— CrateStack brand naming, technical identifier migration, and icons
27. [decisions/0015-admin-forbidden-and-route-not-found-codes.md](decisions/0015-admin-forbidden-and-route-not-found-codes.md) —— Separate error codes for admin insufficient permissions and unknown routes
28. [decisions/0016-generic-resource-error-codes.md](decisions/0016-generic-resource-error-codes.md) —— Generic operation-not-allowed and resource-class error codes

Documents outside this directory that are also part of the source of truth:

- [../../tools/README.en.md](../../tools/README.en.md) —— Download, verification, and multi-platform builds of cross toolchains
- [../../web/README.en.md](../../web/README.en.md) —— Web admin UI development, build, and API conventions; detailed collaboration guidelines in [../../web/AGENTS.md](../../web/AGENTS.md)

## Responsibility boundary of each document

| Document | Single source of truth | Do not write here |
| --- | --- | --- |
| `architecture/overview.md` | Crate layout, dependency direction, deployment mode switch matrix, domain module responsibilities | Endpoint lists, table schemas, configuration key defaults |
| `architecture/database.md` | Backend selection, connection parameters, migration execution, dialect difference table | Columns and indexes of concrete tables |
| `architecture/data-model.md` | Table list, column semantics, index list | Column type mappings (guaranteed by migration files and the dialect table) |
| `architecture/storage.md` | Directory tree, path rules, file lifecycle | Database metadata tables |
| `development/rust-coding-standards.md` | Unified standards for Rust naming, types, error handling, concurrency, async, dependencies, security, and testing | Crate responsibilities, protocol fields, deployment commands |
| `protocols/http.md` | Response envelope, pagination, error model, upload/download conventions | Business rules of concrete endpoints |
| `protocols/api.md` | Per-domain implementation conventions, OpenAPI generation and maintenance | Full endpoint tables (governed by `#[utoipa::path]`) |
| `protocols/auth.md` | Permission catalog, built-in roles, path→permission mapping, token format | Account management page interactions |
| `protocols/errors.md` | Numeric error code table | Business context of error codes |
| `protocols/enums.md` | All `int code` enum values | Permission catalog (in auth.md) |
| `protocols/config.md` | Configuration keys, defaults, load order, validation rules | Deployment steps and operational procedures |
| `operations/deployment.md` | Deployment steps, startup checks, runtime metrics, troubleshooting | Configuration key defaults |
| `operations/reverse-proxy.md` | Reverse proxy configuration and link verification | Application-side routes |
| `operations/packaging.md` | Build targets, toolchains, artifact layout, CI matrix | Runtime configuration |
| `operations/rustup-client.md` | Client environment variables, correspondence of the two channels, onboarding verification, troubleshooting matrix | Server-side origin addresses and caching policies |

## Directory conventions

| Directory | Contents |
| --- | --- |
| `architecture/` | System structure, crate layout, storage, data model, and database backends |
| `development/` | Rust development standards |
| `protocols/` | External protocols: HTTP, API implementation conventions, authentication and permissions, error codes, enums, configuration |
| `operations/` | Deployment, build packaging, reverse proxy, and client onboarding |
| `decisions/` | Architecture Decision Records (ADRs), numbered `NNNN-short-title.md` |

## Writing conventions

- Chinese prose; proper nouns, code identifiers, paths, and configuration keys stay as written in the original.
- Every document must begin with a "What this document answers" section.
- When paths, configuration keys, error codes, or enum values are involved, **exact values** must be given; vague wording such as "roughly" or "several" is forbidden.
- Tables are preferred over long paragraphs; procedures use ordered lists.
- Do not hand-write what can be generated from code: endpoint lists are governed by `#[utoipa::path]`, table schemas by migration files, and error codes by `crates/cratestack-common/src/error/code.rs`. Documentation only writes the "why" and "how to use" that code cannot express.
- Before adding a document, first confirm whether it can be merged into an existing document; if a new file is truly needed, register it in this document and state its responsibility boundary.
- When modifying public protocols, directory structures, import/export formats, or compatibility decisions, synchronize the corresponding `protocols/` or `architecture/` documents; add an ADR only when the impact is large and tradeoffs need to be recorded.
- Commands in documentation must be directly copy-pasteable and consistent with the current repository structure.
- Real secrets, tokens, production addresses, and personal absolute paths must not be written.
