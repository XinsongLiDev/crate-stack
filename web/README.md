# Web 管理端

本目录是 CrateStack 的 Web 管理后台，覆盖后端全部管理接口：Cargo 仓库与协议调试、Rustup 快照/同步/通道、
仓库与代理配置、导入导出、任务中心、本地扫描、Webhook 订阅、运行监控（`/system/metrics`：CPU / 内存 / 磁盘 /
负载 / QPS / 错误率 / 耗时）与系统运行状态。

## 技术栈

| 维度 | 选型 |
| --- | --- |
| 框架 | Vue 3.5 + TypeScript 6 + Vite 8 |
| 组件库 | Element Plus 2.14 |
| 状态 | Pinia 4 |
| 路由 | Vue Router 5 |
| HTTP | axios 1.21（统一封装在 `src/api/http.ts`） |
| 国际化 | vue-i18n 11（中/英，`src/i18n/`） |
| 主题 | Element Plus 深色主题 + 自有 `--app-*` CSS 变量（浅色/深色/跟随系统） |
| 样式 | UnoCSS 66（`uno.config.ts`：主题令牌、语义色、126 个 shortcuts） |
| 工具 | dayjs、nprogress、@vueuse/core |

运行要求：Node 22.12+ 或 24。

## 命令

~~~bash
npm ci                  # 安装依赖
npm run dev             # 开发服务器，默认 http://localhost:8090
npm run typecheck       # vue-tsc --noEmit，必须 0 错误
npm run build           # 生产构建，产物在 dist/
npm run preview         # 预览构建产物
~~~

## 与后端的连接

后端不配置 CORS（`[server.cors].allowed_origins` 默认为空），因此：

| 环境 | 变量 | 值 | 说明 |
| --- | --- | --- | --- |
| 开发 | `VITE_APP_BASE_API` | `/dev-api` | 由 Vite 代理 rewrite 为 `/api` |
| 开发 | `VITE_APP_PROXY_TARGET` | `http://localhost:8080` | 后端地址 |
| 开发 | `/swagger-ui`、`/api` | 转发到同一 target | 直通后端内嵌的 Swagger UI 及其写死的 `/api/openapi.json`，不做前缀改写 |
| 生产 | `VITE_APP_BASE_API` | `/api` | 与后端同源同前缀，无需前缀改写 |
| 生产 | `/`、`/assets/**` | 由后端直接返回 | `dist/` 在编译期被打进 `cratestack-server`，见下节 |

禁止直连跨域；生产若需跨域请在后端显式配置 `[server.cors].allowed_origins` 白名单。

## 产物内嵌进后端

`npm run build` 产出的 `dist/` 不单独部署，而是由 `crates/cratestack-api/build.rs` 在编译期转成
`include_bytes!` 资源表，随 `cratestack-server` 一起分发：

~~~bash
npm run build --prefix web          # 必须先构建前端
cargo build --release -p cratestack-server # 编译期内嵌
./target/release/cratestack-server         # 单文件启动，http://localhost:8080/ 即管理界面
~~~

- 后端提供 `/`（`index.html`）、`/assets/**`（强缓存 + ETag）与单页应用回退；`/api/**` 与
  `/swagger-ui/**` 不回退，未命中仍返回统一 JSON 404。
- 前端静态资源匿名可访问（否则登录页本身会 401），`/api/**` 仍按四级访问级别校验。
- 构建时若 `dist/` 不存在，`build.rs` 只打印 `cargo:warning` 并生成空资源表，二进制不含管理界面。
- 关闭内嵌用 `[server] embed_web = false`（`CRATESTACK_SERVER__EMBED_WEB=false`），此时前端需另找静态服务器托管，
  并把 `/api/` 与 `/swagger-ui` 反代到后端。

## 目录结构

~~~text
src/api/         HTTP 客户端、DTO 类型（types.ts）、枚举映射（enums.ts）、各域 API 函数
src/components/  跨页面复用组件（PanelHeading、FilePicker、PlatformPicker）
src/i18n/        国际化实例与语言包（locales/<locale>/<domain>.ts）
src/layout/      应用外壳、侧栏、导航栏、页签
src/router/      静态路由（index.ts）与菜单推导（menu.ts）
src/store/       Pinia 状态（会话、应用外壳、界面偏好）
src/styles/      仅主题令牌与 Element Plus 全局覆盖（index.css；样式主体由 UnoCSS 生成）
src/utils/       格式化与通用工具
src/views/       按业务域分目录的页面
~~~

## 样式（UnoCSS）

- 所有样式来自 `uno.config.ts`：`theme` 里定义 px 间距刻度、圆角、阴影、`colors.app.*` / `colors.el.*` 语义色；`shortcuts` 里定义设计系统类（`page-card`、`section-bar`、`metric-card`、`tags-contextmenu` 等 126 个）。
- 页面模板直接用类名，**不要写 `<style>` / `<style scoped>`，也不要新建 `.scss` / `.css` 文件**。`src/styles/index.css` 只放 `:root` / `html.dark` 的 `--app-*` 令牌、基础 reset 与 Element Plus 全局覆盖。
- 控件宽度与间距同样用类名，不要写静态 `style="..."`：宽度用 `w-full` / `w-[220px]` / `max-w-[420px]`，间距用 `mt-3` / `mb-3`，弹性布局用 `flex-1`。只有运行时算出的值（如右键菜单坐标）才用 `:style` 动态绑定。
- 颜色一律用语义色（`text-app-muted`、`bg-app-surface`、`border-app-border`、`text-el-primary` 等），它们映射到 CSS 变量，深色模式自动生效。
- 覆盖 Element Plus 内部结构时，任意变体里的双下划线要写成四个反斜杠（`[&_.el-card\\_\\_header]:px-4`），否则会被解析成空格。
- 改动 `uno.config.ts` 后重新执行 `npm run build` 验证产物。
- `npm run check:styles` 会校验上述约定（无 `<style>` 块、无额外样式文件、无字面色值、无静态 `style` 属性），CI 已接入。

## 国际化与主题

- 语言包在 `src/i18n/locales/zh-CN/` 与 `src/i18n/locales/en-US/`，每个域一份文件，导出扁平的「点分键 → 文案」映射，由 `src/i18n/index.ts` 用 `import.meta.glob` 自动合并。两份语言的键集合必须一致。
- 组件内用 `useI18n().t` 或模板 `$t`，非组件模块（拦截器、枚举映射、路由守卫）用 `translate(key, named?)`。枚举标签在 `src/api/enums.ts` 里存的是 i18n 键，渲染统一走 `labelOf` / `tagTypeOf` / `textOf`。
- 语言偏好持久化在 `localStorage` 的 `cratestack-locale`（`zh-CN` / `en-US`），默认中文。
- 主题分 `light` / `dark` / `auto`（跟随系统 `prefers-color-scheme`），持久化在 `cratestack-theme`；深色通过 `html.dark` 叠加 `element-plus/theme-chalk/dark/css-vars.css` 生效。
- 语言与主题的切换入口固定在导航栏右侧，状态由 `src/store/preference.ts` 统一持有，页面不要自行实现。

## 接口约定

- 普通接口返回 `ApiResult<T>`（`{code, message, requestId, timestamp, data}`），由 `http.ts` 统一解包；`code !== "OK"` 即 reject。
- 分页返回 `PageResult<T>`（`{items, page, size, total, hasNext}`），`page` 从 1 开始。
- 业务枚举一律使用稳定 `int code`，页面只按 `code` 判断；不同枚举即使用相同 code 也必须各自维护标签映射。
- Cargo 协议接口（`/api/cargo/{registryCode}/**`）不包 `ApiResult`，token 是原始 `Authorization` 值而不是 `Bearer`：这类请求必须走 `rawAuthorization` 并设置 `skipErrorMessage`。
- 下载接口返回二进制流，文件名从 `Content-Disposition` 解析；错误体无法解析时只提示 HTTP 状态码。
- 每个请求自动携带 `X-Request-Id`；管理端鉴权优先用 `POST /api/admin/session` 换来的同源 Cookie，未登录但本地存有共享令牌时才退回 `Authorization: Bearer <token>`（`localStorage` 键 `cratestack-admin-token`）。
- 接口文档页 `/system/api-docs` 用 `src/api/docs.ts` 的 `fetchOpenApiDocument()` 拉取 `/api/openapi.json`（先走 `VITE_APP_BASE_API` 前缀，失败回退同源绝对路径），并用 `src/utils/openapi.ts` 做 schema 解析与端点分组；Swagger UI 标签页以同源 `iframe` 内嵌 `/swagger-ui/`，必须带尾斜杠。

## 约束

- 页面只调用 `src/api` 暴露的函数，禁止在页面内直接写 `axios` 或拼 URL。
- 大文件必须走分片上传（`chunkUpload.uploadFileInChunks`，默认 16 MiB 分片），禁止一次性读入内存。
- 轮询统一使用 `window.setInterval` + `onBeforeUnmount` 清理，禁止遗留定时器。
- 新增页面必须同时登记 `src/router/index.ts` 与业务域分组；菜单由 `constantRoutes` 自动推导。

## 已知工具链陷阱

`vue-tsc` 在模板属性值中出现字面量 `//` 时会把 `ref` 误判为已解包，导致整块模板的 `v-model` 报
`Property 'value' does not exist`。URL 等含 `//` 的字面量必须在 `<script setup>` 中定义常量再绑定。

## 验证要求

1. `npx vue-tsc --noEmit` 0 错误。
2. `npm run build` 成功。
3. 页面改动需与真实后端联调确认数据回填，禁止只依赖类型检查。
