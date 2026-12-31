# ADR 0005：启动参数与外部配置来源

本文档回答什么：`cratestack-server` 支持哪些启动参数、命令行与 `CRATESTACK_CONFIG` 如何指定配置文件，以及它们与配置文件、环境变量的优先级关系。

- 状态：已接受
- 日期：2026-12-05

## 背景

早期 `apps/cratestack-server/src/main.rs` 直接调用 `cratestack_config::load_default()`，不解析命令行参数；用 `--port 18080` 换端口会被静默忽略，仍绑定 `server.port`（默认 8080），端口占用时只得到 `Os { code: 98, kind: AddrInUse }`，看不出实际监听地址与配置来源。配置路径固定为相对工作目录的 `config/default.toml`，容器与 systemd 部署必须先 `cd` 到安装目录，挂载外部配置只能覆盖整个工作目录。

## 决策

1. 参数解析使用 `clap` 4 的 derive 模式，定义在 `apps/cratestack-server/src/cli.rs`；`clap` 已在 `workspace.dependencies` 统一声明，仅 `apps/cratestack-server` 使用。手写解析难以覆盖 `--key=value`、取值校验、帮助排版与退出码等细节。
2. 支持的参数：`-c` / `--config <路径>`、`--host <地址>`、`--port <端口>`（1–65535）、`--mode <模式>`（`auto|intranet|internet|mixed`）、`--print-config`、`--version` / `-V`、`--help` / `-h`。
3. 配置文件来源优先级：`-c` / `--config` > 环境变量 `CRATESTACK_CONFIG` > 默认路径 `config/default.toml`；三者只取一份，不做整文件合并。外部显式指定（前两者）的路径不存在时启动失败。文件本身是**部分配置**：只覆盖其中出现的键，未出现的键保持内置默认值，外部配置无需复制整份默认配置。
4. 取值覆盖优先级：命令行 > `CRATESTACK_` 环境变量 > 配置文件 > 内置默认值。实现上先由 `cratestack_config::load`（文件 + 环境变量）得到配置，再经 `ConfigOverrides::apply` 覆盖，最后统一 `normalize` 与 `validate`，因此 `--mode intranet` 同样触发 intranet 硬边界。`CRATESTACK_CONFIG` 只决定读哪份文件，不参与字段覆盖。
5. `--print-config` 渲染 TOML 快照后退出：`database.url` 的口令、`admin.auth.password` 与 `admin.auth.session_secret` 替换为 `***`，输出可直接贴进工单。
6. 退出码遵循 clap 约定：`--help` / `--version` 输出到标准输出并以 0 退出；未知参数、缺少取值、取值非法以 2 退出；配置加载失败与端口占用以 1 退出，文本包含配置来源与端口覆盖建议。输出一律走 `std::io::stdout/stderr`，不使用 `println!`。
7. `--worker-only` 仍未实现；传入会作为未知参数被拒绝，不会被静默忽略。

## 理由

- 端口与配置路径最常被临时覆盖，命令行与 `CRATESTACK_CONFIG` 生效可避免每次改文件或 `cd` 到安装目录。
- 配置路径不是 `Config` 的字段，用独立环境变量表达「读哪份文件」，不与 `CRATESTACK_` 字段环境变量混淆。保留「命令行 > 环境变量 > 文件」的通行优先级；参数集只覆盖启动期必须确定的项，其余配置以 `docs/protocols/config.md` 为唯一出口。

## 后果

- 新增依赖 `clap` 4（`workspace.dependencies` 中声明，仅 `apps/cratestack-server` 使用）；必须同步 `docs/protocols/config.md` 的加载顺序（4 级）、参数表与退出码表，以及 `docs/operations/packaging.md`、`docs/operations/deployment.md` 与 `config/default.toml` 头部注释。
- 新增参数必须同时更新上述文档与 `cli.rs` 的单测；参数名一旦发布即视为稳定接口。
- 多实例部署可用不同端口、`--config` 或 `CRATESTACK_CONFIG` 区分；`--worker-only` 拆分仍是独立待办。
