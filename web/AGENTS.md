# Web 项目协作说明

## 定位

`web/` 是 CrateStack 的 Web 管理后台（仓库不提供独立桌面 GUI），覆盖后端全部管理接口：Cargo 仓库与协议调试、Rustup 快照/同步/通道、仓库与代理配置、导入导出、任务中心与本地扫描。

## 技术栈

- Vue 3.5 + TypeScript + Vite 8 + Element Plus 2.14 + Pinia + Vue Router。
- 样式：**UnoCSS**（`web/uno.config.ts`，`presetWind3` + `transformerVariantGroup` + `transformerDirectives`），不写 CSS/SCSS 文件、不写 `<style>` 块。
- 布局、菜单和视觉基线对齐 `plus-ui`（RuoYi-Vue-Plus 前端）：左侧可折叠侧栏、顶部导航 + 页签、`app-wrapper` 内容区。
- Node 22.12+ 或 24；包管理使用 npm 即可，无需 pnpm。
- 不引入 UI 组件库以外的状态方案，不引入 Spring 相关依赖。

## 目录约束

```text
src/api/         HTTP 客户端、DTO 类型、枚举映射、各域 API 函数
src/components/  跨页面复用组件（PanelHeading、FilePicker、PlatformPicker）
src/i18n/        国际化实例、语言切换与语言包（locales/<locale>/<domain>.ts）
src/layout/      应用外壳、侧栏、导航栏、页签、内容区
src/router/      静态路由与菜单元数据
src/store/       Pinia 状态（会话、应用外壳、界面偏好）
src/styles/      仅主题令牌与 Element Plus 全局覆盖（样式主体由 UnoCSS 生成）
src/utils/       格式化与通用工具
src/views/       按业务域分目录的页面
```

- 页面只调用 `src/api` 暴露的函数，禁止在页面内直接写 `axios` 或拼 URL。
- 后端 DTO 类型集中在 `src/api/types.ts`，业务枚举集中在 `src/api/enums.ts`。
- 新增页面必须同时登记路由与菜单，并保证侧栏分组与后端域一致。

## 页面布局约定

一个页面只有一个 `PanelHeading`，放在最外层 `el-card.page-card` 的头部，只承载全页共用的上下文（仓库选择、刷新等）；页内并列的任务用 `el-tabs.page-tabs` 分区，禁止平铺多张 `el-card`。

每个标签页内部的固定顺序：

1. `.section-bar`：左侧 `.section-text` 用 `<h2>` + `<p>` 说明本区块做什么、有哪些前置条件；右侧 `.toolbar-actions` 只放该区块的主操作（一个主按钮，最多加一个次按钮）。页面标题由 `PanelHeading` 渲染为唯一 `<h1>`，区块标题统一 `<h2>`，禁止跳级。
2. `.query-form`：条件表单，只放输入项，禁止把提交按钮塞进 `el-form-item`。
3. `.form-actions`：条件表单之后的执行按钮行。
4. 结果区：`el-alert` / `el-progress` / `el-descriptions` / `el-table`，统一加 `.result-block` 保持 16px 间距；无数据时给 `el-empty` 而不是空白。

文件选择一律使用 `src/components/FilePicker.vue`（props：`label`、`placeholder`、`summary`、`accept`、`multiple`、`disabled`；事件 `change(files: File[])`），禁止在页面里直接写裸 `<input type="file">`。

页面里所有用户可见文案都必须走 `t()`（含 `el-form-item` 的 `label`、`el-table-column` 的 `label`、`placeholder`、`title`、`content`、`ElMessage` 文案），注释除外。

上述 `.page-tabs` / `.section-bar` / `.form-actions` / `.result-block` / `.field-inline` / `.picker-stack` / `.session-bar` 以及其余设计系统语义类，统一在 `web/uno.config.ts` 的 `shortcuts` 中定义，页面直接使用类名即可，**禁止新增 `<style>` / `<style scoped>` 块**。

- 表单统一用 `label-width="auto"`，禁止写死像素宽度（英文标签更长，固定宽度会被截断成多行）。
- 控件后面的补充说明用 `.field-hint`：它会独占一整行（`.el-form-item__content > .field-hint`），不要指望它跟在控件右侧。紧跟控件、需要同行的单位（MB、MiB 等）用 `.field-unit`。


## 国际化与界面偏好

- 语言包放在 `src/i18n/locales/<locale>/<domain>.ts`，每个文件 `export default` 一个**扁平点分键**映射（`'job.create.title': '新建同步任务'`），`src/i18n/index.ts` 用 `import.meta.glob('./locales/*/*.ts', { eager: true })` 自动合并，`flatJson: true` 因此键里不要出现嵌套对象。支持的语言只有 `zh-CN` 与 `en-US`，新增页面必须同时新增两份语言文件，键集合必须完全一致。
- 组件内用 `const { t } = useI18n()` 或模板 `$t`（`globalInjection: true`）；拦截器、枚举映射、路由守卫等非组件模块用 `src/i18n/index.ts` 导出的 `translate(key, named?)`。**禁止在模块顶层求值 `t()` 并缓存成常量**（语言切换不会更新），需要动态文案时用 `computed`。
- 业务枚举标签在 `src/api/enums.ts` 里保存的是 i18n 键（如 `1: ['enum.jobStatus.1', 'success']`）：渲染用 `labelOf(options, code)` / `tagTypeOf(options, code)`，遍历选项用 `textOf(option)`，禁止直接渲染 `option.label`。
- 路由 `meta.title` 存的是 `menu.*` 键而不是中文：`router.beforeEach` 里翻译后写入 `document.title`，侧栏、面包屑、页签都在渲染点调 `t()`。页签标题在语言切换后用 `router.resolve(path).meta.title` 重算，不要持久化翻译结果。
- 语言与主题偏好由 `src/store/preference.ts`（Pinia）统一持有：语言持久化键 `cratestack-locale`、主题键 `cratestack-theme`（`light` / `dark` / `auto`）。切换入口只在 `src/layout/components/Navbar.vue`，页面不要各自实现。
- 深色模式：Element Plus 深色主题靠 `html.dark` + `element-plus/theme-chalk/dark/css-vars.css`（已在 `main.ts` 引入）。本项目的自有配色一律走 `src/styles/index.css` 顶部的 `--app-*` CSS 变量（`--app-shell-bg`、`--app-surface-bg`、`--app-surface-border`、`--app-text-title|body|muted`、`--app-table-head-bg|text`、`--app-menu-active-bg`、`--app-drawer-bg`、`--app-code-bg|text`），`html.dark` 里成对覆盖；**页面与组件禁止再写死颜色**，在模板里用 `text-app-muted` / `bg-app-surface` / `border-app-border` 这类 UnoCSS 语义色，需要 Element Plus 主题色时用 `text-el-primary` 等映射（见 `uno.config.ts` 的 `theme.colors`）。
- 主题在应用挂载前由 `main.ts` 调 `applyTheme(readThemeMode())` 落地，避免深色用户看到白屏闪烁；`auto` 模式通过 `matchMedia('(prefers-color-scheme: dark)')` 跟随系统，监听在 `preference.init()` 里注册。

## 协议约束

- 后端业务枚举一律使用稳定 `int code`；前端只按 `code` 判断，禁止按枚举名称匹配。
- 不同枚举即使 `code` 重叠，也必须使用各自独立的标签映射（`labelOf` / `tagTypeOf` + 独立 Options 常量）。
- 普通接口返回 `ApiResult<T>`，由 `http.ts` 统一解包；分页返回 `PageResult<T>`。
- Cargo 协议接口（`/api/cargo/{registryCode}/**`）不包 `ApiResult`，且 token 是原始 `Authorization` 值而不是 `Bearer`：这类请求必须走 `rawAuthorization` 并设置 `skipErrorMessage`，由页面自行展示错误。
- 下载接口返回二进制流，禁止当作 `ApiResult` 解析；文件名从 `Content-Disposition` 解析。
- 所有请求自动携带 `X-Request-Id`；管理端鉴权优先用 `POST /api/admin/session` 换取的同源 Cookie（`HttpOnly`，`withCredentials: true` 自动携带），未登录但本地存有共享令牌时才退回 `Authorization: Bearer <token>`（`localStorage` 键 `cratestack-admin-token`）。

## 工程约束

- 后端没有 CORS 配置：开发态必须走 `vite` 代理（`VITE_APP_BASE_API=/dev-api` 改写为 `/api`），生产态必须与后端同源反代，禁止直连跨域。
- 大文件必须走分片上传，禁止一次性读入内存：Cargo 离线包用 `chunkUpload.uploadFileInChunks`，rustup 分卷用 `rustupBundle.uploadRustupVolumeInChunks`。两者分片大小都以服务端返回为准（`chunkSize`，来自 `[chunk_upload] default_chunk_size`，默认 64 MiB），前端不做硬编码假设。
- 分片并发与退避重试统一来自 `src/api/uploadRetry.ts`（`DEFAULT_UPLOAD_CONCURRENCY = 3`、`DEFAULT_RETRY_LIMIT = 3`、1s/2s/4s 指数退避），新增加分片能力时复用该模块，不要各写一套。
- 上传会话的断点续传记录统一走 `src/utils/uploadResume.ts`（键前缀 `cratestack-upload-resume:`，作用域按仓库隔离，有效期 `UPLOAD_RESUME_TTL_MS = 24 * 60 * 60 * 1000` 对齐 `[chunk_upload] session_ttl_ms`）。页面在会话创建或恢复后调用 `saveUploadResume`，导入完成后调用 `clearUploadResume`，禁止各自读写 `localStorage`。
- 下载断点续传统一走 `src/api/download.ts` 与 `src/utils/downloadResume.ts`（键前缀 `cratestack-download-resume:`，有效期 `DOWNLOAD_RESUME_TTL_MS = 24 * 60 * 60 * 1000`）：仅 GET 且无请求体的下载可续传，靠 `Range` + `If-Range` 配合 ETag 与总长校验；POST 导出每次生成新包，禁止续传。
- 二进制下载用 `saveDownload({ formData })` 提交 multipart（如本地打包）：`download.ts` 的流式与 Blob 兜底两条路径都必须原样透传 `formData`，且不得手动设置 `Content-Type`（boundary 由浏览器生成，手写会导致服务端解析不到任何文件、返回 400）。
- 版本类下拉的候选项必须来自服务端已有数据：rustup 导出/导入版本取自 `fetchAllRustupSnapshots()` 汇总的已同步快照版本，同步任务的目标版本取自版本目录 `fetchRustupSyncVersionOptions()`（`GET /api/rustup/releases`，只含 `available = true` 的记录）。导出与同步任务侧禁止 `allow-create` 让人手填不存在的版本；只有导入侧允许手填，因为包内版本可能尚未同步到本地。
- 目标平台 / 组件列表的候选项统一来自 `GET /api/rustup/catalog`（`src/api/rustup.ts` 的 `fetchRustupCatalog`，模块内缓存一次 Promise），导出页的平台范围、组件组、压缩格式、提升 channel 也由该端点下发；`RustupTransferPage.vue` 里的 `FALLBACK_*` 常量只作目录不可用时的兜底，禁止在页面里手抄 triple 或新增预设常量。
- 同步任务的「目标平台」统一用 `src/components/PlatformPicker.vue`：候选项来自 `GET /api/rustup/catalog` 的 `platforms`（每项含 `triple/arch/system/environment` 与 `rustupInit` 标记）。
  组件本体是**一个 `el-cascader`（`multiple` + `filterable` + `checkStrictly: false` + `emitPath: false`）**，点击触发条弹出选择面板，而不是把多选框平铺在表单里；`v-model` 直接是 `string[]`（triple 列表），不要在外层再拼接路径。
  面板结构：`#header` 放「常用」快捷项与检索提示；主体是「系统 → 架构 → ABI」三列联动（系统列、架构列行尾显示 `已选/总数`，父节点勾选等于整组级联勾选，ABI 行是叶子），未知系统归入「未知 / 通用」，裸机归入「裸机 (none)」；`#footer` 显示「已选 N 个平台 · 共 N 个候选」并提供清空与完成。
  检索走 `filter-method`：关键字按空白切分、全部命中才保留，匹配范围是 `triple/arch/system/systemLabel/environment/environmentLabel`，因此「linux musl」「wasm」「riscv」都能直接筛出叶子建议项（`#suggestion-item` 里带完整 triple 与「已选」标记）。
  选中结果在触发条内以可关闭标签展示（`TAG_VISIBLE_LIMIT = 3`，超出折叠为可点击的「+N」）；`rustupInit === false` 的叶子带「无 rustup-init」角标。
  **Host 与目标平台是同一份选择**：页面只维护一个 `string[]`，提交时同时写入 `targetTriples` 与 `hostTriples`，禁止再加单值 `target` 字段或独立的「Host 列表」输入项。
  弹层挂在 `body` 下，尺寸与列宽由 `uno.config.ts` 的 `platform-picker-popper` shortcut 统一定义（宽 `960px`、`max-width: calc(100vw - 32px)`、`<1024px` 收窄为视口宽减 32px、系统列 `262px` / 架构列 `234px` / ABI 列自适应、列表高 `400px`）。页面不要另行覆盖这些样式。
- 导出页的「平台范围」同样复用 `PlatformPicker`：仅在「指定版本」模式下可用（`mode !== 2` 时传 `disabled`），勾选结果写入每个 `versionSelections[].hostTriples`；服务端只接受具体 triple，`catalog.platformGroups` 只是前端快捷勾选用的分组视图。
- `rustupInit === false` 的平台不提供 `rustup-init`，只参与文件过滤，update-root 预缓存会自动跳过；页面用标签标注即可，不要在前端自行过滤掉这些平台。
- 版本目录的候选列表按需加载：页面首次打开对话框时调用一次并缓存到页面内（如 `versionsLoaded` 标志），不要在每次开对话框时重复请求上百条记录。
- 轮询统一使用 `window.setInterval` + `onBeforeUnmount` 清理，禁止遗留定时器。
- 长时间运行的操作必须给出进度或状态反馈，失败必须展示后端 `ProblemDetail` 的错误码与 `requestId`：页面用 `src/api/http.ts` 的 `extractProblem(error)` 取 `{code, requestId, message}` 并渲染在结果区，全局拦截器只负责弹短提示。
- 后端只下发稳定键、不下发展示文案的字段（如权限目录的 `categoryCode`、权限 `name`），页面必须按 code 走语言包渲染（`system.roles.permission.<code>.name|desc`、`system.roles.category.<key>`），不要退回显示英文标识当作文案。
- 角色的权限分配用 `el-tree` 两层勾选树（参考若依的角色权限对话框）：父节点是 `categoryCode` 分组（合成 key `group:<categoryCode>`），叶子是权限 `code`（key 用 `String(code)`），`show-checkbox` + `node-key="key"`，提交时只取 `getCheckedKeys(true)` 的叶子还原成 `number[]`。顶部三个开关对齐若依：展开全部、全选、父子联动；关闭父子联动时用 `props.class` 给分组节点加 `is-group-static` 并隐藏其勾选框（不要用 `props.disabled`，那会把已勾选态变灰）。`super_admin` 用 `props.disabled` 整棵树禁用。
- 树形勾选写回的时机：`el-tree` 的 `check` 事件在 store 更新之后触发，handler 里直接读 `getCheckedKeys(true)` 即可；用代码回填勾选必须 `await nextTick()` 两次后调 `setCheckedKeys`，否则 `store` 尚未就绪。
- 数据库里的用户数据（如 `admin_role.name/description`）由后端用中文播种时，展示层按「值仍等于默认值才本地化」处理：默认值从 `src/i18n` 的 `messageIn('zh-CN', key)` 取，统一走 `src/utils/adminRoleLabel.ts` 的 `roleNameOf` / `roleDescriptionOf`，禁止在页面里重复实现或直接翻译用户改过的名字。
- 服务端下发的能力布尔值（如本地扫描的 `storageRootExists` / `hasCargoDir` / `hasRustupDir`）必须用于按钮的 `:disabled` 与前置说明，不要让用户先撞一次 4xx 才知道条件不满足。

## 访问级别与菜单过滤

- 后端按「路径 + 方法」把每个接口归到四级访问级别：`0` 匿名、`1` 只读、`2` 运维、`3` 超级用户（定义在 `crates/cratestack-common/src/auth.rs`）。
- 前端对应常量在 `src/store/session.ts`：`LEVEL_ANONYMOUS`、`LEVEL_VIEWER`、`LEVEL_OPERATOR`、`LEVEL_SUPER_ADMIN`；`session.effectiveLevel` 在认证关闭时按超级用户处理。
- 路由必须在 `meta.level` 声明进入该页面所需级别，`router.beforeEach` 会拦下不足的访问并跳转 `/system/session?redirect=<原路径>`。
- 侧栏菜单由 `filterMenu(menuItems, session.effectiveLevel)` 裁剪，不要在组件里手写可见性判断。
- 新增页面时同时给出 `meta.level`：纯查询页用只读（`LEVEL_VIEWER`），写操作页用运维，配置与导入导出用超级用户。

## UnoCSS 约定

- 样式唯一入口是 `web/uno.config.ts`：新增外观先加 `shortcuts`，页面模板里直接用类名。
- **禁止新建 `.scss` / `.css` 文件，禁止在 `.vue` 里写 `<style>` / `<style scoped>`**；`src/styles/index.css` 只保留主题令牌、基础 reset 与 Element Plus 全局覆盖，不再追加其它规则。项目已移除 `sass` 依赖，不要再用 SCSS 语法。
- 颜色只能引用 `theme.colors` 里的语义色（`text-app-muted`、`bg-app-surface`、`border-app-border`、`text-el-primary` 等），它们全部映射到 `--app-*` / `--el-*` CSS 变量，因此深色模式自动生效；禁止写 `#fff`、`rgb(...)` 等字面色值。
- 间距固定 4px 刻度，布局间距只使用 4/8/12/16/20/24px（`gap-1/2/3/4/5/6`、`p-*`、`m-*`），禁止 `0.5`/`1.5`/`2.5`/`3.5`/`4.5` 这类随手档位；表单行与 `form-actions` 间距统一 12/16px。圆角只保留三档：`rounded-sm` = 6px（小标签）、`rounded` / `rounded-md` = 8px（按钮、输入框）、`rounded-lg` = 12px（卡片、弹窗）；Element Plus 圆角令牌由 `index.css` 的 `--el-border-radius-*` / `--el-card-border-radius` 统一提供。阴影 `shadow-sm|md|lg` 对应 `--app-shadow-*`。
- 指标区统一用 `metric-card`（`bg-app-subtle`，无独立边框与阴影），不要在 `page-card` 内再叠一层卡片；表格操作列统一用 `<div class="row-actions">` 包裹（`inline-flex gap-1`），超过 2 个次操作折叠到「更多」，删除操作直出 `link type="danger"` 并二次确认；操作列按 `:fixed="appStore.mobile ? false : 'right'"` 动态固定，宽 120–200px。
- 表单校验错误就近展示：优先用 `rules` 或字段 `:error` 在表单项下方提示；跨字段提交校验用 `formError` 加 `el-alert`；禁用按钮必须通过 `title` 或辅助文字说明原因；纯图标按钮移动端热区不小于 44×44px，桌面可用 32×32 视觉尺寸。
- **禁止在模板里写静态 `style="..."`**：控件宽度用 `w-full` / `w-[220px]` / `max-w-[420px]`，间距用 `mt-3` / `mb-3` / `ml-0`，弹性布局用 `flex-1`。只有运行时才能算出的值（如右键菜单的 `left` / `top` 坐标）才允许用 `:style` 动态绑定，且必须与 UnoCSS 类名混用而不是替代它。
- 覆盖 Element Plus 内部结构用任意变体，**双下划线必须写成四个反斜杠**：`[&_.el-card\\_\\_header]:px-4`（TS 源码里 4 个反斜杠，编译后 2 个）。写成 `__` 会被当成空格，生成无效选择器。
- 不要用 `file-` 开头的 shortcut 名：UnoCSS 会把它解析成 `file:` 变体，生成 `::file-selector-button` 伪元素。已有 `filepicker` / `filepicker-input` / `filepicker-summary` 为正确写法。
- `transition-[margin-left]` 不被识别，过渡属性里带连字符的属性名要写成 `transition-[margin]` 之类可匹配的形式，或直接加 `transition-all`。
- Vue 过渡类（`fade-transform-*`）由运行时拼装，必须同时写进 `safelist` 与 `shortcuts`，否则会被摇掉。

## 已知工具链陷阱

- `vue-tsc` 在模板属性值中出现字面量 `//` 时会把 `ref` 误判为已解包，导致整块模板的 `v-model` 报 `Property 'value' does not exist`。URL 等含 `//` 的字面量必须在 `<script setup>` 中定义常量再绑定。
- 本机 npm 全局缓存可能只读，安装依赖时使用 `--cache <仓库内 tmp 目录>`。
- 改动 `uno.config.ts` 后必须重新 `npm run build`：shortcuts 是构建期生成的，dev server 热更新对配置变更不可靠。
- `npm run check:styles`（`scripts/check-web-styles.mjs`）会拦截 `<style>` 块、额外样式文件、模板里的字面色值以及静态 `style="..."` 属性，CI 已接入，本地提交前建议先跑一次。

## 验证要求

- 类型检查：`npx vue-tsc --noEmit` 必须 0 错误。
- 构建：`npm run build` 必须成功。
- 页面改动后需在真实后端联调确认数据回填，禁止只依赖类型检查。
