# 系统概览

## 本文档回答什么

RSP Manager 是什么、边界在哪里、由哪些运行时组件构成。

## 定位

企业级 Rust 依赖仓库平台，在离线或受限网络环境中提供：

- 私有 Cargo registry：crate 发布、sparse index、下载、yank、owner 管理
- rustup 工具链镜像：dist / update 双通道，快照化版本管理
- 上游代理缓存：crates.io、rsproxy、tuna 等源的索引与制品缓存
- 仓库导入导出：Cargo 仓库包、rustup 快照包，支持多卷
- 运维能力：任务队列、本地扫描、存储对账、仪表盘、网络环境探测、运行指标（CPU/内存/磁盘/负载 + QPS/错误率/耗时）

## 能力边界

- 只提供 Rust 生态（Cargo + rustup）仓库能力，不承载其他包管理器。
- 大文件不入库：数据库只保存元数据、状态、摘要、路径、任务与审计。
- Cargo 与 rustup 是两条独立协议链路，禁止为了统一展示而混淆服务端协议语义。
- 存储优先本地 NIO 文件系统；对象存储通过 `StorageService` 抽象后续扩展。
- 管理端为 REST + JSON；文件下载直接返回二进制流。

## 运行拓扑

~~~text
            ┌──────────────┐
   cargo ───▶│  HTTP 边缘    │──▶ /api/cargo/{registry}/...
  rustup ───▶│  (axum)      │──▶ /api/rustup/dist|update/...
            └──────┬───────┘
                   │
        ┌──────────┼───────────┐
        ▼          ▼           ▼
   Cargo 域    rustup 域    管理域
        │          │           │
        └──────────┴─────┬─────┘
                         ▼
              ┌────────────────────┐
              │ PostgreSQL（元数据） │
              │ 本地文件系统（制品）  │
              └────────────────────┘
~~~

后台 Worker 与 API 运行在同一 `rsp-server` 进程内（`--worker-only` 拆分尚未实现，见
[../operations/deployment.md](../operations/deployment.md)）。多实例部署时各实例共享同一数据库与存储根，
通过任务表协作，不依赖进程内共享状态。

## 部署模式

由配置 `deployment.mode` 控制，语义见 [../protocols/config.md](../protocols/config.md)：

| 模式 | 语义 |
| --- | --- |
| `intranet` | 硬边界：禁直传、禁在线 rustup、禁代理抓取、禁网络探测 |
| `internet` | 允许访问上游，代理缓存与在线同步可用 |
| `mixed` | 内外网混合，按开关逐项启用 |
| `auto` | 启动时探测网络环境后落到上述三种之一 |

## 非目标

- 不做通用制品仓库（Maven / npm / PyPI）。
- 不做 Cargo 依赖解析器，依赖信息以客户端上传的索引行为准。
- 不做独立桌面 GUI 客户端；管理界面是仓库内 `web/` 子项目（Vue 3 + Element Plus），构建产物由反向代理与 API 同源托管。
