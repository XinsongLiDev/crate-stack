# 0014 CrateStack 品牌命名与多分辨率图标

本文档回答什么：产品对外展示名为什么统一为 CrateStack，哪些技术标识为兼容性保持不变，以及 Web 多分辨率图标与 manifest 的维护入口。

## 背景

产品此前在文档、前端界面与后端协议描述中同时使用 `RSP Manager` 与 `Rust RSP` 两种展示名，且 Web 端没有站点图标。展示名不统一会让界面标题、OpenAPI 文档、CLI 帮助、Cargo 登录提示与发行包名称互相矛盾；缺少图标会让浏览器标签页、桌面快捷方式与移动端添加到主屏幕时显示默认占位。

## 决策

- 对外品牌名统一为 **CrateStack**。
- 前端中文名称为 `CrateStack 管理后台`，英文名称为 `CrateStack Console`，侧栏品牌显示 `CrateStack`；`web/index.html` 标题同步为 `CrateStack 管理后台`。
- 后端可见展示同步为 `CrateStack`：CLI `about` / `long_about`、OpenAPI `info.title`（`CrateStack API`）与联系人、Swagger UI 名称、Cargo login 提示、默认上游 `User-Agent`（`cratestack/<版本>`）、健康检查与就绪检查的 `service`（`cratestack-server`）、启动/退出日志、发行包目录与压缩包前缀（`cratestack-<version>-<triple>`）。
- 以下技术标识**保持不变**，避免破坏已有部署、数据与协议兼容性：
  - crate 名 `rsp-*`、可执行文件名 `rsp-server`、启动参数与 `--version` 输出的命令名；
  - 环境变量前缀 `RSP_` 与配置文件路径 `config/default.toml`；
  - 默认数据库路径 `sqlite://data/rsp.db` 与迁移文件；
  - 本地存储键前缀 `rust-rsp-`（语言、主题、管理端令牌、上传/下载续传）；
  - 导入导出与分片上传格式标识 `rust-rsp-*`；
  - 管理端配置凭据标识 `rust-rsp-admin-config-credential` 与发现客户端 `rust-rsp-discovery`。

## 图标与静态资源

- 矢量母版：`web/public/logo.svg`，同源复制为 `web/public/favicon.svg`；图形为蓝色圆角方底上的三层堆叠 crate。
- 位图资产：`web/public/icons/icon-{16,32,48,64,128,180,192,256,384,512,1024}.png`、`apple-touch-icon.png`（180×180）、`icon-maskable-192.png`、`icon-maskable-512.png`。
- 浏览器图标：`web/public/favicon.ico` 内嵌 16/32/48 三档。
- Web App Manifest：`web/public/site.webmanifest`，路径相对 manifest 解析，兼容 `VITE_APP_CONTEXT_PATH` 子路径部署。
- Web 管理端侧栏使用 `/logo.svg`；`crates/rsp-api/build.rs` 会把 `web/dist` 中的上述资源一并内嵌进二进制，无需额外托管。

## 影响

- 已有监控若按 `service = "rsp-server"` 匹配健康响应，需要改为 `cratestack-server`。
- 上游镜像日志中出现的默认 User-Agent 前缀由 `rsp-manager/` 变为 `cratestack/`。
- 发行包文件名变更后，下载链接与发布脚本按新前缀生成；旧包仍可继续运行。
