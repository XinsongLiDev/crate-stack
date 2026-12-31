# ADR 0013：rustup 按版本解析平台目录与单一平台选择器

本文档回答什么：rustup 同步任务为何从全局平台候选改为按目标版本解析平台目录、服务端如何校验范围，以及前端为何保留单一平台选择器并自动区分主机与目标角色。

- 状态：已采纳 | 日期：2026-12-20

## 背景

rustup 同步任务与快照补拉原本使用全局 `GET /api/rustup/catalog` 提供的平台候选；该目录汇总全部快照矩阵（矩阵为空时回落到内置平台白名单），不区分目标版本。用户可以选择目标版本实际不存在的平台或不包含的组件，任务在规划阶段才发现范围为空；同时 Web 的 `PlatformPicker` 只有一份选择，提交时把同一份 triple 同时写入 `hostTriples` 与 `targetTriples`，丢掉了主机平台与交叉目标平台的区别。

## 决策

1. **版本化平台目录端点**：`GET /api/rustup/versions/{version}/platforms`，按版本返回 `hostPlatforms`、`targetPlatforms` 与每个平台的可用 `components`。解析顺序固定为：已有快照的可用包文件 → 本地 `rustup/dist-cache/dist` manifest 缓存 → 按 rustup 代理拉取上游 manifest；上游 manifest 按「manifest 路径 + 代理签名」在进程内缓存，TTL 取 `[proxy.cache].rustup_manifest_ttl_ms`。
2. **服务端校验同步范围**：`mode = 2`（SELECTED）创建同步任务、快照补拉预检/补拉/缓存补齐均按目标版本校验主机平台、目标平台与组件，不支持或不被包含时返回 `40003`（400）；范围为空同样返回 `40003`。`mode = 1`（METADATA）和 `mode = 3`（FULL）不校验平台范围；`*` 在平台维度视为通配符，跳过平台校验但组件仍校验。
3. **规划错误可读**：SELECTED 范围过滤后无可用文件由 `40006`（Cargo 导出 registry 数量超限，语义不符）改为 `40003`（400，同步范围不能为空）。
4. **前端单一平台选择器 F1**：保留一个 `PlatformPicker`，候选项来自版本化目录并带 `hostAvailable` / `targetAvailable` 角色；具备主机角色的 triple 自动同时计入 `hostTriples` 与 `targetTriples`，仅交叉目标角色只计入 `targetTriples`，不再要求重复选择同一平台。切换版本时重新加载目录并移除不可用平台；目录加载失败或未就绪时阻止提交；`mode = 3`（FULL）禁用平台选择器；补拉回填分别保留 host/target 语义并去重展示。

## 影响

- 新增 1 条路径、1 个操作与 2 个组件 schema（`RustupVersionPlatformsView`、`RustupVersionPlatformView`）；`GET /api/rustup/catalog` 保持原样，继续作为导出页、全局候选目录与兜底来源。
- 版本化目录解析在快照未覆盖该版本时会访问上游代理；纯离线部署应确保已有快照或本地 manifest 缓存。
- 前端平台角色合并/拆分与提交体组装抽取到 `web/src/views/rustup/syncTaskCreateForm.ts`（`fallbackPlatform`、`buildVersionPlatformOptions`、`buildPlatformScope`、`isTargetOnlySelection`、`sameComponentSet`、`buildSupplementRequest`、`buildCreateRequest`），由 `web/src/views/rustup/syncTaskCreateForm.test.ts` 覆盖；对话框组件只持有界面状态并调用这些纯函数，避免模板与平台角色规则重复。
