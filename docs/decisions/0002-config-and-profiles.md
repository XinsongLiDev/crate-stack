# ADR 0002：配置模型与部署模式

本文档回答什么：配置模型与 profile 如何收敛，以及环境变量与默认值口径。


- 状态：已接受
- 日期：2026-11-28

## 背景

配置曾以多份环境文件表达部署模式，键名风格不统一，容易出现在配置中存在但未生效的开关。

## 决策

Rust 版收敛为单一配置结构：

- 全部配置集中在 `rsp-config` 的 `Config` 结构体，TOML 表达，键名 snake_case。
- 部署模式收敛为 `deployment.mode`（`auto|intranet|internet|mixed`），不再使用多文件 profile。
- `intranet` 作为硬边界，在配置加载后强制覆盖在线开关为 false。
- 环境变量前缀 `RSP_`，层级分隔符 `__`。

## 理由

- 单一结构体便于静态校验与启动期失败，避免「配置存在但从未生效」。
- 硬边界覆盖把安全约束写进代码，而不是依赖运维记得改每个开关。
- TOML + 环境变量覆盖足以表达全部场景，无需 profile 继承。

## 后果

- 配置键与默认值以 `docs/protocols/config.md` 和 `config/default.toml` 为准。
- 配置文件路径可由 `-c` / `--conf` / `--config` 或 `RSP_CONFIG` 指定（文件只需写要改的键），启动期少量项可由命令行覆盖
  （`--host` / `--port` / `--mode`），见 [0005-cli-overrides.md](0005-cli-overrides.md)。
- 运维文档与部署脚本需要同步更新。
- `auto` 模式探测结果在启动后冻结，运行期不热切换，避免状态不一致。
