# Web 管理端布局优化与五维评审记录

## 本文档回答什么

本文档记录 Web 管理端布局优化范围、提交清单、五维评审结论、验证证据与待关闭事项，供后续迭代复核和回溯。2026-12-21 第一轮记录保留在后半部分，2026-12-22 按 FastapiAdmin / CRMEB / 通用中后台五维规范完成的第二轮复核见《2026-12-22 第二轮评审》。

## 2026-12-21 第一轮评审结论

- 评审日期：2026-12-21。
- 总体结论：**通过**。阻断项 0 项，非阻断项 3 项，均明确责任人与关闭时点。
- 评审范围：`web/` 管理端 27 个路由页面，覆盖桌面 1440px 至移动端 320px 共 10 个宽度、浅色与深色主题。
- 记录人：前端研发（AI 协作）；复核人：项目维护者；下一次复核时点：**2027-03-21**，或下一次跨页布局改动前（以先到者为准）。

### 第一轮提交批次

| 提交 | 内容 |
| --- | --- |
| `17c188f` | 移动端外壳与公共布局间距 |
| `f1649fa` | Rustup 导入导出操作流程 |
| `32172f6` | rustup 缓存、任务、快照操作收拢 |
| `14f0eed` | Cargo 导入导出与打包操作 |
| `7a3146f` | 运维中心任务与本地扫描布局 |
| `dc21e19` | Cargo 协议页交互布局 |
| `6fa3ce1` | 版本索引与通道指针页面 |
| `0f552de` | 制品、用户与接口文档页面 |
| `e883e0a` | 客户端接入与版本目录页面 |
| `0fff913` | 仓库与代理配置页面 |
| `c368dd3` | 环境、会话与运行日志页面 |
| `e9f149a` | 系统监控与权限页面 |
| `c8b2638` | 事件订阅页面 |
| `005a975` | 深浅主题语义色无障碍对比度 |
| `8d9470d` | 折叠面板键盘焦点轮廓 |
| `be794b9` | 页面标题层级与语义结构 |

所有页面统一为「单个 `PanelHeading` + `el-tabs.page-tabs` 分区 + `section-bar` / `query-form` / `form-actions` / `result-block`」结构；行内高频操作收敛为 1 个主操作 + 「更多」下拉；弹窗与抽屉在移动端改为 92% 宽度或 100% 宽度。

## 2026-12-21 第一轮五维评审

### 1. 视觉一致性

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| 栅格与对齐 | 卡片、表单、列表左对齐；布局使用 Flex/Grid | 通过 | 各批次 1440/768/375 截图，`tmp/layout-review/after-b1` 至 `after-b13` | 前端研发 |
| 间距阶梯 | 4/8/12/16/24/32 为主；`section-bar` 与 `PanelHeading` 间距 16px，`form-actions` 12px，`result-block` 16px | 通过 | `web/uno.config.ts` 的 `panel-heading`、`section-bar`、`form-actions`、`result-block`；`web/AGENTS.md` 已同步 | 前端研发 |
| 操作层级 | 每页同屏主操作明确；`toolbar-actions` 主按钮最多 1 个 + 次按钮 1 个；其余进入下拉 | 通过 | 各页面 `el-dropdown` 与 split-button 截图（如 `after-b4/cargo-*`、`after-b7/channels-promote-*`） | 前端研发 |
| 移动端间距 | 单列全宽控件；页面左右留白 12px；对话框左右距屏幕 ≥16px | 通过 | `tmp/cdp-b5-interact.mjs`：375 新建同步对话框宽 343、left=16；`tmp/cdp-b7-check.mjs`：提升对话框 375 宽 343、left=16 | 前端研发 |
| 字号梯度 | 页面标题、分区标题、正文、辅助说明层级稳定；不靠压缩字号塞内容 | 通过 | 标题语义修复后 `PanelHeading` 唯一 H1、区块 H2；各页面截图 | 前端研发 |

### 2. 响应式与断点

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| 中间宽度 | 不只检查 1440/375；逐步缩窄到 1024、900、768、720、640、480 | 通过 | `tmp/layout-review/after-b13/final-responsive.json`：27 路由×10 宽度（1440/1280/1024/900/768/720/640/480/375/320）共 270 组合，横向溢出 0 | 前端研发 |
| 最先出问题的中间宽度 | 记录并修复 | 已修复 | 768：Rustup 导入导出工具栏按钮拥挤、快照固定操作列遮挡；375/320：Cargo 协议内联表单溢出、表单标签右对齐；均已回归截图 | 前端研发 |
| 表格滚动 | 页面整体无横向滚动，表格自身区域滚动 | 通过 | 270 组合 `documentElement.scrollWidth === clientWidth`；表格使用动态 fixed 列，移动端关闭 fixed | 前端研发 |
| 窄屏控件 | 无裁切、无操作挤出、无卡片压扁 | 通过 | 375/320 全路由截图与 `tmp/cdp-mobile-audit.mjs`；`index.css` 窄屏内联表单单列修复 | 前端研发 |
| 阅读顺序 | 移动端单列重新组织而非简单堆叠；菜单/弹窗可达 | 通过 | 侧栏抽屉关闭后焦点回到触发按钮；tabs 在 <640px 改用 select（`RustupClientPage`、`CargoProtocolDebugCard`） | 前端研发 |
| 200% 缩放 | 文字放大后内容与操作不丢失 | 通过（等价宽度检查） | 720px 宽度纳入 270 组合审计，无横向溢出；图表/表格保留自身滚动 | 前端研发 |

### 3. 可访问性

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| 对比度（浅色） | 正文 ≥4.5:1，大号文字与焦点 ≥3:1 | 通过 | `tmp/cdp-contrast-audit2.mjs`：54 组合仅剩 `.logo-mark` 渐变背景误报；语义色对比度：primary #2563eb 5.17、success #15803d 5.02、warning #b45309 5.02、danger #b91c1c 6.47、info #475569 7.58、次要文字 #6b7280 4.83（白底） | 前端研发 |
| 对比度（深色） | 同上 | 通过 | `tmp/cdp-contrast-dark.mjs`：27 路由 issues=0；深色语义色在 #0f172a 上：primary #60a5fa 7.02、success #4ade80 10.25、warning #fbbf24 10.69、danger #f87171 6.45、info #94a3b8 6.96 | 前端研发 |
| 键盘遍历 | Tab 按视觉顺序遍历，焦点可见 | 通过 | `tmp/cdp-final-keyboard.mjs`：5 路由 33–36 个停靠点，bad=0；`8d9470d` 补充 `.el-collapse-item__header:focus-visible` | 前端研发 |
| 键盘交互 | tabs、下拉、展开可键盘操作 | 通过 | `tmp/cdp-keyboard-interact.mjs`：ArrowRight 切换 page tabs；/config/proxies 回车打开「更多」下拉 | 前端研发 |
| 状态不只靠颜色 | 状态/错误有文字或图标 | 通过 | 标签文案与 alert 图标、错误码/requestId 展示 | 前端研发 |
| 标题语义 | 从 H1 开始、不跳级、无空标题 | 通过 | `tmp/cdp-heading-audit.mjs`：27 路由均为唯一 H1 + H2 区块标题；`be794b9` 统一修正 | 前端研发 |
| 文案国际化 | 中英文键集合一致 | 通过 | `npm run check:i18n`：zh-CN/en-US 各 1828 键 | 前端研发 |

### 4. 性能稳定性

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| CLS | ≤0.1 | 通过 | 生产预览 8096：`tmp/layout-review/after-b13/perf-audit-preview.json`，最大 0.0807（/dashboard 1440），其余 ≤0.0597；375 宽最大 0 | 前端研发 |
| LCP | ≤2.5s（本地基线） | 通过 | 同一报告：最大 224ms（/rustup/cache 1440），/dashboard 208ms，其余 ≤152ms | 前端研发 |
| 首屏遮挡 | 主视觉/主标题不被浮层遮挡 | 通过 | 各路由 1440/375 截图无遮挡；抽屉/对话框按需打开 | 前端研发 |
| 页面高度 | 随内容自然增长，不裁关键信息 | 通过 | 表格自身滚动，页面纵向自然滚动；270 组合审计无横向溢出 | 前端研发 |

说明：开发服务 8095 上 /dashboard CLS 曾测得 0.100178，原因是 dev 模式 CSS 注入时序导致 `el-descriptions` 列数切换；生产预览构建为 0.0807，已达标，作为非阻断项跟踪。

### 5. 评审流程门禁

| 环节 | 责任角色 | 时点 | 结论 |
| --- | --- | --- | --- |
| 布局评审（原型/现状截图分析） | 前端研发 + 产品需求方 | 开发前 | 通过：逐页截图并列出问题清单 |
| 实现与自检 | 前端研发 | 每批次 | 通过：每批执行 typecheck/build/test/check:styles/check:i18n |
| 响应式/可访问性/性能验证 | 前端研发（自动化脚本） | 每批完成后 | 通过：270 组合、浅/深对比度、键盘遍历、CLS/LCP 报告 |
| 最终复核归档 | 项目维护者 | 2026-12-21 | 通过：本记录归档；待维护者签认复核人栏 |

阻断项定义（关键任务无法走通、核心业务规则缺失、权限可见性错误、关键异常态缺失、技术依赖未确认）：本次检查未发现阻断项。

## 2026-12-21 第一轮非阻断项与关闭计划

| 事项 | 影响 | 责任人 | 关闭时点 |
| --- | --- | --- | --- |
| Cargo 用户页的行菜单/详情抽屉缺少真实数据点测（当前本地库无 Cargo 用户） | 交互路径未在真实数据下走通 | 测试/前端研发 | 2027-01-15 或下次导入 Cargo 用户测试数据时 |
| Rustup 缓存页 1440 宽下表格列总宽仍超过容器，固定操作列会遮住右侧列，需表格内部横向滚动 | 信息需横向滚动查看，不影响页面整体 | 前端研发 | 2027-01-31 的下一轮表格列宽评估 |
| 开发模式 /dashboard CLS 0.100178 略超 0.1（生产预览 0.0807 达标） | 仅影响 dev 环境观测 | 前端研发 | 2027-01-15；若生产复现则升级为阻断项 |

## 2026-12-22 第二轮评审（FastapiAdmin / CRMEB 五维规范）

### 结论

- 评审日期：2026-12-22。
- 规范来源：FastapiAdmin / CRMEB / 通用中后台设计评审清单（五维：视觉一致性、响应式与断点、可访问性、性能稳定性、评审流程门禁）。
- 评审范围：`web/` 管理端 27 个路由页面，桌面 1440px 至移动端 320px，浅色与深色主题。
- 总体结论：**通过**。P0 阻断项 0 项；P1、P2 项已落地，仅保留既有 3 项非阻断观察项。
- 记录人：前端研发（AI 协作）；复核人：项目维护者；下一次复核时点：**2027-03-21**，或下一次跨页布局改动前（以先到者为准）。

### 第二轮提交批次

| 提交 | 内容 |
| --- | --- |
| `986492e` | 统一间距圆角与全局表单布局令牌 |
| `53965a4` | 统一表格操作列布局与危险操作 |
| `54f9f32` | 补充禁用原因与表单弹窗防误关 |
| `2133a09` | 表单校验错误就近展示并保留输入 |
| `9696360` | 将剩余表单校验错误就近展示 |
| `329b1c7` | 统一标签圆角与指标区视觉层级 |

技术分工固定为：Element Plus 管组件外观、交互状态与可访问性基础；UnoCSS（`presetAttributify` + `presetWind3`）管布局、间距与响应式；CSS 变量与 UnoCSS theme 单点定义令牌；业务页面不写裸色值、不用 UnoCSS 改组件内部 padding 或高度，Element Plus 只通过 `--el-*` 变量覆盖。

### P0 阻断项清单

| 检查项 | 通过标准 | 结论 | 证据（截图 / DOM / computed style） | 负责人 |
| --- | --- | --- | --- | --- |
| 根容器与卡片层级 | 页面根容器 `p-4`（16px）、`gap-4`、`flex flex-col`；无卡片套卡片、无双边框阴影 | 通过 | `tmp/layout-review/after-b13/batchf-final.json`：`.app-main` padding 16px，`.page-container` flex gap 16px；27 路由审计每页仅 1 个 `.page-card`、无嵌套 `.el-card`；`.metric-card` 已改 `bg-app-subtle`，computed shadow=none | 前端研发 |
| 右侧内容区防横向滚动 | `main-container` / `layout-header` / `app-main` 设 `min-width:0`，页面整体无横向滚动 | 通过 | `web/uno.config.ts` 中上述类含 `min-w-0`；`tmp/layout-review/after-b13/batchf-responsive.json`：27 路由 × 4 宽度（1440/768/375/320）共 108 组合横向溢出 0；`batchf-responsive-full.json` 复跑 10 宽度 270 组合 | 前端研发 |
| 主从区布局 | 左右独立卡片间距 16px，≤1024px 上下堆叠 | 通过（不适用） | 当前 27 个路由无固定左右主从并排工作区；详情/编辑统一用抽屉或对话框，`.page-container` 为 `flex-col gap-4`，1024px 以下自然堆叠 | 前端研发 |
| 主操作与危险操作 | 每区域一个 solid primary；危险操作 `type="danger"` 且二次确认；标题、主按钮、状态标签视觉可区分 | 通过 | `section-bar` 的 `.toolbar-actions` 最多 1 主按钮 + 1 次按钮；`form-actions` 为 primary + 重置；删除操作均为 `danger` 并经 `ElMessageBox.confirm`；截图见 `after-b13/batchb/*`、`final-dashboard-1440.png` | 前端研发 |
| 并排按钮间距 | 父容器 `inline-flex items-center gap-2` 且取消 Element Plus 相邻按钮 `margin-left` | 通过 | `web/src/styles/index.css:290` `.el-button + .el-button { margin-left: 0; }`；`toolbar-actions` / `form-actions` 为 `gap-2`（8px）；`row-actions` 为 `inline-flex gap-1`（4px） | 前端研发 |
| 按钮全状态与禁用原因 | default / hover / active / focus-visible / disabled / loading 全覆盖；禁用态有 tooltip 或辅助文字；loading 防重复点击 | 通过 | 批 C `54f9f32` 为禁用按钮补 tooltip/辅助说明；表单校验改字段级错误；按钮 loading 由 Element Plus `is-loading` + 禁用态保证，实测见 `final-session-login-submitting-1440.png` | 前端研发 |
| 表格操作列 | 默认 `fixed="right"`，内部 `inline-flex gap-1`；超过 2 个次操作折叠更多；删除永远单独可见且 `danger`；同页操作列宽统一 | 通过 | 批 B `53965a4` 覆盖 23 处操作列：`row-actions` 包裹、动态 `:fixed="appStore.mobile ? false : 'right'"`、`width` 120–200；删除 `link type="danger"` 直出并二次确认；DOM 审计 `tmp/cdp-batchb-check.mjs` 无换行/溢出 | 前端研发 |
| 输入框与按钮齐平 / 焦点 | 同表单行像素级齐平（32 / 24 / 40）；边框与 focus ring 对比度 ≥3:1 | 通过 | computed：按钮 32px、圆角 8px；输入框 32px、圆角 8px；`index.css` 统一 `.el-button:focus-visible` / `.el-dropdown-menu__item:focus-visible` 为 2px primary 轮廓、offset 2px；`batchf-final.json` | 前端研发 |
| 表单行距与 label | `el-form-item` 行距 16px；`label-width="auto"`，长 label 换行不挤压输入框 | 通过 | `index.css` `.el-form-item { --el-form-item-margin-bottom: 16px; }`；`query-form` 的 `.el-form-item` mb-4；页面统一 `label-width="auto"`；computed 实测 16px | 前端研发 |
| 错误就近展示与输入保留 | 字段错误靠近字段；提交失败保留已输入内容并提供恢复路径 | 通过 | 批 D `2133a09` 为提升快照、同步任务、用户密码、Webhook secret、会话登录、代理发现表单补 rules/字段 error；批 E `9696360` 为导入导出与协议调试补 `formError` 字段与 `el-alert`；截图 `after-b13/batchd/*-error-1440.png`、`after-b13/batche-*-error-1440.png` | 前端研发 |

### P1 检查项清单

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| 间距档位 | 只使用 4 / 8 / 12 / 16 / 20 / 24px（Uno `gap-1/2/3/4/5/6`、`p-*`、`m-*`）；禁止 `0.5/1.5/2.5/3.5/4.5` 随手值 | 通过 | `web/uno.config.ts` `theme.spacing` 已删除上述随手档位；批 A 模板修正 `mt-2.5` → `mt-3`；`web/AGENTS.md` 已同步 | 前端研发 |
| 圆角 | 按钮/输入框 8px，小标签 6px，卡片/弹窗 12px，不超过 12px | 通过 | `index.css` `--app-radius-small:6px` / `--app-radius-control:8px` / `--app-radius-card:12px`；批 F 为 `.el-tag` 覆盖 `--el-tag-border-radius: var(--app-radius-small)`；computed 实测 tag 6px、按钮/输入 8px、卡片 12px | 前端研发 |
| 字号与行高 | 正文 14px、紧凑 13px、辅助 12px；中文行高 1.5–1.6；不靠缩字号塞容器 | 通过 | `index.css` `body { line-height: 1.5; }`；页面对应字号类与截图；`batchf-final.json` 实测正文行高与辅助字号 | 前端研发 |
| 颜色与主题对比度 | 业务页面只用语义 token，无裸 hex；浅/深色正文对比度 ≥4.5:1，图标/大字 ≥3:1 | 通过 | 批 `005a975` 统一深浅语义色；`tmp/layout-review/after-b13/contrast-audit.json`：54 组合仅剩 `.logo-mark` 渐变背景误报；`contrast-audit-dark.json` 无问题；批 F 新增 `--app-surface-subtle` 成对定义 | 前端研发 |
| 异常态落点 | 空态、错误态、加载态、无权限态均有页面落点，不静默失败 | 通过 | 页面使用 `el-empty`、`el-alert`、`v-loading`；路由 `meta.level` + `router.beforeEach` 拦截无权限并跳转登录页；空态截图 `webhooks-1440.png`、加载态 `final-session-login-submitting-1440.png` | 前端研发 |
| 表格文本列 | 文本列使用 `show-overflow-tooltip` 或 `min-width`，不撑破容器 | 通过 | 各列表页列宽收紧并在移动端关闭 fixed；`batchf-responsive.json` 与 `batchb-check.json` 无单元格溢出；1440 下主要列表列宽完整展示 | 前端研发 |

### P2 检查项清单

| 检查项 | 通过标准 | 结论 | 证据 | 负责人 |
| --- | --- | --- | --- | --- |
| 同状态一致性 | 全站同状态同色同文案，组件状态矩阵一致 | 通过 | 语义色集中由 `--el-*` / `--app-*` 单点提供；标签统一 6px 圆角；`el-empty` / `el-alert` / `el-loading` 使用一致 | 前端研发 |
| 纯图标按钮热区 | 移动端 ≥44×44px（桌面 32×32 视觉 + 透明扩展） | 通过 | `tmp/cdp-batchf-icon.mjs` / `batchf-final.json`：375 下导航栏切换、更多、用户菜单 44×44；标签关闭视觉 32 + `before` 伪元素扩展 44；桌面图标 32×32 | 前端研发 |
| 异步反馈 | 异步操作有 loading；成功同时体现在任务对象与结果区 | 通过 | 表格 `v-loading`、按钮 `is-loading`；导出/导入操作刷新任务或结果描述；批 E 错误保留输入并可再次提交 | 前端研发 |
| 弹窗/抽屉关闭路径 | X / ESC / 遮罩至少满足项目约定；关闭不丢已填内容 | 通过 | 批 C `54f9f32` 为表单弹窗关闭误触与恢复路径补充约束；移动端对话框 `max-width: calc(100vw - 32px)`、抽屉 100% 宽 | 前端研发 |

### 组件状态矩阵

| 组件 | 默认 | 空 / 加载 | 字段错误 | 提交中 | 失败与恢复路径 |
| --- | --- | --- | --- | --- | --- |
| `el-button` | 32px 高、8px 圆角、默认/主/危险语义色 | 表格加载时保留占位；按钮 `loading` 为 `is-loading` | — | `disabled` + spinner，防重复点击 | 提交失败后恢复可点击，保留已填内容 |
| `el-form` / `el-form-item` | `label-width="auto"`，行距 16px | 输入控件 32px，高宽对齐 | 红色边框 + 字段下方错误文案，靠近字段 | 提交按钮 loading，字段保持可读 | 不清空表单；修正字段后 error 清除可重试 |
| `el-table` | 行操作 1 主 + 更多；操作列动态 fixed | 无数据时显示 `el-empty`；加载时 `v-loading` | — | 操作按钮 loading / 禁用 | 失败保留当前列表，提示错误后可刷新重试 |
| `el-dialog` / `el-drawer` | 移动端 92% / 100% 宽度，圆角 12px | 空数据时内部 empty；内容区 loading | 表单校验就地提示 | 确认按钮 loading，禁止重复提交 | 关闭路径具备 X / ESC / 遮罩；失败不丢输入 |
| `el-alert` / `ElMessage` | 语义色 + 图标 + 文案，不单靠颜色 | 长文本可换行，不裁切 | 字段级替代全局 toast 优先 | — | 展示错误信息并可修改后重新提交 |

### 五状态评审材料

| 状态 | 证据文件（`tmp/layout-review/after-b13/`） |
| --- | --- |
| 默认成功 | `final-dashboard-1440.png`、`final-dashboard-375.png`、`final-dashboard-dark-1440.png`、`final-cache-1440.png`、`final-cache-375.png`、`final-rustup-transfer-375.png` |
| 空 / 加载 | `webhooks-1440.png`、`webhooks-375.png`（无数据空态）；`final-session-login-submitting-1440.png`（按钮 `.is-loading` + disabled）；表格 `v-loading` 代码审计 |
| 字段错误 | `batchd/session-login-error-1440.png`、`batchd/snapshots-promote-error-1440.png`、`batchd/jobs-sync-error-1440.png`、`batchd/users-reset-error-1440.png`、`batche-cargo-import-empty-1440.png`、`batche-protocol-debug-error-1440.png` |
| 提交中 | `final-session-login-submitting-1440.png`：登录按钮 class 含 `is-loading` 且 `disabled=true` |
| 失败 | `final-session-login-failure-1440.png`（模拟后端 401，保留输入并可重试）；`batche-protocol-debug-error-1440.png` |

说明：上述证据文件为本地评审归档，按仓库约定不提交到版本控制；可通过 `tmp/cdp-batchf-final.mjs`、`tmp/cdp-batchf-states.mjs`、`tmp/cdp-batchf-audit.mjs` 复现。

### 评审流程门禁

| 环节 | 责任角色 | 时点 | 结论与证据 |
| --- | --- | --- | --- |
| 规范对照与现状审计 | 前端研发 + 产品需求方 | 开发前 | 通过：`tmp/cdp-batchf-audit.mjs` 遍历 27 路由，记录每页卡片嵌套、标签圆角、指标卡边框阴影、按钮/输入框尺寸与图标热区问题 |
| 分批实现与工程自检 | 前端研发 | 每批次 | 通过：A–F 每批执行 `npm run typecheck && npm run build && npm run test && npm run check:styles && npm run check:i18n`；vitest 22 项通过，i18n 1855 键一致 |
| 响应式 / 可访问性 / 性能验证 | 前端研发 + 测试 | 每批完成后 | 通过：`batchf-responsive.json` 108 组合横向溢出 0；`batchf-responsive-full.json` 10 宽度 270 组合；浅/深对比度报告；`final-keyboard.json` bad=0；生产预览 `perf-audit-preview.json` CLS ≤0.0807、LCP ≤224ms |
| 最终复核归档 | 项目维护者 | 2026-12-22 | 通过：本记录归档；复核人栏待项目维护者签认；下一次复核 2027-03-21 或下一次跨页布局改动前 |

阻断项判定标准（关键任务无法走通、核心业务规则缺失、权限可见性错误、关键异常态缺失、技术依赖未确认）：本轮未发现阻断项。

### 第二轮非阻断项

| 事项 | 影响 | 责任人 | 关闭时点 |
| --- | --- | --- | --- |
| Cargo 用户页行菜单/详情抽屉缺少真实数据点测（本地库无 Cargo 用户） | 交互路径未在真实数据下走通 | 测试 / 前端研发 | 2027-01-15 或下次导入 Cargo 用户测试数据时 |
| Rustup 缓存页 1440 宽下表格列总宽超过容器，固定操作列会遮住右侧列，需要表格内部横向滚动 | 信息需横向滚动查看，不影响页面整体 | 前端研发 | 2027-01-31 的下一轮表格列宽评估 |
| 开发模式 /dashboard CLS 0.100178 略超 0.1（生产预览 0.0807 达标） | 仅影响 dev 环境观测 | 前端研发 | 2027-01-15；若生产复现则升级为阻断项 |

## 稳定验证命令

```bash
cd web
npm run typecheck
npm run build
npm run test
npm run check:styles
npm run check:i18n
```

本地证据目录为 `tmp/layout-review/`（截图、对比度报告、键盘遍历、响应式与性能 JSON），按仓库约定不纳入版本控制；截图与脚本仅作为本次评审的本地归档。
