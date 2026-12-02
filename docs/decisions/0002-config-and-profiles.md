# ADR 0002：配置模型与 profile 收敛

本文档回答什么：配置模型与 profile 如何收敛，以及环境变量与默认值口径。


- 状态：已接受
- 日期：2026-11-28

## 背景

Java 版通过 Spring profile（`application-intranet.yml`、`application-internet.yml`、`application-mixed.yml`）
表达部署模式，配置分散在多个 YAML 中，键名为 kebab-case 且带 `rust-rsp.` 前缀。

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

- 迁移时需要一份键名映射表，保证语义不丢失（见 [../protocols/config.md](../protocols/config.md)）。
- 运维文档与部署脚本需要同步更新。
- `auto` 模式探测结果在启动后冻结，运行期不热切换，避免状态不一致。
