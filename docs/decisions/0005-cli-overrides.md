# ADR 0005：启动参数与外部配置来源

本文档回答什么：`cratestack-server` 支持哪些启动参数、命令行与 `CRATESTACK_CONFIG` 如何指定配置文件，以及它们与配置文件、环境变量的优先级关系。

- 状态：已接受
- 日期：2026-12-05

## 背景

早期实现由 `apps/cratestack-server/src/main.rs` 直接调用 `cratestack_config::load_default()`，进程不解析任何
命令行参数。运维与开发用 `cratestack-server --port 18080` 换端口时，参数被静默忽略，进程仍去绑定
`server.port`（默认 8080）；端口已被占用时只得到平台错误 `Os { code: 98, kind: AddrInUse }`，
既看不出实际监听地址，也看不出配置来自哪份文件，排查成本高。

配置路径原先固定为相对进程工作目录的 `config/default.toml`，容器与 systemd 部署必须先 `cd`
到安装目录；挂载外部配置只能覆盖整个工作目录。

## 决策

1. 参数解析使用 `clap` 4 的 derive 模式，定义在 `apps/cratestack-server/src/cli.rs`。手写解析难以覆盖
   `--key=value`、取值校验、帮助排版与退出码等细节，且 `clap` 已在 workspace 依赖表中统一声明，
   不引入额外的自研解析代码。
2. 支持的参数：`-c` / `--config <路径>`、`--host <地址>`、`--port <端口>`、
   `--mode <模式>`、`--print-config`、`--version` / `-V`、`--help` / `-h`。配置文件路径给三种
   写法（短选项与常用简写别名）是为了兼容既有运维脚本与 `-c` 的肌肉记忆，它们指向同一字段。
3. 配置文件来源优先级：`-c` / `--config` > 环境变量 `CRATESTACK_CONFIG` > 默认路径
   `config/default.toml`；三者只取一份，不做整文件合并。外部显式指定（前两者）的路径不存在时
   启动失败。文件本身是**部分配置**：只覆盖其中出现的键，未出现的键保持内置默认值，因此外部
   配置文件无需复制整份默认配置。
4. 取值覆盖优先级：命令行 > `CRATESTACK_` 环境变量 > 配置文件 > 内置默认值。实现上先由
   `cratestack_config::load`（文件 + 环境变量）得到配置，再经 `ConfigOverrides::apply` 覆盖，最后统一
   执行 `normalize` 与 `validate`，因此 `--mode intranet` 同样触发 intranet 硬边界。
   配置文件路径先于环境变量解析，`CRATESTACK_CONFIG` 只决定「读哪份文件」，不参与字段覆盖。
5. `--print-config` 渲染 TOML 快照后退出：`database.url` 的口令、`admin.auth.password` 与
   `admin.auth.session_secret` 替换为 `***`，因此输出可以直接贴进工单。
6. 退出码遵循 clap 约定：`--help` / `--version` 输出到标准输出并以 0 退出；未知参数、缺少取值、
   取值非法以 2 退出；配置加载失败与端口占用以 1 退出，文本包含配置来源与端口覆盖建议。
   输出一律走 `std::io::stdout/stderr`，不使用 `println!`。
7. `--worker-only` 仍未实现；传入会作为未知参数被拒绝，而不是被静默忽略。

## 理由

- 端口与配置文件是最常被临时覆盖的两项，让它们在命令行与 `CRATESTACK_CONFIG` 生效可以避免每次改文件
  或 `cd` 到安装目录。
- 外部配置用独立环境变量而不是复用 `CRATESTACK_` 的层级覆盖，是因为路径本身不是 `Config` 的字段；
  用 `CRATESTACK_CONFIG` 表达「读哪份文件」，语义清晰且不与字段环境变量混淆。
- 保留「命令行 > 环境变量 > 文件」的通行优先级，运维直觉与容器编排习惯一致。
- 参数集刻意保持最小：只覆盖启动期必须确定的项，其余配置仍以 `docs/protocols/config.md` 为唯一出口。

## 后果

- 新增依赖：`clap` 4（`workspace.dependencies` 中声明，仅 `apps/cratestack-server` 使用）。
- `docs/protocols/config.md` 的「加载顺序」增加到 4 级并列出参数表与退出码表。
- `docs/operations/packaging.md`、`docs/operations/deployment.md` 与 `config/default.toml`
  头部注释同步为「外部配置文件优先 + 命令行覆盖」。
- 新增参数必须同时更新上述文档与 `cli.rs` 的单测；参数名一旦发布即视为稳定接口。
- 多实例部署可通过不同端口、`--config` 或 `CRATESTACK_CONFIG` 区分；`--worker-only` 拆分仍是独立待办。
