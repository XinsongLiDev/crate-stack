# ADR 0005: Startup Parameters and External Configuration Sources

What this document answers: Which startup parameters `cratestack-server` supports, how the command line and `CRATESTACK_CONFIG` specify the configuration file, and their precedence relative to the configuration file and environment variables.

- Status: Accepted
- Date: 2026-12-05

## Background

Previously `apps/cratestack-server/src/main.rs` called `cratestack_config::load_default()` directly and did not parse command-line arguments; changing the port with `--port 18080` was silently ignored and it still bound `server.port` (default 8080), so a port conflict only produced `Os { code: 98, kind: AddrInUse }`, with no way to see the actual listening address or the configuration source. The configuration path was fixed at `config/default.toml` relative to the working directory, so container and systemd deployments had to `cd` to the installation directory first, and mounting an external configuration could only replace the whole working directory.

## Decision

1. Argument parsing uses `clap` 4 in derive mode, defined in `apps/cratestack-server/src/cli.rs`; `clap` is already declared uniformly in `workspace.dependencies` and is used only by `apps/cratestack-server`. Hand-written parsing makes it hard to cover `--key=value`, value validation, help formatting, and exit codes correctly.
2. Supported parameters: `-c` / `--config <path>`, `--host <address>`, `--port <port>` (1–65535), `--mode <mode>` (`auto|intranet|internet|mixed`), `--print-config`, `--version` / `-V`, `--help` / `-h`.
3. Configuration file source precedence: `-c` / `--config` > environment variable `CRATESTACK_CONFIG` > default path `config/default.toml`; only one of the three is used, with no whole-file merging. When an externally specified path (the first two) does not exist, startup fails. The file itself is a **partial configuration**: it overrides only the keys that appear in it, and keys that do not appear keep their built-in defaults, so an external configuration need not copy the entire default configuration.
4. Value override precedence: command line > `CRATESTACK_` environment variables > configuration file > built-in defaults. In the implementation, `cratestack_config::load` (file + environment variables) first yields the configuration, then `ConfigOverrides::apply` overrides it, and finally `normalize` and `validate` run uniformly, so `--mode intranet` likewise triggers the intranet hard boundary. `CRATESTACK_CONFIG` only determines which file is read and does not participate in field overrides.
5. `--print-config` renders a TOML snapshot and exits: the password in `database.url`, and `admin.auth.password` and `admin.auth.session_secret`, are replaced with `***`, so the output can be pasted directly into a ticket.
6. Exit codes follow the clap convention: `--help` / `--version` output to stdout and exit with 0; unknown arguments, missing values, and invalid values exit with 2; configuration loading failures and port conflicts exit with 1, with text containing the configuration source and port override suggestions. All output goes through `std::io::stdout/stderr`, not `println!`.
7. `--worker-only` is still not implemented; passing it is rejected as an unknown argument and is not silently ignored.

## Rationale

- The port and configuration path are the most commonly overridden ad hoc, and making the command line and `CRATESTACK_CONFIG` effective avoids editing files or `cd`-ing to the installation directory each time.
- The configuration path is not a field of `Config`; a separate environment variable expresses "which file to read" without being confused with `CRATESTACK_` field environment variables. The common precedence "command line > environment variables > file" is retained; the parameter set covers only items that must be determined at startup, and the remaining configuration has `docs/protocols/config.md` as its single outlet.

## Consequences

- Adds the dependency `clap` 4 (declared in `workspace.dependencies`, used only by `apps/cratestack-server`); must synchronize the load order (4 levels), parameter table, and exit code table in `docs/protocols/config.md`, as well as `docs/operations/packaging.md`, `docs/operations/deployment.md`, and the header comment of `config/default.toml`.
- Adding a parameter requires updating the above documentation and the unit tests of `cli.rs` together; once released, parameter names are treated as a stable interface.
- Multi-instance deployments can be distinguished by different ports, `--config`, or `CRATESTACK_CONFIG`; splitting out `--worker-only` remains a separate TODO.
