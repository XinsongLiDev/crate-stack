# 0014 CrateStack 品牌命名与多分辨率图标

本文档回答什么：产品对外展示名为什么统一为 CrateStack、全仓库技术标识如何一次性迁移、旧名兼容性如何处理，以及 Web 多分辨率图标与 manifest 的维护入口。

## 背景

产品早期在文档、前端界面、后端协议描述与代码标识中同时使用 `RSP Manager`、`Rust RSP` 与 `rsp-*` 前缀，且 Web 端没有站点图标。展示名与技术标识不统一会让界面标题、OpenAPI 文档、CLI 帮助、Cargo 登录提示、发行包名称、环境变量与内部协议互相矛盾；缺少图标会让浏览器标签页、桌面快捷方式与移动端添加到主屏幕时显示默认占位。

## 决策

- 对外品牌名统一为 **CrateStack**。
- 前端中文名称为 `CrateStack 管理后台`，英文名称为 `CrateStack Console`，侧栏品牌显示 `CrateStack`；`web/index.html` 标题同步为 `CrateStack 管理后台`。
- 后端可见展示同步为 `CrateStack`：CLI `about` / `long_about`、OpenAPI `info.title`（`CrateStack API`）与联系人、Swagger UI 名称、Cargo login 提示、默认上游 `User-Agent`（`cratestack/<版本>`）、健康检查与就绪检查的 `service`（`cratestack-server`）、启动/退出日志、发行包目录与压缩包前缀（`cratestack-<version>-<triple>`）。
- 全仓库技术标识同步迁移，**不保留旧名兼容层**：
  - crate 名与目录为 `cratestack-common`、`cratestack-config`、`cratestack-infra`、`cratestack-platform`、`cratestack-cargo`、`cratestack-rustup`、`cratestack-api`，二进制与 CLI 命令名为 `cratestack-server`；
  - 环境变量前缀为 `CRATESTACK_`（集成测试使用 `CRATESTACK_TEST_REQUIRE_DB`、`CRATESTACK_TEST_DATABASE_URL` 与 `CRATESTACK_MIGRATIONS_DIR`）；
  - 默认 SQLite 路径为 `sqlite://data/cratestack.db`，迁移版本表为 `cratestack_schema_migrations`；
  - 管理端 Cookie 名为 `cratestack_admin`；
  - 前端本地存储键前缀为 `cratestack-`（语言、主题、管理端令牌、上传/下载续传）；
  - 导入导出与分片上传格式标识为 `cratestack-*`（`cratestack-cargo-repository-v2`、`cratestack-rustup-repository-v2`、`cratestack-chunk-upload-session-v1` 等）；
  - Webhook 请求头为 `X-CrateStack-Signature`、`X-CrateStack-Event`、`X-CrateStack-Delivery`、`X-CrateStack-Timestamp`；
  - 审计日志 tracing target 为 `cratestack::admin::audit`，运行日志文件名为 `cratestack-<YYYY-MM-DD>.log`，线程名为 `cratestack-log-writer`；
  - 管理端配置凭据标识为 `cratestack-admin-config-credential`，发现客户端为 `cratestack-discovery`；
  - 容器验证 Cargo source 名为 `cratestack`，验证镜像与 Nginx 上游名使用 `cratestack` 前缀。

## 图标与静态资源

- 矢量母版：`web/public/logo.svg`，同源复制为 `web/public/favicon.svg`；图形为蓝色圆角方底上的三层堆叠 crate。
- 位图资产：`web/public/icons/icon-{16,32,48,64,128,180,192,256,384,512,1024}.png`、`apple-touch-icon.png`（180×180）、`icon-maskable-192.png`、`icon-maskable-512.png`。
- 浏览器图标：`web/public/favicon.ico` 内嵌 16/32/48 三档。
- Web App Manifest：`web/public/site.webmanifest`，路径相对 manifest 解析，兼容 `VITE_APP_CONTEXT_PATH` 子路径部署。
- Web 管理端侧栏使用 `/logo.svg`；`crates/cratestack-api/build.rs` 会把 `web/dist` 中的上述资源一并内嵌进二进制，无需额外托管。

## 影响与迁移

- 旧环境变量 `RSP_*` 不再生效，部署脚本、CI 与本地配置全部改用 `CRATESTACK_*`；旧配置文件键名不受影响，但显式路径如 `/etc/rsp` 改为 `/etc/cratestack`。
- 旧 SQLite 数据库 `data/rsp.db` 与新迁移版本表不兼容：需要新建 `data/cratestack.db` 并重新初始化，或通过导入导出迁移业务数据；旧迁移表不会被读取。
- 旧 Cookie `rust_rsp_admin` 与旧 localStorage 键 `rust-rsp-*` 不再识别，用户需重新登录并重新选择语言/主题，未完成的上传/下载续传记录作废。
- 旧导入导出包、分片上传会话与 Webhook 请求头不再兼容：旧包需要重新导出，Webhook 接收方需校验 `X-CrateStack-*` 头并更新签名校验逻辑。
- 监控若按健康响应 `service` 匹配需改为 `cratestack-server`；上游日志中的默认 User-Agent 前缀为 `cratestack/`；发行包前缀为 `cratestack-`。
