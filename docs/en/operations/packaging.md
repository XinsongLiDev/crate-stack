# Build and Packaging

## What this document answers

How to produce runnable single-file release packages for Linux and Windows, the artifact directory structure, build matrix, script entry points, and verification steps. For runtime constraints see [deployment.md](deployment.md); for configuration keys see [../protocols/config.md](../protocols/config.md).

## Supported Platforms

Release covers 6 target triples: Linux glibc and musl ABIs and the Windows GNU toolchain family, each covering x86_64 and aarch64.

| Platform | Target triple | Artifact | Minimum OS version |
| --- | --- | --- | --- |
| Linux x86_64 (glibc) | `x86_64-unknown-linux-gnu` | `cratestack-server` (ELF) | glibc 2.30 and later (Ubuntu 20.04, Debian 11, CentOS 9+) |
| Linux aarch64 (glibc) | `aarch64-unknown-linux-gnu` | `cratestack-server` (ELF) | glibc 2.30 and later |
| Linux x86_64 (musl) | `x86_64-unknown-linux-musl` | `cratestack-server` (ELF, static) | No glibc dependency, any Linux kernel 3.2+ |
| Linux aarch64 (musl) | `aarch64-unknown-linux-musl` | `cratestack-server` (ELF, static) | No glibc dependency |
| Windows 10 / 11 x64 | `x86_64-pc-windows-gnu` | `cratestack-server.exe` | Windows 10 1809 and later |
| Windows 11 ARM64 | `aarch64-pc-windows-gnullvm` | `cratestack-server.exe` | Windows 10 1809 and later (ARM64 devices) |

The glibc floor `2.30` was determined empirically (the highest symbol version in the GNU artifacts is `GLIBC_2.30`, not 2.28); when an older glibc is required, use a musl artifact or build in a container on a newer-glibc host. Windows 10 and Windows 11 share the same artifact; the two versions are not compiled separately. Rust's Windows target uses `_WIN32_WINNT` and the CRT version as its compatibility boundary, and Windows 10 1809 is the lowest version both can satisfy.

- x64 uses `x86_64-pc-windows-gnu` (MinGW-w64 toolchain). The import tables of the two Windows artifacts were verified to reference only `advapi32`, `bcrypt`, `bcryptprimitives`, `combase`, `kernel32`, `msvcrt`, `ntdll`, `shell32`, `userenv`, `ws2_32`, and `api-ms-win-core-synch-l1-2-0`, all of which are Windows system DLLs; the target machine needs no runtime libraries installed.
- **There is no `aarch64-pc-windows-gnu` target**: rustup's Windows ARM64 has only the two variants `aarch64-pc-windows-msvc` and `aarch64-pc-windows-gnullvm`. The repository chose `gnullvm` (LLVM/MinGW environment, no MSVC dependency); its toolchain is LLVM rather than GNU `gcc`, but the ABI and runtime library boundary is still the MinGW-w64 set.
- ARM64 artifacts must add `-C target-feature=+crt-static` to statically link the CRT and `libunwind`; otherwise llvm-mingw links against the dynamic `libunwind.dll`, which is not bundled with Windows, and the target machine will fail to start due to the missing DLL.

Unsupported: `i686` (32-bit x86) and macOS. Add a new target triple and a corresponding CI job when needed.

## Toolchain Requirements

- `rustc >= 1.94`: the `rust-version` of both SeaORM 2.0.4 and sqlx 0.9.1 is 1.94, which is the real floor; the repository's `rust-toolchain.toml` pins `1.99.0`, and release builds must use that version or higher.
- For manual cross builds, Linux to aarch64-glibc needs `aarch64-linux-gnu-gcc`; musl targets link with `rust-lld`, `zig cc`, or `musl-gcc` to compile C dependencies.
- For manual cross builds, Windows x64 needs MinGW-w64 (`x86_64-w64-mingw32-gcc` and `dlltool`); ARM64 needs llvm-mingw (`aarch64-w64-mingw32-clang`).
- When using `tools/build.py`, the cross toolchains and `rustup target` mentioned above are downloaded/installed automatically (`--no-bootstrap` disables this); the repository's own `tools/` can automatically download and unpack cross toolchains, so manual installation of 7z is no longer required: before extracting a .7z MinGW-w64, `tools/bootstrap.py` automatically downloads the 7-Zip needed by the current host (`tools/7zip-linux/7zz` on Linux, `tools/7zip/7zr.exe` on Windows), with a system `7z` only as fallback.
- Building `cratestack-server` requires no system SQLite or OpenSSL; TLS uses `rustls` and SQLite uses `sqlx`'s `sqlite-bundled` static embedding.
- Packaging depends only on the Python 3.9+ standard library, not on system `zip` / `tar` / `sha256sum` / `stat` / `sed` / PowerShell compression commands or `7z`; Linux and Windows hosts can generate release packages in the corresponding format for any target.

## Build Commands

```bash
# Linux glibc x86_64 (native build)
cargo build --release --locked -p cratestack-server --target x86_64-unknown-linux-gnu

# Linux aarch64 glibc (cross)
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release --locked -p cratestack-server --target aarch64-unknown-linux-gnu

# Linux musl (both architectures use rust-lld as linker, avoiding zig cc injecting a duplicate _start)
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release --locked -p cratestack-server --target x86_64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release --locked -p cratestack-server --target aarch64-unknown-linux-musl

# Windows x64 (on a Windows host or the CI windows-2022 runner)
cargo build --release --locked -p cratestack-server --target x86_64-pc-windows-gnu

# Windows ARM64 (CRT and unwinder must be linked statically)
CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --locked -p cratestack-server --target aarch64-pc-windows-gnullvm
```

The packaging core is the pure Python standard-library script `scripts/package.py`; `scripts/package.sh` (Linux / cross-platform entry point) and `scripts/package.ps1` (Windows / PowerShell entry point) are only thin wrappers that forward arguments. Linux and Windows hosts can package for any target: when the target triple contains `windows`, it produces `.zip` and `cratestack-server.exe`, otherwise `.tar.gz` and `cratestack-server` (packaging a Linux package on a Windows host forces the executable bit `0755`). The CI workflow `.github/workflows/release.yml` is already provided. Manual packaging:

```bash
# By default the binary is taken from target/<triple>/release/
scripts/package.sh x86_64-unknown-linux-gnu

# Pass the path explicitly when the cross-built artifact is in another directory
scripts/package.sh aarch64-unknown-linux-gnu target/aarch64-unknown-linux-gnu/release/cratestack-server

# Windows target packaging from Windows (PowerShell)
powershell -ExecutionPolicy Bypass -File scripts/package.ps1 x86_64-pc-windows-gnu
```

Script behavior: reads the workspace version from `Cargo.toml`; decides the `.exe` suffix and `zip` / `tar.gz` based on whether the target triple contains `windows`; verifies that the binary is newer than the sources and the configuration distributed with the package (to prevent a failed startup caused by "new config + old binary"; the source traversal skips runtime-generated `data/`, `logs/`, `target/`, `.git/`, `node_modules/` directories and the `tests/` directory, which is not included in the binary); generates the release directory and performs a secret self-check; finally recomputes `SHA256SUMS` for all archives under `dist/`. The `DIST_DIR` environment variable changes the output directory; the second argument or the `BINARY` environment variable overrides the binary path; when cross-built artifacts have distorted mtimes, use `SKIP_BINARY_FRESHNESS_CHECK=1` to explicitly skip the freshness check.

### Repository-Bundled Cross Toolchains (tools/)

`tools/bootstrap.py` downloads and unpacks zig / llvm-mingw / MinGW-w64 / 7-Zip into `tools/<dest>/` according to the URLs and sha256 in `tools/manifest.json` (cache and unpack directories are not committed); `tools/build.py` automatically calls `bootstrap.py` before building to fill in missing toolchains, runs `rustup target add` for each target (skipped if already installed), then sets compiler / linker / RUSTFLAGS per triple and calls `cargo build`, and finally calls `scripts/package.py` to package; `--no-bootstrap` disables automatic preparation. On a Windows host use `tools/build.ps1`, which detects Python and forwards to build.py. When started, `tools/bootstrap.py`, `tools/build.py`, and `scripts/package.py` switch stdout/stderr to UTF-8 (`errors="replace"`), avoiding `UnicodeEncodeError` from the default code page when Windows output is redirected to a file or CI log.

```bash
python3 tools/build.py --list                       # Show the 6-target matrix
python3 tools/bootstrap.py                          # Download the cross toolchains needed by the current host
python3 tools/build.py --target x86_64-unknown-linux-musl
python3 tools/build.py --all                        # Build and package all targets
```

Windows (PowerShell): `.\tools\build.ps1 -Target x86_64-pc-windows-gnu` or `.\tools\build.ps1 -All`.
Tool versions, sha256, host override rules, and full usage are in [../../../tools/README.en.md](../../../tools/README.en.md). CI (`.github/workflows/release.yml`) invokes `tools/build.py` for `aarch64-unknown-linux-musl` and `aarch64-pc-windows-gnullvm`, which automatically bootstrap `zig` / `llvm-mingw`; the other targets use each platform runner's native toolchains.

## Memory Allocator Strategy

All platforms uniformly use the **system default allocator**: glibc malloc on Linux glibc, musl malloc on Linux musl, and HeapAlloc on Windows. The optional jemalloc / mimalloc global allocator features and build variants have been removed, avoiding cross-build C toolchain dependencies, an inconsistent platform support matrix, and runtime tuning costs. Peak memory, fragmentation, and RSS reclaim are handled by application-side governance: streaming reads of request bodies, streaming proxy binary origin fetches to disk, streaming multipart imports to disk, bounded task channels, and the `[search].cache_max_entries = 512` cache limit; build and packaging commands no longer pass allocator features, and artifacts carry no allocator-variant suffix. At the OS level, `MALLOC_ARENA_MAX=2~4` (Linux glibc) can be set to mitigate multi-arena high-water marks; on Windows, observe the long-term curve of WorkingSetSize / PagefileUsage / PeakWorkingSetSize via `GET /api/system/memory`.

## Release Profile

`[profile.release]` in `Cargo.toml` is configured as:

| Key | Value | Rationale |
| --- | --- | --- |
| `opt-level` | `3` | Throughput first |
| `lto` | `"thin"` | Compromise between compile time and size; `fat` would push a single CI build past 20 minutes |
| `codegen-units` | `4` | Preserves cross-unit inlining with thin LTO |
| `strip` | `"symbols"` | Artifacts contain no debug symbols; produce a separate `debug` build when troubleshooting |

**`panic = "abort"` is deliberately not set**: `CatchPanicLayer` needs unwinding to catch request-level panics and return 500; `abort` would make a single request panic terminate the whole process. Process-level panics are still covered by monitoring restarts, which does not conflict with the process topology in [deployment.md](deployment.md).

## Artifact Layout

Output of `scripts/package.py` (same for `package.sh` / `package.ps1`):

```text
dist/
  cratestack-{version}-{target}/
    cratestack-server                     # Executable (cratestack-server.exe on Windows)
    config/default.toml            # Default configuration
    config/default.en.toml         # English annotated default configuration
    config/proxy-upstream-presets.example.toml
    config/proxy-upstream-presets.example.en.toml
    migrations/                    # PostgreSQL migrations
    migrations/sqlite/             # SQLite migrations
    docs/                          # Documentation snapshot
    README.md
    README.en.md
    LICENSE                        # MIT License
    VERSION                        # Version, target triple, and git sha
  cratestack-{version}-{target}.tar.gz   # Linux
  cratestack-{version}-{target}.zip      # Windows
  SHA256SUMS                       # sha256 of all archives under dist
```

Constraints:

- The artifact directory **does not contain** `data/`, `tmp/`, `exports/`, `config/local.toml`, `.env`, or any real token; the script has built-in checks and aborts on a hit.
- `VERSION` content is `<workspace version> <target triple> <git sha>`; paths in the archive are rooted at `cratestack-{version}-{target}/`, and it runs immediately after extraction; it writes no registry entries and installs no service.
- **The Web admin UI is already embedded in the executable**: frontend artifacts are converted into an `include_bytes!` resource table at compile time by `crates/cratestack-api/build.rs`; the artifact directory does not need and does not contain `web/dist`, and after extracting and starting, visiting `http://<host>:8080/` directly shows the admin UI (`/api` for the API, `/swagger-ui/` for Swagger UI).
- **The frontend must be built before building the binary**: `npm ci --prefix web && npm run build --prefix web`. When `web/dist` is missing, `build.rs` only prints a `cargo:warning` and generates an empty resource table; the artifact still compiles and runs, but has no admin UI (the root path returns a unified JSON 404). CI's `build-linux` / `build-windows` already insert these two steps before `cargo build`.
- Windows artifacts do not include `.pdb`; for symbols, separately run `cargo build --release --config profile.release.strip=none`.

## Running

```bash
# Linux
./cratestack-server

# Start with a different port and config file
./cratestack-server --port 18080 --config /etc/cratestack/config.toml

# Show version and effective configuration (secret fields are ***)
./cratestack-server --version
./cratestack-server --print-config

# Windows (PowerShell)
.\cratestack-server.exe
```

Startup arguments: the config file is selected by `-c` / `--config` > `CRATESTACK_CONFIG` > `config/default.toml`, then overlaid with `CRATESTACK_`-prefixed environment variables, and finally a small set of startup items is overridden on the command line (`--host`, `--port`, `--mode`, `--print-config`, `--version`, `--help`). An external config file only needs the keys to change; unwritten keys take built-in defaults; for the complete precedence and values see [../protocols/config.md](../protocols/config.md). `--worker-only` is **not implemented yet**; passing it makes startup fail with an unknown argument (exit code 2). For container or systemd deployments, specifying the external config via environment variables is recommended to avoid depending on the process working directory: `CRATESTACK_CONFIG=/etc/cratestack/config.toml ./cratestack-server`. First startup defaults to SQLite (`database.url = "sqlite://data/cratestack.db"`) and automatically creates the database file and parent directory; to switch to PostgreSQL, prepare the database and account first, and override the connection string with `CRATESTACK_DATABASE__URL` or `database.url`. The storage root `storage.root` defaults to `./data` (relative to the **process working directory**; when running as a service it is recommended to change it to an absolute path); at startup it is resolved to an absolute path and the five subdirectories `cargo/`, `rustup/`, `imports/`, `exports/`, and `tmp/` are **created automatically**; if creation fails a `WARN` (with `failed` and `hint`) is printed but startup continues, and local scanning's "Rebuild Metadata" and "Storage Reconcile" then return `40905`. If the port is occupied, startup fails immediately and suggests overriding with `--port` / `CRATESTACK_SERVER__PORT` / `--host` along with commands to find the occupying process (Linux `ss -ltnp`, Windows `netstat -ano`). Use `CRATESTACK_STORAGE__ROOT=/abs/path` to override the storage root per deployment.

## CI Build Matrix

The repository has two workflows with identical quality-gate commands:

| Workflow | Trigger | Jobs | Purpose |
| --- | --- | --- | --- |
| `.github/workflows/ci.yml` | `pull_request`, push to `main`, manual `workflow_dispatch` | `check`, `sqlite` | Quality gate for main-branch and pull requests (PostgreSQL and SQLite backends) |
| `.github/workflows/release.yml` | push `v*` tags, manual `workflow_dispatch` | `check`, `sqlite`, `build-linux`, `build-windows`, `publish` | Quality gate (both backends) + six-target release packages |

`ci.yml` uses `concurrency` on `main` to cancel stale runs of the same branch. `release.yml` jobs:

| Job | Runner | Targets covered | Notes |
| --- | --- | --- | --- |
| `check` | `ubuntu-24.04` + `postgres:17` service | — | Frontend typecheck / unit tests / build / bundle budget / style and i18n checks, formatting, clippy, full PostgreSQL tests |
| `sqlite` | `ubuntu-24.04` | — | Full SQLite tests (`CRATESTACK_TEST_BACKEND=sqlite`, each case uses an independent temporary database file) |
| `build-linux` | `ubuntu-24.04` | 4 Linux targets | Install `gcc-aarch64-linux-gnu` and `musl-tools`; `aarch64-unknown-linux-musl` uses `tools/build.py` to auto-download `zig` for C dependencies; `npm ci` + `npm run build` before `cargo build` |
| `build-windows` | `windows-2022` | `x86_64-pc-windows-gnu`, `aarch64-pc-windows-gnullvm` | Install Python 3.12 (needed by the packaging script); `x86_64-pc-windows-gnu` uses the runner's bundled MinGW-w64 and `aarch64-pc-windows-gnullvm` uses `tools/build.py` to auto-download `llvm-mingw`; `npm ci` + `npm run build` before `cargo build` |
| `publish` | `ubuntu-24.04` | — | Aggregate artifacts, recompute `SHA256SUMS`, publish the Release |

Verification job contents: 0. Frontend quality gate (`npm ci --prefix web`, `npm run typecheck --prefix web`, `npm run test --prefix web` (Vitest), `npm run build --prefix web`, `npm run check:bundle --prefix web` (entry `< 500 KiB`, any chunk `< 1000 KiB`, total entry static dependencies `< 1600 KiB` and gzip `< 500 KiB`), `npm run check:styles --prefix web`, `node scripts/check-i18n-keys.mjs`); 1. `cargo fmt --all --check`; 2. `cargo clippy --workspace --all-targets -- -D warnings`; 3. `cargo test --workspace`: the `check` job runs the PostgreSQL service container and the `sqlite` job runs full SQLite tests; both jobs set `CRATESTACK_TEST_REQUIRE_DB=1`, so tests must fail rather than skip when the database is unavailable or migrations fail.

## Local Cross Verification

The repository provides `tools/` to prepare cross toolchains automatically (see "Repository-Bundled Cross Toolchains" above); the table below explains the constraints behind these approaches, to help troubleshoot build issues or verify manually in an environment without `tools/`:

| Target | Key approach | Known limitations |
| --- | --- | --- |
| Linux gnu both architectures | `zig cc` as C compiler and linker, with adapters in `tools/.wrappers/` rewriting the target and link arguments | zig needs a writable cache directory (`ZIG_GLOBAL_CACHE_DIR`); the adapter drops `--fix-cortex-a53-843419` and `--no-fix-cortex-a53-843419` (zig's linker accepts neither), and must expand rustc's `@response-file` in order to filter |
| Linux musl both architectures | `zig cc` compiles C dependencies, **but the linker must be switched to `rust-lld`** | Linking with `zig cc` reports `duplicate symbol: _start` |
| `x86_64-pc-windows-gnu` | Must use real MinGW-w64 `gcc` + `dlltool`; when cross-building on Linux, use llvm-mingw and add `libgcc.a` / `libgcc_eh.a` stand-ins | `cargo zigbuild` **does not work** (the import lib generated by zig's `dlltool` does not match the MinGW layout, failing at link time with `unable to find dynamic system library "libpthread.a"`); linking directly with llvm-mingw reports `unable to find library -lgcc_eh` / `undefined symbol: _Unwind_Resume` |
| `aarch64-pc-windows-gnullvm` | llvm-mingw's `aarch64-w64-mingw32-clang`, with `-C target-feature=+crt-static`, and place the static `libunwind.a` first in the linker search path | Writing only `-lunwind` or `-l:libunwind.a` is ineffective and still links `libunwind.dll` |

All targets must explicitly specify the archiver (`AR_<target>` / `RANLIB_<target>`): for non-wasm/non-android targets, cc-rs does not search `PATH` for `llvm-ar` and only recognizes the bare names `ar` / `ranlib`; when missing it reports `error occurred in cc-rs: failed to find tool "ar": program not found`. `tools/build.py` uses `zig ar` / `zig ranlib` for Linux targets and each Windows toolchain's own prefixed archiver for Windows targets; `--target <triple>` completes the build and packaging for that target without manually assembling `CC_*` / `CARGO_TARGET_*_LINKER` / `RUSTFLAGS`. Official release artifacts always come from CI; local cross builds are only for smoke verification. GNU and MSVC Windows artifacts are ABI-compatible but **not interchangeable**; do not mix them within the same deployment.

## Verification Checklist

Verify each item before release:

1. The packaging script has passed the binary freshness check (or `SKIP_BINARY_FRESHNESS_CHECK=1` was explicitly set), and the executable in the release package matches the workspace version in `VERSION`; `cratestack-server --version` outputs `cratestack-server <workspace version>`.
2. First start in an empty directory: creates the database (SQLite) and migration table automatically, and `GET /api/health` returns 200.
3. `GET /api/openapi.json` returns a usable OpenAPI document, and Swagger UI opens.
4. Migration idempotence: start twice in a row; the second run logs `数据库迁移完成 applied=0`.
5. The artifact directory has no matches for `find . -name '*.pem' -o -name '*.key' -o -name 'local.toml'`.
6. For Linux artifacts, `file` agrees with the declaration: gnu is `dynamically linked`, musl is `statically linked`.
7. The highest `GLIBC_*` symbol version in Linux gnu artifacts does not exceed the declared 2.30.
8. Windows artifact import tables contain only system DLLs (see "Supported Platforms"), with no third-party runtime libraries such as `libunwind.dll`.
9. End-to-end publish chain: after `PUT /api/cargo/{registry}/api/v1/crates/new` succeeds, `GET /api/cargo/{registry}/api/v1/crates/{crate}/{version}/download` returns 200 with identical bytes.
10. Run items 1 through 5 above once each on Win10 and Win11 for the Windows artifact.
