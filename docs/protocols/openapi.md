# OpenAPI 文档与在线调试

## 本文档回答什么

OpenAPI 文档从哪里来、包含哪些端点、如何访问 Swagger UI、Web 管理端如何内网查看接口文档，以及新增端点时必须同步做什么。

## 端点

| 方法 | 路径 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/api/openapi.json` | 公开 | OpenAPI 3.1 文档（JSON） |
| GET | `/swagger-ui` | 公开 | Swagger UI 首页 |
| GET | `/swagger-ui/` | 公开 | 同上（带尾斜杠） |
| GET | `/swagger-ui/{*path}` | 公开 | Swagger UI 静态资源（JS、CSS、字体） |

三个 Swagger UI 路径与文档路径都不落在 `crates/rsp-api/src/auth.rs` 的任何受保护前缀内
（`ALWAYS_PUBLIC_PATTERNS`、`SUPER_ADMIN_PATTERNS`、`ANONYMOUS_PATTERNS` 均不覆盖），因此无需额外
白名单即为公开端点。文档本身不含敏感数据；「Try it out」时由使用者自行在请求头填入管理端
凭据（会话 Cookie 或共享令牌）或 Cargo 发布令牌。

## Web 管理端入口

Web 管理端的「系统 → 接口文档」（路由 `/system/api-docs`，`meta.level = 1`）提供两个标签页，
数据全部来自本机后端，不依赖任何外网 CDN，因此在纯内网环境同样可用：

| 标签页 | 数据来源 | 说明 |
| --- | --- | --- |
| 端点列表 | `GET /api/openapi.json` | 原生渲染 116 条路径（146 个操作）、22 个分组与 58 个组件 schema，支持按分组与关键字过滤；点击行打开抽屉查看参数、请求体与响应字段 |
| Swagger UI | `GET /swagger-ui/` | 以同源 `iframe` 内嵌后端自带的 Swagger UI 5.32.6（资源随二进制内嵌），可直接「Try it out」 |

页面顶部同时提供「打开 Swagger UI」「打开 JSON」与「复制文档地址」三个入口，便于把
`/api/openapi.json` 直接贴进 Postman、Apifox 等工具导入。

访问链路要求（两端同源，禁止跨域）：

- 开发态：`web/vite.config.ts` 的 `server.proxy` 除 `VITE_APP_BASE_API` 外还直通 `/swagger-ui` 与
  `/api`，三者都转发到 `VITE_APP_PROXY_TARGET`。缺少 `/swagger-ui` 时 Vite 的 SPA 回退会把它返回成
  `index.html`，页面表现为「Swagger UI 打不开」；缺少 `/api` 时 Swagger UI 虽然加载出来，但
  `swagger-initializer.js` 里写死的 `/api/openapi.json` 会拿到 `index.html`，界面提示文档加载失败。
- 生产态：反向代理必须同时转发 `/api/` 与 `/swagger-ui`，配置见
  [反向代理配置](../operations/reverse-proxy.md)。Swagger UI 首页用相对路径引用 `swagger-ui.css`、
  `swagger-ui-bundle.js` 等资源，因此必须带尾斜杠访问 `/swagger-ui/`，否则静态资源会解析到站点根目录。

## 文档来源

路径元数据与 axum 路由**同源声明**：各路由模块在自己的 `routes()` 里用
`DocumentedRoutes::documented(path, methods, operations)` 一次写出「路径 + 方法 + handler +
文档」，不存在第二份路径清单。组件 schema 仍为手写构造，不使用 `#[derive(ToSchema)]`。

| 位置 | 职责 |
| --- | --- |
| `crates/rsp-api/src/openapi/documented.rs` | `DocumentedRoutes` 构建器：累积 axum 路由与 `(路径, 操作)` 条目，并提供 `paths_from` |
| `crates/rsp-api/src/routes/*.rs` | 22 个路由模块的 `routes()` 同时声明路由与操作描述（共 116 条路径，含 `/api/health`） |
| `crates/rsp-api/src/openapi/document.rs` | `document(paths)`：装配 `Info`、`Server`、`Tags`、两个安全方案与传入的路径 |
| `crates/rsp-api/src/openapi/schema.rs` | 58 个组件 schema：响应外壳、视图 DTO、Cargo 错误体、内存快照、运行指标、存储占用 |
| `crates/rsp-api/src/openapi/support.rs` | 统一构造函数：`op`、`ok`、`ok_page`、`path_param`、`json_body` 等 |
| `crates/rsp-api/src/openapi/routes.rs` | `GET /api/openapi.json` 与 Swagger UI 静态资源 |

组件 schema 手写而非 derive 的理由：仓库内视图 DTO 超过 200 个，其中大量是内部中间结构；
逐个改造会引入大量 `ToSchema` 派生与字段属性，且与「DTO 只服务实现」的分层相冲突。
手写 schema 让「对外契约」独立成层，改 DTO 不会静默改变文档，反之亦然。

文档对象在 `build_routes` 装配路由时由 `paths_from(entries)` 一次性构建，并以 `Arc` 随
`/api/openapi.json` 路由捕获持有，后续请求直接复用；由于没有进程级静态缓存，同一进程内
多次装配路由（例如集成测试各自建 `TestServer`）也不会互相污染。

## 分组（tags）

`document.rs` 中 `TAGS` 常量的顺序即 Swagger UI 的分组顺序，共 22 个：

`管理端`、`管理端角色`、`管理端用户`、`仓库`、`代理仓库`、`制品`、`任务`、`Cargo`、
`Cargo 代理`、`Cargo 用户`、`Cargo 仓库包`、`分片上传`、`本地扫描`、`rustup 代理`、
`rustup 通道`、`rustup 快照`、`rustup 同步`、`rustup 发布`、`rustup 仓库包`、`rustup 导出`、
`系统`、`Webhook`。

新增或修改路由时，`op(...)` 的 `tag` 参数必须取上表之一；确实需要新分组时同步修改 `TAGS` 常量，
否则 Swagger UI 会多出一个无描述的默认分组。

## 安全方案

| 名称 | 类型 | 说明 |
| --- | --- | --- |
| `adminToken` | HTTP Bearer | 管理端凭据：兼容共享令牌 `Authorization: Bearer <token>`，或用 `POST /api/admin/session` 换取的会话 Cookie |
| `cargoToken` | API Key（header） | Cargo 发布令牌，请求头 `Authorization: <token>`，**不带** `Bearer` 前缀 |

两个方案只登记在 `components.securitySchemes`，不设全局 `security`：各端点所需的访问级别由
`crates/rsp-api/src/auth.rs` 的 `required_level`（匿名 / 只读 / 运维 / 超级用户四级，见
[api.md](api.md) 的「管理端会话与访问级别」）与 `crates/rsp-api/src/cargo_auth.rs` 的
`PUBLIC_PATTERNS` 决定，文档不重复声明，避免与实现不一致。

## 响应描述约定

| 端点类别 | 文档中的响应 |
| --- | --- |
| 管理端 REST | `ok(...)` / `ok_page()`，即 `{code, message, requestId, timestamp, data}` |
| 管理端错误 | `error(...)`，同一外壳但 `data` 省略 |
| Cargo 协议 | `cargo_json(...)`，不套外壳 |
| Cargo 协议错误 | `cargo_error(...)`，`{errors:[{detail}]}` |
| 文件下载 | `file(...)`，`application/octet-stream` 二进制流 |
| 文件上传 | `multipart_body(field, desc)` |

`ok` / `ok_page` 只描述 200；需要列出错误响应的端点用 `with_ok(...)` 追加 400/401/404/500。
Cargo 协议端点用 `only(...)`，因为其错误格式与统一外壳不同，逐条列举会重复 90 次。

## 组件 schema

`schema.rs` 注册 58 个 schema，命名与 Rust 视图类型一一对应（如 `RustupSyncTaskView`）。
字段极多的内部结构用 `object()`（自由对象）占位，仅对以下两类给出精确字段：

1. 响应外壳：`PageResult`、`CargoErrorResponse`。
2. 高频对外视图：任务、仓库、代理、制品、Cargo 版本、rustup 快照/同步/导出等。

引用不存在的 schema 会让 Swagger UI 显示断链。集成测试 `openapi_references_are_resolvable`
递归扫描全部 `$ref`，任何未注册的组件名都会让测试失败——新增引用前必须先注册 schema。

## 测试覆盖

`crates/rsp-api/tests/openapi.rs` 共 6 个用例，不依赖数据库：

| 用例 | 断言 |
| --- | --- |
| `openapi_document_exposes_all_paths` | `openapi = 3.1.0`、标题正确、路径数 = 116、schema 数 = 58、关键路径齐全、组件与安全方案存在 |
| `openapi_references_are_resolvable` | 全部 `$ref` 指向已注册 schema |
| `openapi_document_has_tags_and_servers` | 标签数 = 22、`servers[0].url = /` |
| `swagger_ui_index_is_served` | `/swagger-ui` 返回 `text/html` 且含 `swagger-ui` |
| `swagger_ui_asset_is_served` | `/swagger-ui/swagger-initializer.js` 含 `/api/openapi.json` |
| `swagger_ui_unknown_asset_returns_404` | 未命中资源返回 404 |

## 依赖

| crate | 版本 | features | 说明 |
| --- | --- | --- | --- |
| `utoipa` | 6 | `default-features = false`, `macros` | OpenAPI 数据模型与构造器 |
| `utoipa-swagger-ui` | 10.0.2 | `default-features = false`, `vendored` | Swagger UI 静态资源 |

`vendored` 必需：不启用时 build 脚本会在编译期联网下载 Swagger UI 发行包，离线构建会失败。
不能启用 `cache` feature（依赖 `dirs 7`，未进入离线 registry）。

`utoipa-swagger-ui` 10.0.2 **没有** `axum` feature，因此不能用 `From<SwaggerUi> for Router`，
必须在 `openapi/routes.rs` 里自行调用 `utoipa_swagger_ui::serve(path, Arc<Config>)` 并构造响应；
返回的 `SwaggerFile` 字段名是 `gzpipped`（三个 p），`gzpipped = true` 时必须补 `Content-Encoding: gzip`。

## 新增端点时必须做的事

1. 在 `crates/rsp-api/src/routes/` 实现 handler。
2. 在该模块 `routes()` 里用 `.documented(path, methods, vec![op(...)])` 同时注册路由与文档，
   路径字符串只写一次；带 `{snake_case}` 参数与 `{*path}` 通配符的路由照 axum 语法书写即可。
3. 若响应引用了新的视图类型，先在 `openapi/schema.rs` 注册同名 schema。
4. 运行 `cargo test -p rsp-api --offline --test openapi` 与
   `cargo clippy -p rsp-api --all-targets --offline -- -D warnings`。
5. 在 `docs/protocols/api.md` 的对应表格补一行。

## 排障

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| Swagger UI 空白页 | `/api/openapi.json` 返回非 200 或 JSON 解析失败 | 直接 `curl -s /api/openapi.json | head` 查看 |
| 页面出现 `Could not resolve reference` | 引用了未注册的 schema | 运行 `openapi_references_are_resolvable` 用例定位 |
| 静态资源 404 | 未启用 `vendored`，资源未内嵌 | 检查 `crates/rsp-api/Cargo.toml` 的 features |
| 中文乱码 | 响应缺少 `Content-Type` 的 charset | 由 `serve` 返回的 `content_type` 决定，不要手写死 `application/json` |

## 相关文档

- [api.md](api.md) —— 全量端点清单
- [http.md](http.md) —— 统一响应、分页与错误模型
- [errors.md](errors.md) —— 稳定错误码
- [../architecture/modules.md](../architecture/modules.md) —— `rsp-api` 的职责边界
