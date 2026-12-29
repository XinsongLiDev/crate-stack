# 0012 Rustup 快照补拉、缓存补齐与显式范围模型

本文档回答什么：rustup 快照完成后如何在不扩大版本、不覆盖既有选择范围的前提下追加组件、补齐缺失缓存，以及为什么引入独立快照范围表与缓存状态判定。

- 状态：已采纳
- 日期：2026-12-20
- 关联：`docs/protocols/api.md`、`docs/architecture/data-model.md`

## 背景

同步任务完成后，既有补拉入口只绑定源同步任务（`POST /api/rustup/sync-tasks/{task_id}/supplement`）。冷启动拉取、按所选组件拉取以及仓库包导入生成的快照没有可用的源任务，完成后无法继续追加其他组件，也无法只补缺失缓存。另一方面，快照范围原来隐含在 `rustup_package_file.selected` 中，规划任务会先清空全部 `selected` 再写新集合，并发补拉会互相覆盖范围；缓存是否已命中也没有统一判定，无法在快照详情或缓存页直接查看。

## 决策

1. **引入显式快照范围表 `rustup_snapshot_scope`**。每个快照一行，保存 `sync_mode`、`host_triples`、`target_triples`、`components`、`include_rustup` 与 `last_task_id`。新表作为范围合并的权威输入，`selected` 仅保留为已规划文件标记；合并逻辑只做集合并集与模式升级（FULL 保持 FULL，非 FULL 可升级为 FULL），不把 `selected` 当作范围定义。迁移为存量快照回填：存在选中文件时按选中行聚合为模式 `2`，否则按完整范围模式 `3`。
2. **补拉与补齐都作用于既有快照，版本固定**。`POST /api/rustup/snapshots/{snapshotId}/supplement/preview` 只做预检，不检查活动任务；`POST .../supplement` 追加快照范围并创建标题为 `rustup 补拉 {version}` 的任务，规划时以新范围重新选择文件并跳过已校验缓存；`POST .../pull-missing` 与 `POST /api/rustup/cache/pull` 不扩大范围，只从当前范围筛选缺失文件，任务带 `scope_file_ids` 与 `preserve_selected = true`，避免改写快照既有范围。请求中的版本或 channel 归一化后必须等于快照版本，否则返回 `40003`。
3. **活动任务互斥放在快照维度**。创建补拉或补齐任务时，在事务内锁定快照行并检查该快照是否已有活动任务；有则拒绝，避免并发任务各自规划并覆盖 `selected`。补拉与补齐允许 `status = 3`（SUCCESS）与 `status = 4`（FAILED）的快照，失败态快照可通过重试或补齐恢复；快照不存在、处于其他状态或没有可补齐文件沿用 `40402` / `40901` 错误码。
4. **缓存命中采用可快速验证的存在性与大小判定**。`evaluate_file_cache` 只检查目标存储文件是否存在、实际字节数是否等于声明大小，不对每个文件重算 SHA-256；结果状态为 `0` 未知、`1` 已校验、`2` 缺失、`3` 大小不一致、`4` 下载失败。预检与任务规划跳过状态 `1` 的文件；真正下载完成后仍由既有校验链路核对摘要。
5. **快照详情与缓存视图统一展示缓存状态**。快照文件分页响应改为 `{page, summary}`，支持按 `selected`、`available`、`status`、包名、组件、平台与 `cacheState` 过滤，并返回缓存状态、实际大小与匹配缓存条目 ID。缓存列表与发现接口支持 `snapshotId`：列表按快照包文件的 `storage_path` 关联缓存条目，发现接口指定快照时直接以快照包文件为数据源。快照包文件的 `storage_path` 为空时，按 `upstream_url` 推导客户端直拉缓存路径 `rustup/dist-cache/{dist_cache_path}` 参与缓存状态检查、`proxy_cache_entry` 关联与快照过滤，避免客户端直拉的文件在快照文件列表与缓存视图中显示为缺失。
6. **任务规划元数据持久化**。`rustup_sync_task` 增加 `preserve_selected`、`scope_file_ids`、`skip_file_ids` 三列，记录补齐任务的保留策略、候选文件集合与预判跳过集合，使后台执行与重启恢复不再依赖创建时的内存状态。
7. **已缓存的代理版本自动进入快照目录**。代理拉取 manifest 落盘后立即扫描 `rustup/dist-cache/dist` 下的精确版本、滚动 channel 与日期化 channel manifest；快照列表检索缓存未命中时也执行同一扫描。对数据库尚无快照的版本自动创建 `syncMode = 2` 的快照并把已缓存包文件标记为已下载、写入推导出的相对 `storage_path`；只有 manifest 而无包文件缓存时同样创建快照（文件全部未选中、下载数为 0），以便在快照页与缓存发现页补拉补下。已有快照保持原状，避免同步任务或导入维护的范围被覆盖；代理后续下载的包文件通过 `rustup_package_file` 关联并置为已选、已下载后刷新快照计数，manifest 代理拉取新导入快照会失效 rustup 检索缓存使其立即可见。

## 后果

- 导入产生的快照与冷启动/组件拉取产生的快照都能通过快照 ID 进入统一补拉对话框，入口与同步任务补拉一致。
- 补齐缓存任务不会改变快照原有选择范围；补拉任务按并集扩展范围并将新范围写回 `rustup_snapshot_scope`。
- 缓存状态只反映文件是否存在与大小是否一致，界面文案与预检结论需避免表述为“摘要已校验”；下载完成后的摘要校验保持不变。
- 新端点已同步到 OpenAPI 文档与 `crates/cratestack-api/tests/openapi.rs` 的计数断言，新增迁移需同时维护 PostgreSQL 与 SQLite 两份 SQL。
