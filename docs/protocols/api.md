# API 端点清单

本文档回答什么：Rust 服务对外暴露的全部 HTTP 端点清单与实现约定。


端点清单以代码中的 `DocumentedRoutes` 声明为准（`GET /api/openapi.json` 即其投影），表格是其人类可读镜像。

各节表格只登记 `方法` 与 `路径`。路径的唯一事实来源是代码里的 `DocumentedRoutes` 声明
（`GET /api/openapi.json` 即其投影），表格是对它的**人类可读镜像**；路径参数名以代码为准
（本站路由是 `{crate_version}`，Cargo 客户端看到的 `{version}` 只是协议侧占位名）。

表格只登记 `方法` 与 `路径`；处理器实现见对应 crate，OpenAPI `operationId` 以代码声明为准。

统一响应模型见 [http.md](http.md)，错误码见 [errors.md](errors.md)。

## AdminRoleController

基址：`/api/admin/roles`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/admin/roles` |
| POST | `/api/admin/roles` |
| GET | `/api/admin/roles/{code}` |
| PATCH | `/api/admin/roles/{code}` |
| DELETE | `/api/admin/roles/{code}` |
| GET | `/api/admin/permissions` |

角色 = 访问级别 + 权限集合，内置角色 `super_admin` / `operator` / `viewer` 由启动时同步写入，
`builtin = true`，不可删除、编码不可改、级别不可改（超级用户角色的权限也不可裁剪）。
权限目录与令牌格式见 [auth.md](auth.md)。

`GET /api/admin/permissions` 返回 `{ code, name, categoryCode }` 数组，不含展示文案：
`name` 是稳定英文标识，`categoryCode` 取 `repository` / `cargo` / `rustup` / `operations` / `integration` / `identity`，
分组标题与权限说明由前端语言包按 code 渲染。角色编辑对话框按 `categoryCode` 把这 23 条渲染成
两层勾选树（分组 → 权限），勾选分组即整组授权，提交时只回传叶子权限码。内置角色的
`name` / `description` 落库时是中文默认值，前端仅在库内值仍等于默认值时才按当前语言覆盖显示，
管理员改名后照原样展示。

## AdminUserController

基址：`/api/admin/users`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/admin/users` |
| POST | `/api/admin/users` |
| GET | `/api/admin/users/{username}` |
| PATCH | `/api/admin/users/{username}` |
| DELETE | `/api/admin/users/{username}` |

登录名 3–64 字符（小写字母、数字、下划线、中划线，入库前统一小写），口令 8–128 字符，
口令以 Argon2id PHC 串存储，响应中永不出现。系统始终保留至少一个启用的超级用户账号，
停用或删除最后一个会返回 `400 VALIDATION_FAILED`（「系统必须保留至少一个启用的超级用户」）。

## AdminSessionController

基址：`/api/admin/session`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/admin/session` |
| POST | `/api/admin/session` |
| DELETE | `/api/admin/session` |

## ArtifactController

基址：`/api/artifacts`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/artifacts` |
| GET | `/api/artifacts/{artifactId}/download` |

## CargoExportTaskController

基址：`/api/cargo-repositories/export-tasks`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/cargo-repositories/export-tasks` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}/download` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}/artifacts/{fileName}/download` |

## CargoRegistryController

基址：`/api/cargo/{registryCode}`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/cargo/{registryCode}/config.json` |
| GET | `/api/cargo/{registryCode}/versions` |
| POST | `/api/cargo/{registryCode}/indexes/rebuild` |
| GET | `/api/cargo/{registryCode}/proxy/config.json` |
| GET | `/api/cargo/{registryCode}/login` |
| GET | `/api/cargo/{registryCode}/proxy/{*indexPath}` |
| GET | `/api/cargo/{registryCode}/proxy-api/v1/crates/{crateName}/{crateVersion}/download` |
| GET | `/api/cargo/{registryCode}/proxy-api/api/v1/crates` |
| GET | `/api/cargo/{registryCode}/{*indexPath}` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/new` |
| GET | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{crateVersion}/download` |
| GET | `/api/cargo/{registryCode}/api/v1/crates` |
| DELETE | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{crateVersion}/yank` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{crateVersion}/unyank` |
| GET | `/api/cargo/{registryCode}/api/v1/me` |
| GET | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` |
| DELETE | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` |

## CargoRepositoryBundleController

基址：`/api/cargo-repositories`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/cargo-repositories/{registryCode}/export` |
| POST | `/api/cargo-repositories/{registryCode}/import` |
| POST | `/api/cargo-repositories/{registryCode}/import-multivolume` |
| POST | `/api/cargo-repositories/{registryCode}/bundles/pack` |
| POST | `/api/cargo-repositories/bundles/pack` |

## CargoUserController

基址：`/api/admin/cargo-users`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/admin/cargo-users` |
| GET | `/api/admin/cargo-users` |
| GET | `/api/admin/cargo-users/{username}` |
| POST | `/api/admin/cargo-users/{username}/regenerate-token` |
| PUT | `/api/admin/cargo-users/{username}/enable` |
| PUT | `/api/admin/cargo-users/{username}/disable` |
| PATCH | `/api/admin/cargo-users/{username}` |
| DELETE | `/api/admin/cargo-users/{username}` |

## ChunkUploadController

基址：`/api/chunk-uploads`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/chunk-uploads` |
| GET | `/api/chunk-uploads/{uploadId}` |
| POST | `/api/chunk-uploads/{uploadId}/chunks/{chunkIndex}` |
| POST | `/api/chunk-uploads/{uploadId}/complete` |

### 分片上传实现约定

`POST /api/chunk-uploads/{uploadId}/complete` 校验分片齐全后创建 `JobType = 3`（`IMPORT`）后台任务并返回 `JobView`；任务进度按导入批次推进，不再停在固定 20%：

- `status = 2`（执行中）时 `progress` 取值区间：合并分片完成 20%，Cargo 离线包按 `cargo.import.batch_size` 分批入库期间线性推进到 95%，任务成功后置 100%。
- `progress` 采用阈值节流（每 3% 写一次库），大包导入不会产生密集 UPDATE。
- `resultJson` 为 `CompleteChunkUploadResponse`，其 `repositoryImportResult` 承载导入明细。

## DashboardController

基址：`/api/dashboard`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/dashboard` |

## HealthController

基址：`/`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/health` |

## JobController

基址：`/api/jobs`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/jobs` |
| GET | `/api/jobs/{jobId}` |
| POST | `/api/jobs/rustup-sync` |

## LocalScanController

基址：`/api/local-scans`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/local-scans/config` |
| POST | `/api/local-scans/import-inbox` |
| POST | `/api/local-scans/rebuild-metadata` |
| POST | `/api/local-scans/storage-reconcile` |
| POST | `/api/local-scans/tasks` |
| GET | `/api/local-scans/tasks/{jobId}` |
| POST | `/api/local-scans/tasks/{jobId}/cancel` |

### 收件箱导入实现约定

- 待处理文件由 `local_scan.import_inbox_root` 下的四个子目录驱动，按 `cargo-crates` → `cargo-bundles` → `rustup-files` → `rustup-snapshots` 顺序串行扫描；`local_scan.max_files_per_run` 按**扫描单元**计数而不是按文件计数。
- `rustup-snapshots/` 里的多卷离线包按「清单 + 同前缀分卷」归为一个单元：`{prefix}-manifest.json` 与 `{prefix}-volume-{i}.tar` 必须位于同一目录且前缀一致，导出侧生成的命名天然满足该条件。
- 单元内缺少清单的分卷不导入，记为跳过（明细文案「多卷离线包缺少清单，等待同批清单」）并留在原目录，等清单落盘后的下一轮扫描一起处理，因此分卷不会被单独消费。
- 单元内任一文件仍在 `local_scan.stable_quiet_period_ms` 静默期内时整单元跳过（文案「文件仍在变化，等待下次扫描」）。
- 导入成功后整单元归档到 `processed/{yyyyMMdd}/`（清单与全部分卷一起移动）；导入失败时整单元归档到 `failed/{yyyyMMdd}/`。归档失败记为失败项，不中断其余单元。
- 单卷 `*.tar` 仍按单文件处理；`-manifest.json` 无论同目录是否已有分卷都会被识别为待处理文件。

## ProxyRepositoryController

基址：`/api/proxy-repositories`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/proxy-repositories` |
| GET | `/api/proxy-repositories/test` |
| GET | `/api/proxy-repositories/presets` |
| GET | `/api/proxy-repositories/{proxyRepositoryId}/test` |
| POST | `/api/proxy-repositories/discover` |
| POST | `/api/proxy-repositories` |
| PUT | `/api/proxy-repositories/{proxyRepositoryId}` |
| DELETE | `/api/proxy-repositories/{proxyRepositoryId}` |
| GET | `/api/proxy-repositories/bindings` |
| POST | `/api/proxy-repositories/bindings` |
| PUT | `/api/proxy-repositories/bindings/{bindingId}` |
| DELETE | `/api/proxy-repositories/bindings/{bindingId}` |

### 代理仓库域实现约定

- 列表端点统一为 `GET /api/proxy-repositories`，分页参数 `page`（默认 1）、`size`（默认 20，上限 100）。
- 排序：代理仓库按 `protocol_type ASC, id ASC`；绑定按 `priority ASC, id ASC`。
- 预设来源：`proxy.presets.external_path`（默认 `config/proxy-upstream-presets.toml`）指向的外部 TOML 文件存在时，**整体替换**内置预设；文件不存在时回退 `crates/rsp-platform/src/proxy/preset.rs` 的 11 条内置预设（`rsproxy`、`crates-io`、`rustup-official`、`tuna`、`ustc`、`sjtu`、`aliyun`、`huawei`、`nju`、`bfsu`、`tencent`）。
- 外部预设文件在启动期一次性加载并校验：`[[presets]]` 数组，每条必须提供 `id`、`name`、`hosts` 与四个端点（`cargo_index_url`、`cargo_crates_url`、`rustup_dist_url`、`rustup_update_url`）；`id` 重复、四个端点任一为空、列表为空都会导致启动失败并返回 `PROXY_PRESET_FILE_INVALID`。文件格式为 TOML（不使用 YAML）。
- 预设列表与上游发现均只依赖预设注册表与 HTTP 客户端，不需要数据库连接。
- 上游发现：`POST /api/proxy-repositories/discover` 命中预设时返回 `source = 1`（PRESET）、`confidence = 1`（HIGH）；否则读取上游 `config.json`，成功返回 `source = 2`（CARGO_CONFIG）/`confidence = 2`（MEDIUM），失败回退通用路径返回 `source = 3`（CONVENTION）/`confidence = 3`（LOW）。
- 网络默认值：`connectTimeoutMs = 10000`、`readTimeoutMs = 30000`、`responseTimeoutMs = 30000`、`downloadIdleTimeoutMs = 60000`、`downloadTotalTimeoutMs = 300000`、`retryCount = 0`、`retryBackoffMs = 500`、`maxRedirects = 10`、`maxConcurrentDownloads = 64`、`tlsVerify = true`。
- 探测路径：Cargo sparse index 用 `config.json`，Cargo crates 用 `cfg-if/cfg-if-1.0.0.crate`（或 `{crate}/{version}/download` 形式），rustup dist 用 `dist/channel-rust-stable.toml`，rustup update 用 `release-stable.toml`。
- 默认代理仓库编码 `crates-io`、`rust-lang-static` 与默认绑定（`hosted` + `crates-io`、`rustup` + `rust-lang-static`）禁止删除，需改为禁用。

## RepositoryController

基址：`/api/repositories`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/repositories` |
| GET | `/api/repositories/configs` |
| GET | `/api/repositories/{repositoryId}/config` |
| POST | `/api/repositories` |
| POST | `/api/repositories/configs` |
| PUT | `/api/repositories/{repositoryId}/config` |
| DELETE | `/api/repositories/{repositoryId}/config` |
| GET | `/api/repositories/{kind}/export` |
| POST | `/api/repositories/{kind}/import` |

### 仓库域请求与响应

九个已实现端点（含仓库级离线包导出与导入）的字段与规则如下，JSON 一律 camelCase。

`CreateRepositoryRequest`：

| 字段 | 类型 | 约束 |
| --- | --- | --- |
| `code` | string | 必填，去空白转小写后匹配 `[a-z0-9_-]+`，最长 128 |
| `name` | string | 必填，去首尾空白后非空，最长 256 |
| `kind` | int | 必填，`1` = Cargo、`2` = rustup |
| `description` | string? | 可选，空白视为 `null`，最长 4096 |
| `enabled` | bool | 必填 |

`RepositoryConfigRequest` 在以上字段外增加：

| 字段 | 类型 | 约束 |
| --- | --- | --- |
| `proxyMembers` | array? | 省略等价于空数组，每项为 `{proxyRepositoryId, priority, failoverPolicy?, enabled}` |

`failoverPolicy` 去空白转大写，缺省 `FIRST_SUCCESS`，最长 64。

`RepositoryResponse`：`id, code, name, kind, description, enabled, createdAt, updatedAt`。

`RepositoryConfigResponse`：`repository, proxyMembers[], availableProxyRepositories[]`；
`proxyMembers` 按 `priority` 升序、`id` 升序，内嵌 `proxyRepository`；
`availableProxyRepositories` 为同 `protocolType` 且未被绑定的代理仓库，按 `id` 升序。

代理仓库响应中 `httpProxyUrl` 必须脱敏：`http://user:pass@host:port` 渲染为 `http://********:********@host:port`。

业务规则：

1. `code` 全局唯一，重复返回 `REPOSITORY_CODE_EXISTS`。
2. 更新时 `kind` 变化返回 `REPOSITORY_KIND_IMMUTABLE`，`code` 变化返回 `REPOSITORY_CODE_IMMUTABLE`。
3. 删除 `hosted` 与 `rustup` 两个默认仓库返回 `DEFAULT_REPOSITORY_DELETE_DENIED`。
4. 代理成员 `proxyRepositoryId` 重复返回 `REPOSITORY_PROXY_MEMBER_DUPLICATED`，不存在返回 `PROXY_REPOSITORY_NOT_FOUND`，协议与仓库 `kind` 不一致返回 `REPOSITORY_PROXY_PROTOCOL_MISMATCH`。
5. 仓库不存在返回 `REPOSITORY_NOT_FOUND`，提示语「本地仓库不存在」。
6. 成员替换在单个事务内完成：先按 `repository_id` 全删，再按请求顺序插入。

## RustupCatalogController

基址：`/api/rustup/catalog`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/rustup/catalog` |

### 候选值目录

同步任务的「目标平台」（多选，同一份选择同时写入 `targetTriples` 与 `hostTriples`）、「组件列表」，以及导出页的平台范围（勾选结果直接写入 `versionSelections[].hostTriples`）、组件组、压缩格式、提升 channel，候选项统一由该端点下发，前端不手抄 triple 与预设常量。前端用 `PlatformPicker`（`el-cascader` + `filterable`）以「系统 → 架构 → ABI」三列联动面板呈现 `platforms`，支持按系统、架构、ABI 或 triple 多关键字检索，勾选结果按面板顺序写回请求字段。

- `hosts`、`targets`、`components`：`rustup_target_matrix` 全表（不限快照）在 `available = true` 下的去重取值，`trim` 后去空、剔除通配值 `*`，按字典序升序。
- `platforms`：`targets` 的三维拆解，与 `targets` 一一对应且顺序一致。每项为 `{triple, arch, system, systemLabel, environment, environmentLabel, rustupInit}`：`arch` 取 triple 第一段；`system` 取**从右向左第一个已知系统段**（例如 `aarch64-linux-android` 的 system 为 `android`，`x86_64-fortanix-unknown-sgx` 为 `sgx`），未命中回退 `unknown`；`environment` 为系统段之后的部分，为空时取 `default`。`rustupInit` 表示该平台在 `static.rust-lang.org/rustup/dist/{triple}/` 下是否存在 `rustup-init`（Windows 为 `rustup-init.exe`），仅这些平台可用于 update-root 预缓存。
- `packages`：`rustup_package_file.package_name` 在 `available = true` 下的去重取值，同样排序去重。
- `platformPresets`、`componentPresets`：来自 `crates/rsp-rustup/src/bundle/presets.rs` 的 `PLATFORM_PRESETS` 与 `COMPONENT_PRESETS`，每项为 `{name, label, values}`；`full` 组件组的 `values` 为空数组，表示不限组件。
- `channels`：`["stable", "beta", "nightly"]`（`ROLLING_CHANNELS`）。
- `archiveFormats`：`["xz", "gz", "zst"]`（`ARCHIVE_FORMATS`）。

访问级别为只读（`VIEWER`），匿名不可访问。目录为空时返回空数组而非 404，前端据此展示「尚未同步任何快照」空态。

错误码：

- `INTERNAL_ERROR`（500）：数据库不可用或查询失败

## RustupChannelPointerController

基址：`/api/rustup/channels`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/rustup/channels` |
| GET | `/api/rustup/channels/page` |
| POST | `/api/rustup/channels/{snapshotId}/promote` |

### channel 指针实现约定

实现位置：`crates/rsp-rustup/src/channel_service.rs`（服务与校验）、`crates/rsp-rustup/src/client_manifest.rs`（客户端 manifest 重写），路由在 `crates/rsp-api/src/routes/rustup_channel.rs`。

三个端点均为管理端接口：提升通道指针是写操作，受 `AdminAuthLayer` 的 `OPERATOR` 级别约束（`/api/rustup/channels/**` 不在超级用户前缀内，也不是匿名路径）。

`PromoteRustupChannelRequest`：

| 字段 | 类型 | 约束 |
| --- | --- | --- |
| `channel` | string | 必填，去首尾空白后转小写，仅支持 `stable`、`beta`、`nightly`，最长 64 |
| `description` | string? | 可选，空白视为 `null`，最长 512 |

`RustupChannelPointerResponse`：`id, channel, version, snapshotId, status, manifestPath, description, createdAt, updatedAt`，时间一律 RFC 3339 UTC。

列表与分页均按 `channel` 升序；分页默认 `page = 1`、`size = 20`，响应为统一 `{items, page, size, total, hasNext}`。

`GET /api/rustup/channels` 兼容两种口径：

- 不带 `page` 与 `size`：返回 `data` 为指针数组；
- 带 `page` 或 `size` 任一参数：按分页返回 `data` 为 `{items, page, size, total, hasNext}`。

管理端前端统一按分页口径调用（传 `page`/`size`），`GET /api/rustup/channels/page` 等价保留。

提升流程（单事务）：

1. 按 `snapshotId` 加排他锁读取 `rustup_snapshot`，不存在返回 `404` + `RUSTUP_SNAPSHOT_NOT_FOUND`。
2. 校验快照可提升：`status` 必须为 `3`（SUCCESS），否则 `400` + `RUSTUP_SNAPSHOT_NOT_READY`；`manifest_path` 为空、路径不合法或文件不存在分别返回 `400` + `RUSTUP_SNAPSHOT_MANIFEST_MISSING`；`available = true` 的包文件为空，或任一文件 `status != 3`、缺 `storage_path` / `sha256`、文件缺失、大小或摘要不一致，返回 `409` + `RUSTUP_SNAPSHOT_INCOMPLETE`。
3. 按 `channel` upsert `rustup_channel_pointer`：`version`、`snapshot_id`、`status = 4`（PROMOTED）、`manifest_path` 取快照值，`created_at` 仅首次写入。
4. 把同 `channel` 的其他快照 `promoted_channel` 清空并回退 `release_status = 3`（READY）。
5. 当前快照写 `promoted_channel = channel`、`release_status = 4`（PROMOTED）。

包文件校验（`verify_package_file`）在 `spawn_blocking` 中执行，逐项比对磁盘文件大小与 SHA-256（摘要比较忽略大小写）。

客户端 manifest 生成：提升后的指针可被 dist 通道直接使用——`crates/rsp-rustup/src/proxy.rs` 在 `channel-rust-{channel}.toml` 与 `.sha256` 请求上命中 `status = 4` 的指针时，把快照 manifest 的 `url` / `xz_url` / `zst_url` 重写为 `{distServer}/dist/{cachePath}`，落到同目录 `client-manifests/channel-rust-{channel}.toml`；精确版本走 `version_manifest`，按 `version_key` 优先、再按 `version` 匹配快照。

错误码：

- `RUSTUP_CHANNEL_INVALID`（400）：channel 为空或不在白名单
- `RUSTUP_SNAPSHOT_NOT_FOUND`（404）、`RUSTUP_SNAPSHOT_NOT_READY`（400）、`RUSTUP_SNAPSHOT_MANIFEST_MISSING`（400）、`RUSTUP_SNAPSHOT_INCOMPLETE`（409）
- `RUSTUP_CHANNEL_POINTER_MISSING`（404）、`RUSTUP_CHANNEL_MANIFEST_MISSING`（404）、`RUSTUP_CHANNEL_MANIFEST_INVALID`（500）
- `RUSTUP_VERSION_MANIFEST_MISSING`（404）、`RUSTUP_VERSION_MANIFEST_INVALID`（404）
- `VALIDATION_FAILED`（400）：channel 超过 64 字符或 description 超过 512 字符

## RustupExportTaskController

基址：`/api/rustup/export-tasks`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/rustup/export-tasks` |
| GET | `/api/rustup/export-tasks/{jobId}` |
| GET | `/api/rustup/export-tasks/{jobId}/download` |
| GET | `/api/rustup/export-tasks/{jobId}/artifacts/{fileName}/download` |

### 导出任务实现约定

实现位置：`crates/rsp-rustup/src/export_task.rs`（服务与请求规整）、`crates/rsp-api/src/routes/rustup_export_task.rs`（路由）。任务类型复用 `JobType::Export = 4`。

请求体 `CreateRustupExportTaskRequest`：

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `mode` | int | `1` | `1` = 全部版本、`2` = 指定版本、`3` = channel 指针版本；其他值返回 `RUSTUP_EXPORT_MODE_INVALID` |
| `versions` | string[] | `[]` | 版本号，`trim` + 小写后必须匹配 `[a-z0-9._+-]+`，去重保序 |
| `versionSelections` | object[] | `[]` | 版本链选择 `{version, scope, hostTriples, targetTriples, components}` |
| `downloadedOnly` | bool | `true` | 仅导出已下载文件 |
| `includeReleaseCatalog` | bool | `true` | 包含发布版本目录 |
| `includeChannelPointers` | bool | `true` | 包含 channel 指针 |
| `maxVolumeSizeBytes` | int | 空 | 非空时走多卷导出，必须 `>= 67108864`（64 MiB），否则 `RUSTUP_EXPORT_VOLUME_SIZE_TOO_SMALL` |

- `mode = 2` 且 `versions` 为空、`versionSelections` 也无选择时返回 `RUSTUP_EXPORT_VERSIONS_EMPTY`；`maxVolumeSizeBytes <= 0` 返回 `RUSTUP_EXPORT_VOLUME_SIZE_INVALID`。
- 任务标题：`mode = 1` 为「rustup 导出 全部版本」，`mode = 2` 为「rustup 导出 {版本逗号列表}」（`versionSelections` 优先），其余为「rustup 导出 channel 指针版本」。
- 创建后立即返回 `JobView`（`type = 4`），导出在后台执行：起始进度 5，按已完成字节数线性推进到最多 95，进度变化 `>= 2` 才写库。
- `resultJson` 为 `RustupExportTaskResult`：`relativePath`、`fileName`、`sizeBytes`、`sha256`、`snapshotCount`、`versions`、`downloadedOnly`、`mode`、`includeReleaseCatalog`、`includeChannelPointers`、`maxVolumeSizeBytes`、`artifacts[]`。单卷时 `artifacts[0].kind = 1`（`ARCHIVE`）；多卷时为 `kind = 2`（`MANIFEST`）加每个分卷的 `kind = 3`（`VOLUME`）。
- `GET /{jobId}/download` 只对 `status = 3`（成功）开放，返回主产物二进制流（单卷为 `.tar`，多卷为清单 `.json`）。
- `GET /{jobId}/artifacts/{fileName}/download` 先校验文件名（空、超过 255 字符、含 `/`、`\`、`..` 均返回 `RUSTUP_EXPORT_FILE_NAME_INVALID`），再在 `artifacts` 中精确匹配，未命中返回 `RUSTUP_EXPORT_ARTIFACT_NOT_FOUND`；响应带 `ETag: "{sha256}"`。
- 错误码：`RUSTUP_EXPORT_TASK_NOT_FOUND`（404）、`RUSTUP_EXPORT_TASK_TYPE_INVALID`（400）、`RUSTUP_EXPORT_TASK_NOT_READY`（400）、`RUSTUP_EXPORT_RESULT_INVALID`（500）、`RUSTUP_EXPORT_FILE_NOT_FOUND`（404）、`RUSTUP_EXPORT_FILE_NAME_INVALID`（400）、`RUSTUP_EXPORT_ARTIFACT_NOT_FOUND`（404）。

## RustupProxyController

基址：`/api/rustup`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/rustup/dist/{*path}` |
| GET | `/api/rustup/update/{*path}` |

## RustupReleaseVersionController

基址：`/api/rustup/releases`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/rustup/releases` |
| POST | `/api/rustup/releases/sync` |
| POST | `/api/rustup/releases/sync-bundled` |

### 发布版本目录实现约定

查询参数：`keyword`（匹配 `version` 或 `release_date`）、`page`（默认 1）、`size`（默认 100，上限 `CATALOG_MAX_SIZE=500`）。只返回 `available = true` 的记录，按 `release_date DESC, version DESC` 排序。

- **空目录兜底**：`rustup_release_sync.bundled_fallback_enabled = true` 且可用记录数为 0 时，列表请求会先执行一次内置目录导入，再返回结果。
- **官方同步** `POST /sync`：先经 `EnvironmentService::require_online_rustup_allowed` 校验部署模式（失败返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`，400）；随后按 `rustup_release_sync.official_releases_url` 拉取公告页 HTML，用正则提取 `<a href>` 中的 `/{yyyy}/{mm}/{dd}/` 日期与 `Rust x.y[.z]` 版本号，按版本去重后以 `source = rust-blog-releases`、`sourceKind = 1`、`overwriteExisting = true` 写入。拉取或解析失败且允许兜底时，自动改用内置目录，返回 `fallbackUsed = true`、`sourceKind = 2` 与消息「官方 Rust 发布版本目录不可用，已使用服务内置版本目录兜底: …」。
- **内置导入** `POST /sync-bundled`：读取编译期资源 `crates/rsp-rustup/resources/rustup/bundled-release-versions.json`（`include_str!`），以 `source = classpath:{bundled_catalog_path}`、`sourceKind = 2`、`overwriteExisting = false` 写入；已存在的版本不覆盖。
- **写入字段**：`version`、`channel = "stable"`、`release_date`、`announcement_url`、`manifest_path = channel-rust-{version}.toml`、`available = true`、`source`、`updated_at`；`created_at` 仅首次写入。全部写入在单个事务内完成。
- **响应**：`{imported, updated, total, source, sourceKind, fallbackUsed, message}`。
- **定时任务**：`rustup_release_sync.enabled = true` 时，服务启动后先等待 `initial_delay_ms`，再按 `fixed_delay_ms` 周期执行官方同步；部署模式禁止在线 rustup 时跳过本轮，`AtomicBool` 防止上一轮未完成时重入。
- **错误码**：`RUSTUP_RELEASE_CATALOG_EMPTY`（502，官方目录为空）、`RUSTUP_BUNDLED_RELEASE_CATALOG_EMPTY`（500）、`RUSTUP_BUNDLED_RELEASE_CATALOG_INVALID`（500）、`RUSTUP_BUNDLED_RELEASE_CATALOG_MISSING`（500）、`DEPLOYMENT_ONLINE_RUSTUP_DISABLED`（400）。

## RustupRepositoryBundleController

基址：`/api/rustup-repositories`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions` |
| GET | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}` |
| GET | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks` |
| DELETE | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/chunks/{chunkIndex}` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}/complete` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/complete` |
| GET | `/api/rustup-repositories/{repositoryCode}/export` |
| POST | `/api/rustup-repositories/{repositoryCode}/export` |
| GET | `/api/rustup-repositories/{repositoryCode}/export-multivolume` |
| POST | `/api/rustup-repositories/{repositoryCode}/export-multivolume` |
| POST | `/api/rustup-repositories/{repositoryCode}/export-precheck` |
| GET | `/api/rustup-repositories/{repositoryCode}/exports/{fileName}` |
| POST | `/api/rustup-repositories/{repositoryCode}/import` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume` |

### 仓库离线包实现约定

实现位置：`crates/rsp-rustup/src/bundle/`（`planner.rs` 选材、`exporter.rs` 写包、`importer.rs` 导入、`upload.rs` 多卷上传会话）、`crates/rsp-rustup/src/export_task.rs`（异步导出任务）、`crates/rsp-api/src/routes/rustup_repository.rs`（路由）。

**仓库编码**：`{repositoryCode}` 经 `trim` + 小写后必须等于 `rustup`，否则返回 `RUSTUP_REPOSITORY_CODE_INVALID`（400，「rustup 仓库当前只支持 rustup」）。

**v2 包格式**（`format = "rust-rsp-rustup-repository-v2"`，`version = 2`）：单层 tar，第一条必须是 `manifest.json`，随后是 7 个 zstd 压缩的 JSONL 元数据（`metadata/snapshots.jsonl.zst`、`metadata/package-files.jsonl.zst`、`metadata/matrix.jsonl.zst`、`metadata/release-catalog.jsonl.zst`、`metadata/channel-pointers.jsonl.zst`、`metadata/dist-cache-files.jsonl.zst`、`metadata/update-cache-files.jsonl.zst`），最后是原始 blob（`blobs/dist/`、`blobs/manifests/`、`blobs/dist-cache/`、`blobs/update-cache/` 前缀）。`manifest.json` 记录 `counts`（各类条目数与 `blobFiles`、`metadataOnlyFiles`、`blobBytes`）、`metadata` 路径映射与 `requiredFeatures`（白名单 `single-layer-tar`、`zstd-jsonl`、`raw-blobs`）。

**多卷布局**：**头部只写首卷**——第 0 卷以 `manifest.json` 与 7 个元数据开头，后续卷只装 blob；额外生成 `{prefix}-manifest.json`（`format = "rust-rsp-rustup-repository-v2-multivolume"`，`version = 1`，含 `totalVolumes`、`maxVolumeSizeBytes`、`volumes[{volumeIndex,fileName,sizeBytes,sha256}]`）。切卷判定在写入下一个 blob 前进行：仅当本卷已写入至少一个 blob（`current.size() > header_size`，后续卷 `header_size = 0`）且「当前大小 + 该 blob 的 tar 占用（512 字节头 + 内容按 512 向上取整）+ 预留 1024 字节」超过上限时才切卷，因此单卷可能略超上限（最多一个 blob 的增量），不会出现空卷。默认单卷上限 `4294967296` 字节（4 GiB），最小 `67108864` 字节。

**导出**：`GET /export?downloadedOnly=true` 与 `POST /export` 返回单卷 tar 二进制（`POST` 的请求体为 `RustupRepositoryExportSelection`，字段为 `mode`、`versions`、`versionSelections`、`downloadedOnly`、`includeReleaseCatalog`、`includeChannelPointers`、`archiveFormats`，带 `deny_unknown_fields`）；`GET|POST /export-multivolume` 的 `downloadedOnly` 与 `maxVolumeSizeBytes` **只能通过查询参数传递，不接受写在请求体里**（请求体同样是 `RustupRepositoryExportSelection`，多写 `maxVolumeSizeBytes` 返回 422），返回 `RustupRepositoryMultiVolumeExportResponse`（`manifestRelativePath`、`manifestFileName`、`volumeRelativePaths`、`volumeFileNames`、`totalVolumes`、`totalSizeBytes`、`snapshotCount`、`versions`、`downloadedOnly`、`maxVolumeSizeBytes`）。`downloadedOnly` 默认 `true`，为 `true` 时缺失磁盘文件的条目会被跳过，且若无任何可用 blob 则返回 `RUSTUP_EXPORT_BLOBS_EMPTY`。产物写入 `exports/`，文件名前缀 `rust-rsp-rustup-repository-v2-{%Y%m%d%H%M%S}-{uuid}`。

**导入** `POST /import`（multipart：`file` 必填、`selection` 可选 JSON）：流式解析 tar，校验顺序为「首条 manifest」→ 条目路径安全 → 重复条目 → 元数据条目 → blob 声明与摘要。落库在单个事务内完成：快照 upsert（`versionKey` 取 `requestedVersion` 的 dated 形式优先，否则取解析后版本）、包文件 upsert（内容冲突只计 `duplicateFiles` 并告警）、矩阵 upsert、发布目录 upsert、channel 指针 upsert（包内指针版本必须比本地指针更新才覆盖，更旧时跳过并告警，不得让 `stable`/`beta`/`nightly` 回退）、快照提升标记与本地指针校准（指针未指向的快照清空 `promoted_channel` 并回退 `release_status = 3`）、制品登记（`kind = 2`、`source = 4`）与快照计数刷新。响应为 `RustupSnapshotImportResponse[]`：`{snapshotId, version, importedFiles, skippedFiles, reusedFiles, metadataOnlyFiles, updatedMetadata, duplicateFiles, promotedChannels}`。

**导入后提升 channel**：`selection.promoteChannels` 非空时，每个导入完成的快照会依次尝试提升到列出的 channel（单文件、多卷包、多卷上传会话三条路径一致）。提升是尽力而为：目标 channel 尚无已提升指针、或已有指针但版本更旧时才写入；已存在同版本或更新版本时跳过且不覆盖（记录 `tracing::info`）。单个 channel 提升失败只记 `tracing::warn`，不影响导入结果，成功的 channel 记入响应的 `promotedChannels`。内网部署（`deployment.mode = intranet`）建议在导入时勾选 `stable`，否则 rustup 客户端在内网拿不到本地 manifest。

**导出选择细节**：
- `archiveFormats`（`string[]`，可选）取值 `xz`、`gz`、`zst`，缺省为 `["xz"]`；按包文件名后缀 `.tar.xz`、`.tar.gz`、`.tar.zst` 过滤，未列出的格式整行不进入包体。非法取值返回 `RUSTUP_EXPORT_ARCHIVE_FORMAT_INVALID`（400）。
- `versionSelections[].platformPresets` 与 `componentPresets`（`string[]`，可选）是平台组与组件组预设，仅在 `scope = 2`（指定维度）时展开：平台组展开成 host triple 白名单，组件组展开成 package 名白名单。平台组取值 `all`、`linux-x86_64`、`linux-aarch64`、`linux-other`、`windows-x86_64`、`windows-aarch64`、`windows-x86`、`macos`、`bsd-solaris`、`wasm`，导出页已改用 `platforms[].triple` 直接勾选并写入 `hostTriples`，`platformPresets` 仅作为后端兼容字段保留；组件组取值 `minimal`（rustc/cargo/rust-std）、`standard`（另含 rust-docs/rustfmt-preview/clippy-preview）、`full`（不限制组件）。未知名称返回 `RUSTUP_EXPORT_PRESET_INVALID`（400）。
- `all` 展开为 `*`，在 host/target/组件维度上一律放行；库内 `host_triple` 或 `target_triple` 本身为 `*` 的行（如 `rust-src`）同样被放行，不再被白名单误排除。WASM 目标在库中是独立 host 行，选择 `wasm` 预设即可覆盖。
- 同一 `storage_path` 在一个包内只写一份 blob（去重），重复行仍写入包内 `package-files` 元数据并计入 `metadataOnlyFiles`。
- 按平台与格式过滤后若无任何包文件，返回 `RUSTUP_EXPORT_BLOBS_FILTERED_EMPTY`（400，「按所选平台与压缩格式过滤后没有可导出的文件」）。

**导出预检** `POST /export-precheck`：请求体同 `RustupRepositoryExportSelection`，查询参数可带 `maxVolumeSizeBytes`；只做选材与体积统计，不写任何制品文件（也不写元数据临时文件），返回 `RustupExportPrecheck`：`{snapshotCount, versions, packageFiles, blobFiles, metadataOnlyFiles, blobBytes, estimatedBytes, maxVolumeSizeBytes?, estimatedVolumes?, selectedVersions, versionSelections}`。`estimatedVolumes` 按与导出器完全一致的切卷规则模拟得出（首卷计入 `manifest.json` 与 7 个元数据的 tar 占用，逐 blob 累加 tar 头与 512 字节对齐后判断是否切卷），不是简单的 `ceil(estimatedBytes / maxVolumeSizeBytes)`；未传 `maxVolumeSizeBytes` 时省略。元数据体积在预检阶段用只计数的 zstd 编码估算，不会落盘。

**导入筛选条件** `selection` 的字段与导出不同：含 `versionSelections`（`RustupVersionChainSelection[]`，每项 `version` 必填，可选 `scope`、`hostTriples`、`targetTriples`、`components`）与 `promoteChannels`（`string[]`，可选，取值 `stable`、`beta`、`nightly`）；带 `deny_unknown_fields`，出现其它字段即 400 `VALIDATION_FAILED`（单卷与多卷一致，不允许静默退化为全量导入）。命中筛选时元数据与 blob 都按下发白名单裁剪，未命中的 `blobs/**` 条目视为「按选择跳过」而非 `RUSTUP_REPOSITORY_V2_BLOB_UNDECLARED`。

**多卷导入** `POST /import-multivolume`（multipart：`manifest`、多个 `volumes`、可选 `selection`）：先按清单顺序校验每个分卷的大小与 SHA-256，再逐卷以 `strictBlobCompleteness = false` 解析。第 0 卷必须自带 `manifest.json` 与完整 7 个元数据；后续卷允许无头部（`manifest` 与元数据集合均空），此时继承首卷的 blob 声明集合，因此跨卷仍能校验「无重复 blob、无缺失 blob」；声明了头部的后续卷必须与首卷完全一致，否则返回 `RUSTUP_REPOSITORY_V2_VOLUME_METADATA_MISMATCH`。所有卷合并后校验 `blobBytes` 与实测一致。

> 多卷导入按卷提交事务，**不是全局原子操作**：某一卷落库失败时，之前已成功的卷仍然生效，错误消息会显式标注进度，形如「第 2 卷导入失败（共 5 卷，已完成 1 卷导入）: {原始错误}」，错误码沿用原始错误的稳定码。重试前应先核对已导入的版本，避免重复写同一卷。

**多卷上传会话**（会话目录 `tmp/rustup-multivolume-upload/{uploadId}`，`uploadId` 为清单与筛选条件字节的 SHA-256 小写十六进制）：

1. `POST .../import-multivolume-sessions` 提交 `{manifest, selection}`，校验 `totalVolumes` 与 `volumes` 数量一致、索引连续、文件名安全、`sizeBytes > 0`、`sha256` 为 64 位十六进制；返回 `{uploadId, uploadedVolumes}`。
2. `POST .../{uploadId}/volumes/{volumeIndex}` 整卷上传（multipart 字段 `file`）：文件名必须与清单一致，请求体直接流式写到会话目录的暂存名 `volumes/{index}.tar.part.tmp-{uuid}`，写入后比对大小与 SHA-256，不符删除暂存文件并返回 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`；通过则一次原子改名就位为 `volumes/{index}.tar`。`uploadedVolumes` 只比对文件大小，不重算摘要。
3. **卷内分片**（单卷超过分片阈值或弱网需要断点续传时使用，与第 2 步二选一）：
   - `GET .../volumes/{volumeIndex}/chunks` 返回 `{uploadedChunks, uploadedBytes, totalChunks, totalBytes, chunkSize}`；`chunkSize` 固定取 `chunk_upload.default_chunk_size`（默认 `67108864`），`totalChunks = ceil(sizeBytes / chunkSize)`，客户端据此切片并跳过 `uploadedChunks` 中已完成的索引。
   - `POST .../volumes/{volumeIndex}/chunks/{chunkIndex}`（multipart 字段 `file`）上传单个分片，请求体直接流式写到 `volumes/{index}.tar.part.{chunkIndex}.tmp-{uuid}` 后原子改名为 `volumes/{index}.tar.part.{chunkIndex}`；同一索引重复上传覆盖旧内容。`chunkIndex` 必须落在 `0..totalChunks`，越界返回 `RUSTUP_UPLOAD_VOLUME_INVALID`（400，「分片索引超出本卷范围」）；分片全部落盘前整卷不算已上传，`uploadedVolumes` 保持不含该卷。
   - `POST .../volumes/{volumeIndex}/complete` 按索引顺序合并分片到暂存名，校验总字节数与清单 `sizeBytes` 一致、SHA-256 与清单一致后原子改名为 `volumes/{index}.tar` 并删除分片残留；分片缺号、总数不符或摘要不符分别返回 `RUSTUP_UPLOAD_INCOMPLETE`（409）与 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`（400）。该端点**只落盘不触发导入**。
   - `DELETE .../volumes/{volumeIndex}/chunks` 删除该卷全部分片，用于放弃续传重新开始。
4. `POST .../{uploadId}/complete` 只校验分卷齐全，随后创建 `JobType = 9`（`RUSTUP_IMPORT`）后台任务并返回 `JobView`（`id`、`type`、`status`、`progress`、`resultJson` 等），**不再同步返回导入结果**；导入进度与结果通过 `GET /api/jobs/{id}` 查询，`resultJson` 为 `RustupSnapshotImportResponse[]`。任务成功后删除会话目录，此时查询该会话返回 `RUSTUP_UPLOAD_NOT_FOUND`；同一 `uploadId` 正在导入时重复提交返回 `RUSTUP_UPLOAD_INCOMPLETE`（409，「多卷上传会话正在导入，请查询任务状态」）。

> 会话路径不再重复计算整卷 SHA-256：每一卷在落盘时（整卷上传的第 2 步或卷内分片合并的第 3 步）已校验过大小与摘要，导入侧直接复用该结论，避免 20 GB 级包在导入时再完整读一遍；`POST /import-multivolume`（外部 multipart 上传）仍会逐卷校验，因为那是刚落盘、尚未验证的文件。
5. `GET .../{uploadId}` 返回会话状态；会话 `manifest.json` 的修改时间超过 `chunk_upload.session_ttl_ms`（默认 24 小时）后由后台任务按 `chunk_upload.cleanup_delay_ms`（默认 15 分钟）周期清理。

`GET /{repositoryCode}/exports/{fileName}` 下载已导出的包文件，文件名含 `/`、`\`、`..` 时返回 `RUSTUP_EXPORT_FILE_NAME_INVALID`。

错误码（除上述）：`RUSTUP_REPOSITORY_V2_MANIFEST_MISSING`（400）、`RUSTUP_REPOSITORY_V2_MANIFEST_NOT_FOUND`（404）、`RUSTUP_REPOSITORY_V2_FORMAT_INVALID`（400）、`RUSTUP_REPOSITORY_V2_ENTRY_DUPLICATE`（400）、`RUSTUP_REPOSITORY_V2_ENTRY_UNEXPECTED`（400）、`RUSTUP_REPOSITORY_V2_ENTRY_PATH_INVALID`（400）、`RUSTUP_REPOSITORY_V2_METADATA_MISSING`（400）、`RUSTUP_REPOSITORY_V2_BLOB_MISSING`（400）、`RUSTUP_REPOSITORY_V2_BLOB_DUPLICATE`（400）、`RUSTUP_REPOSITORY_V2_BLOB_UNDECLARED`（400）、`RUSTUP_REPOSITORY_V2_BLOB_SIZE_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_BLOB_SHA256_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_COUNT_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_VOLUMES_EMPTY`（400）、`RUSTUP_REPOSITORY_V2_VOLUME_COUNT_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_VOLUME_NOT_FOUND`（404）、`RUSTUP_REPOSITORY_V2_VOLUME_SIZE_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_VOLUME_SHA256_MISMATCH`（400）、`RUSTUP_REPOSITORY_V2_VOLUME_METADATA_MISMATCH`（400）、`RUSTUP_UPLOAD_MANIFEST_INVALID`（400）、`RUSTUP_UPLOAD_ID_INVALID`（400）、`RUSTUP_UPLOAD_NOT_FOUND`（404）、`RUSTUP_UPLOAD_VOLUME_INVALID`（400）、`RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`（400）、`RUSTUP_UPLOAD_INCOMPLETE`（400）。

## RustupSnapshotController

基址：`/api/rustup/snapshots`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/rustup/snapshots` |
| GET | `/api/rustup/snapshots/{snapshotId}` |
| GET | `/api/rustup/snapshots/{snapshotId}/files` |
| GET | `/api/rustup/snapshots/{snapshotId}/matrix` |
| GET | `/api/rustup/snapshots/{snapshotId}/options` |
| DELETE | `/api/rustup/snapshots/{snapshotId}` |

### 快照查询实现约定

- 列表 `GET /api/rustup/snapshots?keyword=&page=1&size=20`：按 `created_at` 倒序；`keyword` 非空时对 `version` 与 `requested_version` 做 `LIKE` 匹配；`size` 上限 `100`（`DEFAULT_MAX_SIZE`）。
- `releaseStatus` 落库为空时按 `status` 推导：`status = 3`（SUCCESS）取 `3`（READY），其余取 `1`（DISCOVERED）。
- 包文件 `GET /api/rustup/snapshots/{snapshotId}/files?keyword=&page=1&size=50`：按 `package_name, host_triple, target_triple` 升序；`keyword` 匹配 `package_name`、`host_triple`、`target_triple`、`file_name`、`sha256`；`size` 上限 `200`（`RUSTUP_DETAIL_MAX_SIZE`）。
- `sizeBytes <= 0` 时先按 `storage_path` 读取磁盘大小，再回退 `artifact` 表（`kind = 2`，RUSTUP_FILE）按 `sha256` 匹配 `size_bytes > 0` 的第一条。
- 矩阵 `GET /api/rustup/snapshots/{snapshotId}/matrix?keyword=&page=1&size=50`：`entries` 只含 `available = true` 且命中 `keyword` 的项，按 `host_triple, target_triple, component_name` 升序；`hosts`、`targets`、`components` 是该快照的**全量**去重轴（不受 `available` 与 `keyword` 过滤），`size` 上限 `200`。
- 选择项 `GET /api/rustup/snapshots/{snapshotId}/options`：返回全量去重且升序的 `hosts`、`targets`、`components`，以及该快照全部包文件的去重 `packages`；所有取值 `trim` 后去空。
- 删除 `DELETE /api/rustup/snapshots/{snapshotId}?force=false`：单事务内依次删除 `rustup_sync_task_file`、`rustup_sync_task`、`rustup_package_file`、`rustup_snapshot`，`force = true` 时一并删除引用它的 `rustup_channel_pointer`；事务提交后才在 `spawn_blocking` 中删除磁盘文件，返回 `{snapshotId, version, deletedFiles, deletedBytes, deletedTasks, deletedTaskFiles}`。

错误码：

- `RUSTUP_SNAPSHOT_NOT_FOUND`（404）：快照不存在
- `SNAPSHOT_NOT_FOUND`（404）：删除时快照不存在
- `SNAPSHOT_IN_USE`（409）：快照仍被 channel 指针引用且未指定 `force=true`

## RustupSyncTaskController

基址：`/api/rustup/sync-tasks`

| 方法 | 路径 |
| --- | --- |
| POST | `/api/rustup/sync-tasks` |
| GET | `/api/rustup/sync-tasks` |
| GET | `/api/rustup/sync-tasks/{taskId}` |
| GET | `/api/rustup/sync-tasks/{taskId}/files` |
| GET | `/api/rustup/sync-tasks/{taskId}/live` |
| POST | `/api/rustup/sync-tasks/{taskId}/pause` |
| POST | `/api/rustup/sync-tasks/{taskId}/resume` |
| POST | `/api/rustup/sync-tasks/{taskId}/stop` |
| POST | `/api/rustup/sync-tasks/{taskId}/cancel` |
| POST | `/api/rustup/sync-tasks/{taskId}/retry-failed` |
| DELETE | `/api/rustup/sync-tasks/{taskId}` |

### 同步任务实现约定

- **创建** `POST /api/rustup/sync-tasks`：先经 `EnvironmentService::require_online_rustup_allowed` 校验（失败 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`，400）。请求体 `{channel, target, version, mode, includeRustup, hostTriples, targetTriples, components, proxySelectionMode, proxyRepositoryIds}`；版本取 `version` 与 `channel` 中第一个非空值（都空则 `RUSTUP_VERSION_INVALID`，400）。平台过滤以 `targetTriples`（可多值）为准，仅当它为空时才回退使用单值 `target`；两者都空表示不限平台。`POST /api/jobs/rustup-sync` 复用同一请求体与同一套归一逻辑。`mode` 缺省 `1`（METADATA），`proxySelectionMode` 缺省 `1`（AUTO）。创建时写入 `job`（`type = 1` RUSTUP_SYNC，标题 `rustup 同步 {version}`）、任务行（`status = 1`、`phase = 1`、计数全 0）与代理快照，随后在后台启动编排。
- **代理快照**：AUTO 取 `rustup` 仓库的 `RUSTUP_DIST` 有效端点（`priority = binding_priority`）；INCLUDE 按 `proxyRepositoryIds` 顺序去重，优先级从 `10` 起每项 `+10`，代理不存在或未启用返回 `RUSTUP_SYNC_PROXY_INVALID`（400），列表为空返回 `RUSTUP_SYNC_PROXY_REQUIRED`（400），最终无可用代理返回 `RUSTUP_SYNC_PROXY_MISSING`（400）。
- **编排阶段**：`METADATA(1) → PLANNING(2) → DOWNLOADING(3) → COMPLETED(5)`。METADATA 阶段按任务代理快照拉取 `channel-rust-*.toml`，写入快照、包文件与目标矩阵；`mode = 1` 时该阶段结束即置 `SUCCESS(6)`。
- **update-root 预缓存**（`includeRustup = true` 时执行，位于 METADATA 阶段写库之后）：先解析 `update` 端点（取 `rustup` 仓库的 `RUSTUP_UPDATE` 有效端点，若任务已选定 dist 代理快照则按 `proxyRepositoryId` 交集过滤并保持端点原序，交集为空返回 `RUSTUP_UPDATE_PROXY_MISSING`，400），再拉取 `release-stable.toml` 并解析 `version`（缺失或非法字符集返回 `RUSTUP_UPDATE_RELEASE_INVALID`，502）。随后落盘 `rustup/update-cache/release-stable.toml`，并只对 `hostTriples` 中**具备 `rustup-init` 的平台**（白名单 `crates/rsp-rustup/src/platform.rs` 的 `RUSTUP_INIT_TRIPLES`，与 `platforms[].rustupInit` 同源；规整为小写、去重保序，非法返回 `RUSTUP_HOST_TRIPLE_INVALID`，400）预缓存四个文件：`archive/{version}/{triple}/rustup-init`（Windows triple 为 `rustup-init.exe`）与其 `.sha256`、`dist/{triple}/rustup-init` 与其 `.sha256`。这些文件同时写代理缓存元数据并登记 artifact（`kind = 2`、`source = 3`），否则会被孤儿回收；上游拉取失败包成 `RUSTUP_UPDATE_SYNC_FAILED`（500），单文件登记失败只记告警、不中断同步。单个平台返回 `PROXY_UPSTREAM_NOT_FOUND`（上游未提供该平台的 `rustup-init`）时**跳过该平台并记告警**，不中断整个同步；其余上游错误仍然失败。
- **文件筛选**：`mode = 3`（FULL）选取快照内全部 `available = true` 的包文件；`mode = 2`（SELECTED）按 `hostTriples`、`targetTriples`、`components` 过滤（`hostTriples` 与 `targetTriples` 取并集，命中任一即保留；`components` 同时匹配 `-preview` 后缀），三者全空返回 `RUSTUP_SELECTED_FILTER_REQUIRED`（400），过滤后为空返回 `RUSTUP_SYNC_FILES_EMPTY`（400）。Web 端的「目标平台」选择器只有一份选择，提交时同时写入 `hostTriples` 与 `targetTriples`，因此两个字段内容一致。
- **下载**：每个文件任务按代理优先级遍历上游，落盘 `rustup/dist-cache/{cachePath}`，临时文件 `tmp/rustup-download/{taskId}/{fileTaskId}.part`；支持 `Range` 续传（校验 `Content-Range`，无效返回 `RUSTUP_SYNC_INVALID_CONTENT_RANGE`，502）、按 `expectedSizeBytes` 与 `expectedSha256` 校验（`RUSTUP_SYNC_FILE_SIZE_MISMATCH`、`RUSTUP_SYNC_FILE_SHA256_MISMATCH`，502），校验通过后原子重命名并回写包文件状态。本地缓存已存在且大小与摘要一致时直接置 `SKIPPED(7)`。并发上限取 `[rustup_download] max_concurrent_downloads`（默认 32，非正值回退 4）。
- **控制动作**（全部条件更新，冲突返回 409）：`pause`（`1,2,3,4 → 3`，失败 `RUSTUP_SYNC_TASK_TERMINAL`）、`resume`（`3,5 → 1` 并换发 `runToken`，SUCCESS 返回 `RUSTUP_SYNC_TASK_DONE`、其他状态返回 `RUSTUP_SYNC_TASK_NOT_RESUMABLE`）、`stop`（`1,2,3,4 → 4`）、`cancel`（`1,2,3,4 → 10`）、`retry-failed`（`7,8 → 1`，其他状态 `RUSTUP_SYNC_TASK_NOT_RETRYABLE`）。`resume`、`retry-failed` 需通过在线 rustup 校验。
- **删除** `DELETE /api/rustup/sync-tasks/{taskId}?force=false`：非 `force` 时仅允许删除 `5,6,7,8,9` 状态，否则 `RUSTUP_SYNC_TASK_NOT_DELETABLE`（409）；事务内依次删除文件任务、代理快照、任务行与关联 `job`。
- **列表与文件**：`GET` 列表按 `created_at DESC, id DESC`，`page` 从 1、`size` 默认 20 上限 100，`status` 可选；`GET /{taskId}/files` 按 `id ASC`，`size` 默认 50，`status` 可选。
- **实时视图** `GET /{taskId}/live?filePage=1&fileSize=100&fileStatus=`：返回 `{task, hostTriples, targetTriples, components, proxyRepositoryIds, availableActions, fileCounts, files, progressPercent, serverTime}`。`fileCounts.running` 为 `QUEUED + RUNNING` 数量；`progressPercent` 在 `SUCCESS` 时为 `100`，总数为 0 时 METADATA 阶段为 `10` 否则 `0`，其余按 `(downloaded + skipped + failed) / total` 取整并截断到 `99`。
- **可用动作**：`PENDING/RUNNING → [1,3,4,6]`、`PAUSED → [2,3,4,6]`、`STOPPING → [4,6]`、`STOPPED → [2,6]`、`SUCCESS/CANCELED → [6]`、`PARTIAL_FAILED/FAILED → [5,6]`、`CANCELING → [6]`。
- **统计刷新节奏**：单个文件任务结束（成功、跳过或失败）后只写入当前应用实例的脏标记集合，由同一实例的后台循环按 `[rustup_sync] counter_refresh_delay_ms`（默认 2000 ms）批量调用计数刷新；刷新失败的任务重新入队等待下一周期，脏标记集合总量上限 10000。集合由 `AppState` 持有并注入 `RustupSyncTaskService`，不同应用实例（含同一进程连接不同数据库的集成测试）互不共享标记。停止、取消、暂停与规划完成后仍同步刷新一次。该节奏避免每下载一个文件就整表统计一次。
- **任务状态联动**：每次计数刷新后，`stop_requested` 且无运行中文件时置 `STOPPED(5)`（原为 `CANCELING` 则 `CANCELED(9)`），`pause_requested` 且无运行中文件时置 `PAUSED(3)`，全部文件结束且失败数为 0 置 `SUCCESS(6)`、否则 `PARTIAL_FAILED(7)`（错误摘要「存在下载失败文件，请查看文件任务明细」）；关联 `job` 同步为 `Pending(1)/Running(2)/Success(3)/Failed(4)/Canceled(5)`。

错误码：

- `RUSTUP_VERSION_INVALID`（400）：版本为空或含非法字符
- `RUSTUP_SYNC_TASK_NOT_FOUND`（404）：任务不存在
- `RUSTUP_SYNC_TASK_TERMINAL`（409）/ `RUSTUP_SYNC_TASK_DONE`（409）/ `RUSTUP_SYNC_TASK_NOT_RESUMABLE`（409）/ `RUSTUP_SYNC_TASK_NOT_RETRYABLE`（409）/ `RUSTUP_SYNC_TASK_NOT_DELETABLE`（409）
- `RUSTUP_SYNC_PROXY_REQUIRED`（400）/ `RUSTUP_SYNC_PROXY_INVALID`（400）/ `RUSTUP_SYNC_PROXY_MISSING`（400）/ `RUSTUP_SELECTED_FILTER_REQUIRED`（400）/ `RUSTUP_SYNC_FILES_EMPTY`（400）
- `RUSTUP_SYNC_UPSTREAM_NOT_FOUND`（404）/ `RUSTUP_SYNC_UPSTREAM_ERROR`（502）/ `RUSTUP_SYNC_INVALID_CONTENT_RANGE`（502）/ `RUSTUP_SYNC_FILE_SIZE_MISMATCH`（502）/ `RUSTUP_SYNC_FILE_SHA256_MISMATCH`（502）

## OpenAPI 文档与 Swagger UI

| 方法 | 路径 | 鉴权 |
| --- | --- | --- |
| GET | `/api/openapi.json` | 公开 |
| GET | `/swagger-ui` | 公开 |
| GET | `/swagger-ui/` | 公开 |
| GET | `/swagger-ui/{*path}` | 公开 |

实现位于 `crates/rsp-api/src/openapi/`：路径与 axum 路由同源声明（各路由模块 `routes()` 里的
`DocumentedRoutes::documented`），组件 schema 手写构造（不使用 `ToSchema` 派生），
共 116 条路径、58 个组件 schema、22 个分组标签。详细约定见 [openapi.md](openapi.md)。
## WebhookController

基址：`/api/webhooks`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/webhooks` |
| POST | `/api/webhooks` |
| GET | `/api/webhooks/{webhook_id}` |
| PATCH | `/api/webhooks/{webhook_id}` |
| DELETE | `/api/webhooks/{webhook_id}` |
| GET | `/api/webhooks/{webhook_id}/deliveries` |

六个端点均为管理端接口，`/api/webhooks/**` 属超级用户前缀，读写都要求 `SUPER_ADMIN`。

订阅对象字段：`id`、`name`、`url`、`secret`（响应中固定为 `********`）、`events`（int code 数组）、`enabled`、`description`、`createdAt`、`updatedAt`。
创建时 `secret` 长度必须为 16–256，`url` 必须是 http/https 绝对地址且全局唯一（重复返回 409 `WEBHOOK_URL_EXISTS`），`events` 非空且每项必须是已登记的事件类型 code（未知返回 400 `WEBHOOK_EVENT_INVALID`）。

### 事件订阅与投递实现约定

实现位置：`crates/rsp-platform/src/webhook/`（`model.rs` 枚举与 DTO、`sign.rs` 签名、`cache.rs` 启用订阅列表缓存、`service.rs` 入队与投递），管理端路由在 `crates/rsp-api/src/routes/webhook.rs`，投递循环为 `crates/rsp-api/src/background.rs` 的 `spawn_webhook_dispatch`（由 `BackgroundTasks` 统一管辖）。

- 事件只在业务成功后被写入 `webhook_delivery`：`PUT /api/cargo/{registry}/api/v1/crates/new` 成功发布、`yank`/`unyank`、owner 增删各产生一条记录；发布失败、认证失败、许可证被拒等失败路径不产生事件。
- 入队按订阅的 `events` 数组过滤，只对 `enabled = true` 的订阅写记录；启用订阅列表在进程内缓存（`WebhookSubscriptionCache`），订阅新增、修改、删除时立即失效，另设 30 秒兜底 TTL 覆盖多实例下其他实例的变更，命中缓存后不再全表查询。单条记录 `payload_json` 上限 65536 字节，超出则该事件构造失败并记 `warn`，不影响业务请求返回。
- 命中缓存的多个订阅一次性 `insert_many` 批量写入 `webhook_delivery`，不再逐条往返；批量写入失败只记 `warn` 并放弃该次入队，业务响应不受影响。启用订阅超过 500 条时按 `id` 升序截断，超出部分不接收事件并记 `warn`。
- 投递循环每 `[webhook] dispatch_delay_ms` 扫描一次，取 `status = PENDING` 且 `next_retry_at <= now` 的记录，单轮至多 32 条；成功置 `SUCCEEDED`，非 2xx 或请求异常按 `max_attempts` 决定回到 `PENDING` 还是置 `FAILED`。
- 每次投递的请求头：`Content-Type: application/json`、`X-RSP-Event`（协议名，如 `crate.published`）、`X-RSP-Delivery`（记录 id）、`X-RSP-Timestamp`（Unix 秒）、`X-RSP-Signature: sha256=<hex>`，签名为 `HMAC-SHA256(secret, timestamp + "." + body)`，与 kellnr / GitHub 风格一致，接收端应按同样方式重算并做常量时间比较。
- 订阅被删除时对应投递记录一并作废；订阅被停用时记录保留但置 `FAILED`，恢复启用后新事件才会重新入队。
- `[webhook] enabled = false` 只关闭投递循环，管理端接口与事件入队照常工作。

## SystemEnvironmentController
基址：`/api/system`

| 方法 | 路径 |
| --- | --- |
| GET | `/api/system/memory` |
| GET | `/api/system/metrics` |
| GET | `/api/system/storage` |
| GET | `/api/system/network-environment` |
| GET | `/api/system/logs` |
| GET | `/api/system/logs/{file_name}` |
