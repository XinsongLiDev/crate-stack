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

**多卷布局**：每个分卷都是自包含 tar（各自携带 `manifest.json` 与 7 个元数据），额外生成 `{prefix}-manifest.json`（`format = "rust-rsp-rustup-repository-v2-multivolume"`，`version = 1`，含 `totalVolumes`、`maxVolumeSizeBytes`、`volumes[{volumeIndex,fileName,sizeBytes,sha256}]`）。默认单卷上限 `4294967296` 字节（4 GiB），最小 `67108864` 字节。

**导出**：`GET /export?downloadedOnly=true` 与 `POST /export` 返回单卷 tar 二进制（`POST` 的请求体为 `RustupRepositoryExportSelection`，字段为 `mode`、`versions`、`versionSelections`、`downloadedOnly`、`includeReleaseCatalog`、`includeChannelPointers`、`archiveFormats`，带 `deny_unknown_fields`）；`GET|POST /export-multivolume` 的 `downloadedOnly` 与 `maxVolumeSizeBytes` **只能通过查询参数传递，不接受写在请求体里**（请求体同样是 `RustupRepositoryExportSelection`，多写 `maxVolumeSizeBytes` 返回 422），返回 `RustupRepositoryMultiVolumeExportResponse`（`manifestRelativePath`、`manifestFileName`、`volumeRelativePaths`、`volumeFileNames`、`totalVolumes`、`totalSizeBytes`、`snapshotCount`、`versions`、`downloadedOnly`、`maxVolumeSizeBytes`）。`downloadedOnly` 默认 `true`，为 `true` 时缺失磁盘文件的条目会被跳过，且若无任何可用 blob 则返回 `RUSTUP_EXPORT_BLOBS_EMPTY`。产物写入 `exports/`，文件名前缀 `rust-rsp-rustup-repository-v2-{%Y%m%d%H%M%S}-{uuid}`。

**导入** `POST /import`（multipart：`file` 必填、`selection` 可选 JSON）：流式解析 tar，校验顺序为「首条 manifest」→ 条目路径安全 → 重复条目 → 元数据条目 → blob 声明与摘要。落库在单个事务内完成：快照 upsert（`versionKey` 取 `requestedVersion` 的 dated 形式优先，否则取解析后版本）、包文件 upsert（内容冲突只计 `duplicateFiles` 并告警）、矩阵 upsert、发布目录 upsert、channel 指针 upsert（包内指针版本必须比本地指针更新才覆盖，更旧时跳过并告警，不得让 `stable`/`beta`/`nightly` 回退）、快照提升标记与本地指针校准（指针未指向的快照清空 `promoted_channel` 并回退 `release_status = 3`）、制品登记（`kind = 2`、`source = 4`）与快照计数刷新。响应为 `RustupSnapshotImportResponse[]`：`{snapshotId, version, importedFiles, skippedFiles, reusedFiles, metadataOnlyFiles, updatedMetadata, duplicateFiles, promotedChannels}`。

**导入后提升 channel**：`selection.promoteChannels` 非空时，每个导入完成的快照会依次尝试提升到列出的 channel（单文件、多卷包、多卷上传会话三条路径一致）。提升是尽力而为：目标 channel 尚无已提升指针、或已有指针但版本更旧时才写入；已存在同版本或更新版本时跳过且不覆盖（记录 `tracing::info`）。单个 channel 提升失败只记 `tracing::warn`，不影响导入结果，成功的 channel 记入响应的 `promotedChannels`。内网部署（`deployment.mode = intranet`）建议在导入时勾选 `stable`，否则 rustup 客户端在内网拿不到本地 manifest。

**导出选择细节**：
- `archiveFormats`（`string[]`，可选）取值 `xz`、`gz`、`zst`，缺省为 `["xz"]`；按包文件名后缀 `.tar.xz`、`.tar.gz`、`.tar.zst` 过滤，未列出的格式整行不进入包体。非法取值返回 `RUSTUP_EXPORT_ARCHIVE_FORMAT_INVALID`（400）。
- `versionSelections[].platformPresets` 与 `componentPresets`（`string[]`，可选）是平台组与组件组预设，仅在 `scope = 2`（指定维度）时展开：平台组展开成 host triple 白名单，组件组展开成 package 名白名单。平台组取值 `all`、`linux-x86_64`、`linux-aarch64`、`linux-other`、`windows-x86_64`、`windows-aarch64`、`windows-x86`、`macos`、`bsd-solaris`、`wasm`，导出页已改用 `platforms[].triple` 直接勾选并写入 `hostTriples`，`platformPresets` 仅作为后端兼容字段保留；组件组取值 `minimal`（rustc/cargo/rust-std）、`standard`（另含 rust-docs/rustfmt-preview/clippy-preview）、`full`（不限制组件）。未知名称返回 `RUSTUP_EXPORT_PRESET_INVALID`（400）。
- `all` 展开为 `*`，在 host/target/组件维度上一律放行；库内 `host_triple` 或 `target_triple` 本身为 `*` 的行（如 `rust-src`）同样被放行，不再被白名单误排除。WASM 目标在库中是独立 host 行，选择 `wasm` 预设即可覆盖。
- 同一 `storage_path` 在一个包内只写一份 blob（去重），重复行仍写入包内 `package-files` 元数据并计入 `metadataOnlyFiles`。
- 按平台与格式过滤后若无任何包文件，返回 `RUSTUP_EXPORT_BLOBS_FILTERED_EMPTY`（400，「按所选平台与压缩格式过滤后没有可导出的文件」）。

**导出预检** `POST /export-precheck`：请求体同 `RustupRepositoryExportSelection`，查询参数可带 `maxVolumeSizeBytes`；只做选材与体积统计，不写任何制品文件（也不写元数据临时文件），返回 `RustupExportPrecheck`：`{snapshotCount, versions, packageFiles, blobFiles, metadataOnlyFiles, blobBytes, estimatedBytes, maxVolumeSizeBytes?, estimatedVolumes?, selectedVersions, versionSelections}`。`estimatedVolumes` 为 `ceil(estimatedBytes / maxVolumeSizeBytes)`，未传 `maxVolumeSizeBytes` 时省略。

**导入筛选条件** `selection` 的字段与导出不同：含 `versionSelections`（`RustupVersionChainSelection[]`，每项 `version` 必填，可选 `scope`、`hostTriples`、`targetTriples`、`components`）与 `promoteChannels`（`string[]`，可选，取值 `stable`、`beta`、`nightly`）；带 `deny_unknown_fields`，出现其它字段即 400 `VALIDATION_FAILED`（单卷与多卷一致，不允许静默退化为全量导入）。命中筛选时元数据与 blob 都按下发白名单裁剪，未命中的 `blobs/**` 条目视为「按选择跳过」而非 `RUSTUP_REPOSITORY_V2_BLOB_UNDECLARED`。

**多卷导入** `POST /import-multivolume`（multipart：`manifest`、多个 `volumes`、可选 `selection`）：先按清单顺序校验每个分卷的大小与 SHA-256，再逐卷以 `strictBlobCompleteness = false` 解析，跨卷校验 `manifest`、元数据条目集合与 blob 声明集合完全一致、无重复 blob、无缺失 blob、`blobBytes` 与实测一致。

**多卷上传会话**（会话目录 `tmp/rustup-multivolume-upload/{uploadId}`，`uploadId` 为清单与筛选条件字节的 SHA-256 小写十六进制）：

1. `POST .../import-multivolume-sessions` 提交 `{manifest, selection}`，校验 `totalVolumes` 与 `volumes` 数量一致、索引连续、文件名安全、`sizeBytes > 0`、`sha256` 为 64 位十六进制；返回 `{uploadId, uploadedVolumes}`。
2. `POST .../{uploadId}/volumes/{volumeIndex}` 整卷上传（multipart 字段 `file`）：文件名必须与清单一致，请求体直接流式写到会话目录的暂存名 `volumes/{index}.tar.part.tmp-{uuid}`，写入后比对大小与 SHA-256，不符删除暂存文件并返回 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`；通过则一次原子改名就位为 `volumes/{index}.tar`。`uploadedVolumes` 只比对文件大小，不重算摘要。
3. **卷内分片**（单卷超过分片阈值或弱网需要断点续传时使用，与第 2 步二选一）：
   - `GET .../volumes/{volumeIndex}/chunks` 返回 `{uploadedChunks, uploadedBytes, totalChunks, totalBytes, chunkSize}`；`chunkSize` 固定取 `chunk_upload.default_chunk_size`（默认 `67108864`），`totalChunks = ceil(sizeBytes / chunkSize)`，客户端据此切片并跳过 `uploadedChunks` 中已完成的索引。
   - `POST .../volumes/{volumeIndex}/chunks/{chunkIndex}`（multipart 字段 `file`）上传单个分片，请求体直接流式写到 `volumes/{index}.tar.part.{chunkIndex}.tmp-{uuid}` 后原子改名为 `volumes/{index}.tar.part.{chunkIndex}`；同一索引重复上传覆盖旧内容。`chunkIndex` 必须落在 `0..totalChunks`，越界返回 `RUSTUP_UPLOAD_VOLUME_INVALID`（400，「分片索引超出本卷范围」）；分片全部落盘前整卷不算已上传，`uploadedVolumes` 保持不含该卷。
   - `POST .../volumes/{volumeIndex}/complete` 按索引顺序合并分片到暂存名，校验总字节数与清单 `sizeBytes` 一致、SHA-256 与清单一致后原子改名为 `volumes/{index}.tar` 并删除分片残留；分片缺号、总数不符或摘要不符分别返回 `RUSTUP_UPLOAD_INCOMPLETE`（409）与 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`（400）。该端点**只落盘不触发导入**。
   - `DELETE .../volumes/{volumeIndex}/chunks` 删除该卷全部分片，用于放弃续传重新开始。
4. `POST .../{uploadId}/complete` 校验分卷齐全后调用多卷导入，成功后删除会话目录；再次查询该会话返回 `RUSTUP_UPLOAD_NOT_FOUND`。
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

`/api/system/metrics` 返回主机资源与请求侧运行指标，字段全部为 camelCase：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `available` | bool | 主机指标是否采集成功；false 时各数值为 0、`disks` 为空 |
| `platform` | string | 平台标识，取值同 `std::env::consts::OS`（`linux`、`windows`） |
| `sampledAt` | string | 最近一次主机采样时间，RFC 3339 UTC |
| `startedAt` | string | 进程启动时间，RFC 3339 UTC |
| `uptimeSeconds` | int64 | 进程已运行秒数 |
| `host` | object | `hostName`、`osName`、`osVersion`、`kernelVersion`、`cpuArch`、`logicalCoreCount`、`physicalCoreCount`、`uptimeSeconds`（主机开机时长） |
| `cpu` | object | `usagePercent`（0..100 的双精度）与 `perCoreUsagePercent`（按逻辑核顺序） |
| `memory` | object | `totalBytes`、`usedBytes`、`availableBytes`、`swapTotalBytes`、`swapUsedBytes`（整机，不是进程） |
| `load` | object | `one`、`five`、`fifteen`；平台不支持时为 null |
| `disks` | array | 每项含 `name`、`mountPoint`、`fileSystem`、`kind`（`HDD`/`SSD`/`Unknown`）、`totalBytes`、`availableBytes`、`usedBytes`、`usagePercent`，按 `mountPoint` 升序 |
| `requests` | object | 请求侧指标，见下表 |

`requests` 字段：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `windowSeconds` | int64 | 滚动窗口长度，固定 60 |
| `windowRequests` | int64 | 窗口内请求数 |
| `qps` | number | 窗口内每秒请求数；进程运行不足 60 秒时按实际运行秒数折算 |
| `windowErrors` | int64 | 窗口内 4xx 与 5xx 响应数 |
| `windowErrorRatePercent` | number | 窗口内错误率，0..100 |
| `avgLatencyMs` | number | 窗口内平均响应耗时（毫秒） |
| `maxLatencyMs` | number | 窗口内最大响应耗时（毫秒） |
| `inFlight` | int64 | 当前并发处理中的请求数，含本次调用自身 |
| `totalRequests` | int64 | 进程启动以来累计请求数 |
| `totalErrors` | int64 | 进程启动以来累计失败请求数 |
| `totalErrorRatePercent` | number | 进程启动以来累计错误率，0..100 |
| `clientErrors` | int64 | 进程启动以来 4xx 累计数 |
| `serverErrors` | int64 | 进程启动以来 5xx 与内部错误累计数 |

口径说明：

- 指标在响应发出之前记录，因此**本次调用不计入 `windowRequests` 与 `totalRequests`**，只体现在 `inFlight`。
- 统计覆盖全部路径，包括未匹配路由的 404、认证拒绝的 401、请求超时与 panic 兜底产生的 500；访问 `/api/system/metrics` 自身也会被统计。
- 主机读数由后台循环按 `[metrics] sample_interval_ms`（默认 5000 毫秒，最小 200）周期采样，接口只返回最近一次快照，不触发实时采集；进程启动时会先同步采样一次。
- CPU 使用率依赖两次采样差值，服务刚启动的第一个采样周期内读数是自进程启动以来的平均值，第二个周期起才是真实瞬时值。
- 采样在 `tokio::task::spawn_blocking` 中执行，不阻塞异步线程。

`/api/system/memory` 返回进程内存快照：`available`、`platform`、可选 `rssBytes` / `virtualBytes` / `dataBytes` / `peakRssBytes`（字节）以及 `searchCacheEntries` / `searchCacheMaxEntries`（检索缓存当前条目数与单命名空间上限）。Linux 从 `/proc/self/status` 读取 VmRSS/VmSize/VmData/VmHWM；Windows 通过 `GetProcessMemoryInfo(PROCESS_MEMORY_COUNTERS_EX)` 读取：`rssBytes` = WorkingSetSize，`dataBytes` = PagefileUsage（提交电荷），`peakRssBytes` = PeakWorkingSetSize，`virtualBytes` = null（该计数器不提供虚拟大小）。不支持或未采集到时 `available = false` 且各指标为 null。

### 本地存储占用

`GET /api/system/storage` 有两个口径同时给出：存储根目录所在文件系统的整体容量，以及数据库登记的制品字节。**默认不遍历磁盘**，只有显式 `scan=true` 才递归遍历目录树取真实占用。

两种模式：

- `mode = "fast"`（缺省，低 IO）：一次 `statvfs` 取存储根目录所在文件系统的 `totalBytes` / `usedBytes` / `availableBytes`，再跑一条聚合 SQL 取各一级目录的登记字节与登记记录数；每个候选目录只做一次 `is_dir()` 判断。开销与 `data/` 规模无关，适合作前端轮询口径。此模式不遍历磁盘，因此 `totalBytes` / `managedBytes` 恒为 0、每个 `entries[].bytes` 恒为 0 且 `scanned = false`、`unregisteredBytes` 省略。`filesystem` 与 `databaseBytes` 两个字段仍然有效，这正是「本地磁盘实际使用情况」的主体。
- `mode = "scan"`（`scan=true`，深度诊断）：递归遍历 `storage.root` 下的 `cargo`、`rustup`、`exports`、`imports`、`tmp`，加上 `[local_scan] import_inbox_root` 指向的收件箱目录（为空时取 `storage.root/import-inbox`）与 `[logging] directory` 日志目录；后两者可能不在 `storage.root` 内，条目的 `external` 标记为 true。字节数取普通文件的 `metadata().len()` 累加，不含目录自身大小；符号链接、特殊文件、超过深度上限的目录与读取失败项只累加 `skippedCount`，不计入 `bytes`。单次遍历预算为 200000 个目录条目、12 层深度，超限即停止并把条目的 `truncated` 与响应的 `truncated` 置为 true。遍历在 `tokio::task::spawn_blocking` 中同步执行，不阻塞异步线程。

两种模式共有的约定：

- 返回的 `storageRoot` 与每个 `entries[].path` 都是绝对路径：扫描前先用 `std::fs::canonicalize` 规范化配置中的 `storage.root`、收件箱与日志目录（目录不存在或被拒绝时退回 `std::path::absolute`），`external` 判断也基于规范化后的路径，因此不会因符号链接或相对路径配置而误判。
- 深度扫描结果在进程内缓存，有效期由 `[storage].usage_cache_ttl_ms` 控制（默认 `60000` 毫秒，`0` 表示不缓存）。命中缓存时直接返回上一次快照，`cached` 为 `true`，`durationMs` 与 `scannedAt` 仍是生成该快照时的真实值（其余字段亦然），因此能看出「这份数据是什么时候扫的」。需要最新数据时带 `refresh=true` 强制重新遍历并刷新缓存；同一进程内的所有请求与前端定时刷新共享这一份缓存。低 IO 模式既不读也不写这份缓存。

响应字段（全部 camelCase）：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `storageRoot` | string | 存储根目录绝对路径 |
| `mode` | string | `"fast"`（低 IO，缺省）或 `"scan"`（深度扫描） |
| `filesystem` | object | 所在文件系统容量：`totalBytes`、`usedBytes`（总容量 − 空闲区块）、`availableBytes`（当前进程可写入余量，已扣除 root 保留区块）、`usagePercent`（0–100，总容量为 0 时为 0）；非 Unix 平台三项全为 0。两种模式都给出 |
| `entries` | array | 各目录占用，按 `bytes`、再按 `databaseBytes` 降序；每项含 `key`（cargo / rustup / exports / imports / import-inbox / tmp / logs）、`path`、`exists`、`bytes`、`fileCount`、`directoryCount`、`skippedCount`、`truncated`、`external`、`databaseBytes`（该目录的登记字节）、`scanned`（`bytes` / `fileCount` / `directoryCount` 是否来自真实遍历） |
| `totalBytes` | int64 | 存储根目录内各目录真实字节数之和（不含 `external` 条目）；低 IO 模式为 0 |
| `externalBytes` | int64 | 根目录之外目录的真实字节数之和；低 IO 模式为 0 |
| `databaseBytes` | int64 | 数据库登记的制品去重字节数，与 `/api/dashboard` 的 `storageBytes` 使用同一条 SQL；两种模式都给出 |
| `managedBytes` | int64 | `cargo` 与 `rustup` 的真实字节数之和；低 IO 模式为 0 |
| `unregisteredBytes` | int64，可缺省 | `managedBytes − databaseBytes`，正数表示磁盘上存在未被任何登记表引用的文件，负数表示登记值大于实际值（文件被外部删除）；仅 `mode = "scan"` 时出现，低 IO 模式省略该字段 |
| `truncated` | bool | 任一目录因预算耗尽被截断 |
| `cached` | bool | 本次响应是否直接复用缓存（`true` 表示这次没有重新扫描） |
| `durationMs` | int64 | 生成这份快照的耗时（毫秒，含数据库查询），命中缓存时保持原值 |
| `scannedAt` | string | 生成这份快照的扫描完成时间，RFC 3339 |

查询参数：

| 参数 | 类型 | 默认 | 含义 |
| --- | --- | --- | --- |
| `scan` | bool | `false` | 为 `true` 时递归遍历目录树统计真实占用，`mode` 变为 `"scan"` |
| `refresh` | bool | `false` | 仅深度扫描生效：忽略缓存强制重新扫描，并写回缓存 |

目录不存在时不报错，对应条目 `exists = false`、`bytes = 0`。接口需要数据库（登记值），未初始化时返回 `INTERNAL_ERROR`（500）。访问级别为只读（`SYSTEM_READ`，411）。

### 运行日志查看

`GET /api/system/logs` 列出 `[logging] directory`（默认 `./logs`）下的日志文件，返回 `{directory, items[]}`。`items` 每项为 `{name, sizeBytes, modifiedAt, compressed}`，按 `modifiedAt` 倒序；`compressed` 为 true 表示已归档为 `.log.gz`。只收 `rsp-YYYY-MM-DD[.N].log` 与 `.log.gz` 命名，其余文件、目录与符号链接一律忽略；目录不存在时返回空列表而不是报错。

`GET /api/system/logs/{file_name}` 返回指定文件尾部，返回 `{name, compressed, sizeBytes, returnedBytes, truncated, content}`。`maxBytes` 查询参数默认 65536、上限 1048576，超出按上限截断；`truncated` 表示 `returnedBytes < sizeBytes`。压缩归档先经 gzip 解压再取尾部，因此 `sizeBytes` 是压缩后的字节数。返回的 `content` 会剥离 ANSI 转义序列（CSI 与 OSC），因此 `returnedBytes` 是清洗后内容的字节数，可能小于实际读取的字节数；历史日志文件由早期版本写入、含终端颜色转义时，前端也不会再显示控制字符。文件名不在白名单或含路径分隔符时返回 `VALIDATION_FAILED`（400）；文件不存在返回 `SYSTEM_LOG_FILE_NOT_FOUND`（404）；读写失败返回 `SYSTEM_LOG_READ_FAILED`（500）。两个端点与其余 `/api/system/**` 路由一致，归入 `SYSTEM_READ`（411）只读权限：只读角色可查看，未登录请求被拒绝。文件读取在 `spawn_blocking` 中执行，不阻塞异步线程。

### 控制台与系统环境域实现约定

`GET /api/dashboard` 返回五项统计，全部为 `int64`：

| 字段 | 含义 | 计算方式 |
| --- | --- | --- |
| `cargoArtifacts` | Cargo crate 制品数 | `artifact.kind = 1` 计数 |
| `cargoRegistryVersions` | Cargo registry 版本数 | `crate_version` 计数 |
| `rustupArtifacts` | rustup 文件数 | `artifact.kind = 2` 计数 |
| `repositories` | 本地仓库数 | `repository` 计数 |
| `storageBytes` | 去重存储字节数 | `artifact`、`crate_version`、`rustup_package_file`、`proxy_cache_entry` 四表按 `storage_path` 去重取 `MAX(size_bytes)` 后求和 |

`storageBytes` 只统计 `storage_path` 非空且 `size_bytes` 非空的行，`COALESCE(SUM(...), 0)` 保证空库返回 `0`。

`GET /api/system/network-environment` 返回部署模式与四项能力开关：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `deploymentMode` | int | 1 auto、2 intranet、3 internet、4 mixed |
| `environment` | int | 0 unknown、1 intranet、2 internet、3 mixed、4 locked_offline |
| `offlineLock` | bool | 配置中的离线锁定 |
| `directUploadAllowed` | bool | 是否允许直传单个制品文件 |
| `onlineRustupAllowed` | bool | 是否允许在线 rustup 同步或下载 |
| `cargoProxyFetchAllowed` | bool | 是否允许代理回源拉取缺失缓存 |
| `detectedAt` | string | RFC 3339 UTC 计算时间 |
| `reasons` | string[] | 判断依据，按产生顺序排列 |

判定规则：

1. `offlineLock = true` 时 `environment` 恒为 `4`，三项能力全部为 `false`，并追加理由「offline-lock 已启用，所有直传和外联能力被强制关闭」。
2. 显式模式直接确定环境，理由分别为「配置指定 intranet 模式」「配置指定 internet 模式」「配置指定 mixed 模式」。
3. `auto` 模式未启用 `deployment.network_probe_enabled` 时返回 `0`，理由「auto 模式未启用网络探测，按未知内网安全策略处理」。
4. `auto` 模式探测目标优先取已启用的代理仓库端点，缺失时回退到 `proxy.cargo.upstream_index`、`proxy.cargo.upstream_crates`、`proxy.rustup.dist_server`、`proxy.rustup.update_root`；全部不可达为内网、全部可达为外网、部分可达为混合；无目标时返回 `0`，理由「没有配置可探测上游，按未知内网安全策略处理」。
5. `directUploadAllowed` 仅在 `internet` 或 `mixed` 环境且开关开启时为 `true`。
6. `onlineRustupAllowed`、`cargoProxyFetchAllowed` 要求部署模式非 `intranet`、环境不是 `locked_offline` 或 `unknown`，且对应开关开启。
7. 探测使用 `HEAD` 请求，单次超时取 `deployment.probe_timeout_ms`（默认 `2000` 毫秒，`0` 回退 `5000`），状态码 `200..500` 视为可达；受部署模式能力约束的端点直接判定为不可达。
8. 多目标探测并发执行（`join_all`），总耗时约等于最慢的一个目标而不是逐个累加；`reasons` 仍按目标顺序输出，便于比对。
9. 探测结果按 `deployment.probe_cache_ttl_ms` 进程级缓存（默认 `300000` 毫秒，`0` 表示不缓存）。缓存过期后接口先返回上一轮结果并在后台异步刷新（stale-while-revalidate），因此存在过期旧值时该端点不会因上游探测而阻塞；只有进程内首次判定且无任何历史值时才同步等待探测。
10. 服务启动后由后台任务立即预热一次，并每 `probe_cache_ttl_ms / 2`（最小 `10000` 毫秒）刷新一次，正常情况下缓存始终有效或可回退。

### 任务域实现约定

`GET /api/jobs` 支持 `page`、`size`、`type` 三个查询参数：

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `page` | `1` | 从 1 开始，小于 1 按 1 处理 |
| `size` | `20` | 上限 `100`，超出按上限处理 |
| `type` | 不传 | 任务类型过滤；传入未知值返回 `VALIDATION_FAILED` |

排序固定为 `created_at DESC, id DESC`，以 `id` 兜底保证同毫秒创建的任务顺序稳定。

`JobResponse` 字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | int64 | 任务 ID |
| `type` | int | 任务类型，见 [enums.md](enums.md#任务) |
| `status` | int | 任务状态，见 [enums.md](enums.md#任务) |
| `title` | string | 任务标题 |
| `progress` | int | 进度百分比 `0..100` |
| `requestJson` | string? | 创建请求快照 |
| `resultJson` | string? | 执行结果快照 |
| `errorMessage` | string? | 失败原因 |
| `createdAt` | string | RFC 3339 UTC |
| `updatedAt` | string | RFC 3339 UTC |

`GET /api/jobs/{jobId}` 查不到返回 `404` + `JOB_NOT_FOUND`。

`POST /api/jobs/rustup-sync` 创建 rustup 同步任务，请求体与 `POST /api/rustup/sync-tasks` 相同：

1. 先校验当前部署模式允许在线 rustup 同步，`offline_lock` 或内网模式返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`。
2. 委托 rustup 同步任务服务创建任务并排队执行，参数校验失败的错误码与 `POST /api/rustup/sync-tasks` 完全一致（如 `RUSTUP_VERSION_INVALID`、`RUSTUP_SYNC_PROXY_REQUIRED`）。
3. 返回通用任务记录 `JobResponse`（`type = 1`），而不是同步任务视图；需要任务明细时再查 `GET /api/rustup/sync-tasks/{taskId}`。

任务执行由进程内队列承担：`job_queue.enabled = true` 时按 `type` 注册的处理器在 `worker_count` 并发上限内执行，处理器异常退出按 `retry_count` 重试；队列不可用（容量已满或类型未注册处理器）返回 `503` + `JOB_QUEUE_UNAVAILABLE`。

### 管理端会话与访问级别

管理端认证采用「角色 = 访问级别 + 权限集合」模型：访问级别（`AccessLevel`，定义在
`crates/rsp-common/src/auth.rs`）决定**页面入口**，权限集合（`Permission`，23 项，定义在
`crates/rsp-common/src/permission.rs`）决定**接口是否放行**。完整权限目录、令牌格式与
配置兼容规则见 [auth.md](auth.md)。

| 级别 | int code | 内置角色编码 | 说明 |
| --- | --- | --- | --- |
| ANONYMOUS | 0 | `anonymous`（非真实角色） | Cargo 检索与 rustup 检索（`/api/cargo/**`、`/api/rustup/dist|update/**`、`/api/rustup/snapshots/**`）、健康检查、会话端点 |
| VIEWER | 1 | `viewer`（配置别名 `VIEWER`、`READONLY`、`READ_ONLY`） | 只读 11 项权限：仪表盘、指标、内存、日志、任务与仓库列表、Cargo 用户、快照、制品、Webhook 与账号只读 |
| OPERATOR | 2 | `operator`（配置别名 `OPERATOR`） | 19 项权限：只读全集 + 全部写操作，不含用户与角色管理 |
| SUPER_ADMIN | 3 | `super_admin`（配置别名 `SUPER_ADMIN`、`SUPERADMIN`、`ADMIN`） | 23 项权限全集，含用户与角色管理 |

自定义角色由 `POST /api/admin/roles` 创建，级别与权限集合可自由组合；用户通过
`admin_user.role_code` 绑定角色，登录后权限集合即为该角色的 `permissions`。

凭据来源，优先级从上到下：

1. 数据库 `admin_user`：登录名 + Argon2id 口令校验通过后，按其`role_code` 解析级别与权限。
2. 配置 `[admin.auth].users`：每项 `username` + `password` + `role`，`role` 只接受
   `super_admin` / `operator` / `viewer`（大小写不敏感），权限取内置角色预设。
3. 配置 `[admin.auth].username` + `password`：预置超级用户，固定 `super_admin`。
4. 配置 `[admin.auth].token`：兼容存量部署的共享令牌，校验通过后视作 `super_admin`。

数据库不可用时认证层按 `fallback_permissions(role_code)` 兜底：内置角色取预设，未知编码按只读处理。

`/api/admin/session` 与 `/api/health` 始终公开，否则无法登录。

| 方法 | 行为 |
| --- | --- |
| `GET` | 返回 `{enabled, authenticated, username, role, roleCode, level, permissions}`；认证关闭时为 `{false, true, null, "SUPER_ADMIN", "super_admin", 3, [23 项]}` |
| `POST` | 请求体 `{username, password}` 或 `{token}`；校验通过后写 `Set-Cookie` 并返回同一视图，认证关闭时不写 Cookie |
| `DELETE` | 清空会话 Cookie，返回匿名视图 `{enabled, authenticated: false, username: null, role: "ANONYMOUS", roleCode: "anonymous", level: 0, permissions: []}` |

`role` 是级别名称（`ANONYMOUS`/`VIEWER`/`OPERATOR`/`SUPER_ADMIN`），`roleCode` 是角色编码，
`permissions` 是升序 int code 数组；前端用它决定菜单与按钮，服务端仍以中间件判定为准。

登录校验规则：

1. 既无 `username` 也无 `token` → `400` + `VALIDATION_FAILED`，消息「管理端用户名不能为空」或「管理端 token 不能为空」。
2. 有 `username` 无 `password` → `400` + `VALIDATION_FAILED`，消息「管理端口令不能为空」。
3. 认证关闭（`admin.auth.enabled = false`）→ 直接返回超级用户视图，不写 Cookie。
4. 认证启用时按「数据库 `admin_user` → 配置 `users` → 配置 `username`/`password`」顺序匹配账号；
   数据库账号比对 Argon2id 摘要，配置账号按原始字节常量时间比较；全部失败 `401` + `ADMIN_UNAUTHORIZED`。
5. 数据库账号 `enabled = false` 按认证失败处理（`401`），并立即作废旧会话；命中后异步回写 `last_login_at`。

会话 Cookie 格式：

```text
{cookie_name}=v1.{expires_at}.{hex(role_code)}.{hex(username)}.{hex(hmac_sha256)}; HttpOnly; SameSite=Strict; Path=/; Max-Age={session_ttl_ms / 1000}
```

第二段是角色编码的 UTF-8 十六进制（不是 int code），解码后查 `admin_role` 得到级别与权限，
因此**角色收权在下一次请求立即生效**，无需等会话过期；账号删除或停用同样即时失效。
会话令牌是无状态签名串，签名密钥由 `admin.auth` 下的凭据（`token`/`username`/`password`/`cookie_name`/`users`）
派生，改动任一凭据即让旧会话失效；`admin.auth.cookie_secure = true` 时追加 `; Secure`；登出时 `Max-Age=0`。

鉴权在中间件里按「权限优先、级别兜底」两段执行（`crates/rsp-api/src/auth.rs` +
`crates/rsp-api/src/permission.rs`）：

1. 未认证：先判 `ALWAYS_PUBLIC_PATTERNS`（`/api/admin/session`）与 `ANONYMOUS_PATTERNS`，放行则继续；
   否则返回 `401` + `ADMIN_UNAUTHORIZED`。
2. 已认证且 `required_permission(method, path)` 返回 `Some(p)`：只判 `principal.permissions.contains(p)`，
   不含则 `403` + `ADMIN_FORBIDDEN`（消息「当前账号权限不足」）。级别不参与。
3. 未登记权限的路径：按 `required_level(method, path)` 求需要的级别，`principal.level.allows(required)` 为假则 `403`。

「路径 → 权限」映射覆盖全部业务前缀（`required_permission` 返回 `None` 的只有匿名段与
`/api/cargo/**` 协议路径，后者由 Cargo 自身的 token 机制保护）：

| 路径前缀 | 只读方法 | 写方法 |
| --- | --- | --- |
| `/api/admin/cargo-users` | 201 `CARGO_USER_READ` | 202 `CARGO_USER_WRITE` |
| `/api/admin/users` | 601 `USER_READ` | 602 `USER_WRITE` |
| `/api/admin/roles` | 611 `ROLE_READ` | 612 `ROLE_WRITE` |
| `/api/repositories`、`/api/proxy-repositories` | 101 `REPOSITORY_READ` | 102 `REPOSITORY_WRITE` |
| `/api/cargo-repositories`、`/api/cargo/*/versions`、`/api/cargo/*/indexes/rebuild` | 211 `CARGO_REPOSITORY_READ` | 212 `CARGO_REPOSITORY_WRITE` |
| `/api/rustup-repositories` | 311 `RUSTUP_REPOSITORY_READ` | 312 `RUSTUP_REPOSITORY_WRITE` |
| `/api/rustup`（其余） | 301 `RUSTUP_READ` | 302 `RUSTUP_WRITE` |
| `/api/jobs` | 401 `JOB_READ` | 402 `JOB_WRITE` |
| `/api/local-scans` | 411 `SYSTEM_READ` | 412 `SCAN_WRITE` |
| `/api/artifacts` | 421 `ARTIFACT_READ` | 422 `ARTIFACT_WRITE` |
| `/api/webhooks` | 501 `WEBHOOK_READ` | 502 `WEBHOOK_WRITE` |
| `/api/chunk-uploads` | 511 `CHUNK_UPLOAD`（不分方法） | 511 `CHUNK_UPLOAD` |
| `/api/dashboard`、`/api/system` | 411 `SYSTEM_READ`（不分方法） | 411 `SYSTEM_READ` |

未登记权限的路径仍按级别兜底：先判 `SUPER_ADMIN_PATTERNS`，再判 `ANONYMOUS_PATTERNS`，
剩余路径 `GET`/`HEAD`/`OPTIONS` 要求 `VIEWER`，其余要求 `OPERATOR`。

| 级别 | 路径模式 |
| --- | --- |
| 始终公开 | `/api/admin/session`、`/api/health` |
| 匿名 | `/api/cargo/**`（除下两行）、`/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/snapshots/**` |
| 超级用户（含匿名前缀内的管理动作） | `/api/admin/**`、`/api/repositories/**`、`/api/proxy-repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`、`/api/webhooks/**`、`/api/cargo/*/versions`、`/api/cargo/*/indexes/rebuild` |
| 只读 / 写 | 其余路径：`GET` 等只读方法为 VIEWER，写方法为 OPERATOR（如 `/api/jobs/**`、`/api/rustup/sync-tasks/**`、`/api/local-scans/**`、`/api/system/**`、`/api/dashboard/**`） |

凭据缺失或无效返回统一错误体（`{code, message, requestId, timestamp}`）+ `401` + `ADMIN_UNAUTHORIZED`；
凭据有效但权限或级别不足返回 `403` + `ADMIN_FORBIDDEN`；两者都带 `x-request-id` 响应头，
失败消息由 `admin.auth.verbose_error` 决定（`true` 为中文说明，`false` 为 `Unauthorized` / `Forbidden`）。

### 任务生命周期实现约定

`rsp-platform::job::JobLifecycle` 是 `job` 表状态迁移的唯一入口，业务服务不得自行拼接状态更新 SQL。

| 方法 | 前置状态 | 结果 |
| --- | --- | --- |
| `create` | — | 插入 `status = 1`、`progress = 0` 的记录 |
| `mark_running` | `1` | `status = 2`，`progress` 限制在 `1..=99` |
| `update_progress` | `2` | 仅更新 `progress`，限制在 `0..=100` |
| `mark_success` | `2` | `status = 3`、`progress = 100`、清空 `errorMessage` |
| `mark_failed` | `2` | `status = 4`、`progress = 100`、写入 `errorMessage` |
| `mark_pending_failed` | `1` | `status = 4`、`progress = 100`，用于调度提交失败兜底 |
| `mark_canceled` | `1` 或 `2` | `status = 5` |
| `apply_snapshot` | 任意 | 覆盖状态、进度、结果与错误；只更新 `type` 与期望类型一致的行 |

全部迁移都以条件更新（`WHERE status = ...`）实现，返回 `bool` 的方法表示本次调用是否真正改变了状态；重复回调与并发取消不会覆盖已进入终态的任务。`is_terminal(3|4|5)` 为 `true`，未知状态码返回 `false`。

### Cargo registry 协议实现约定

`/api/cargo/{registry}/...` 是 Cargo 客户端协议，**不使用统一响应包装**：

| 场景 | 状态码 | 响应体 |
| --- | --- | --- |
| `config.json` 成功 | 200 | `{"dl":"...","api":"...","auth-required":false}` |
| 索引成功 | 200 | 每行一个索引 JSON，`Content-Type: text/plain; charset=utf-8` |
| 条件请求命中 | 304 | 空体，仍带 `ETag` 与 `Last-Modified` |
| 任何失败 | 错误码对应状态码 | `{"errors":[{"detail":"<message>"}]}` |

字段与规则：

| 项 | 值 |
| --- | --- |
| `api` | `{baseUrl}/api/cargo/{registry}` |
| `dl` | `{api}/api/v1/crates/{crate}/{version}/download` |
| `auth-required` | 取 `cargo.auth.enabled`，字段名带连字符 |
| `baseUrl` | `server.public_base_url` 优先；为空时由 `Host`（或 `x-forwarded-host`，`server.forward_headers` 为真时）推导 |
| `registry` 缺省 | 空或空白回退 `hosted` |
| `registry` 约束 | 小写后只允许 `[a-z0-9_-]`，最长 64，否则 `CARGO_REGISTRY_INVALID` |
| 索引路径 | 必须与 crate 名称按 1/2/3/≥4 规则推出的路径一致，否则 `CARGO_INDEX_PATH_MISMATCH` |
| 索引排序 | yanked 升序 → 版本降序（SemVer）→ 版本忽略大小写升序 |
| 索引过滤 | 排除 `source = 4`（代理缓存）的版本记录 |
| ETag | `"<正文 SHA-256 十六进制>"` |
| 缓存 | 进程内 5 秒 TTL（写入起算），最多 512 条、64 MiB，超限按最近使用 LRU 逐条淘汰；缓存键为 `{registry}:{index-path}`，publish 与 yank 只失效对应 crate 的键 |
| 缺失 crate | `CRATE_INDEX_NOT_FOUND`（404） |

上游代理索引通过 `ProxyIndexProvider` 注入；生产装配使用 `CargoProxyIndexProvider`，
从 `cargo/proxy-cache/{registry}/index/{indexPath}` 读取上游索引正文并与本地版本合并，本地版本优先。

### Cargo 下载与 yank 实现约定

crate 文件下载复用通用文件响应器（`crates/rsp-api/src/file_response.rs`），返回 Cargo 原生二进制流：

| 项 | 值 |
| --- | --- |
| `Content-Type` | `application/gzip` |
| `Content-Disposition` | `attachment; filename="<crate>-<version>.crate"` |
| `ETag` | `"<sha256>"`，取 `crate_version.sha256` |
| `Accept-Ranges` | `bytes` |
| `Last-Modified` | 取存储文件 mtime，秒级截断 |
| 条件请求 | `If-None-Match` 命中返回 304；`If-Modified-Since` 在无 `If-None-Match` 时生效 |
| Range 请求 | 支持 `bytes=a-b` 与 `bytes=-n`，返回 206 与 `Content-Range: bytes a-b/total` |
| 非法 Range | 返回 416 与 `Content-Range: bytes */total` |
| 版本缺失 | `CRATE_VERSION_NOT_FOUND`（404，「crate 版本不存在」） |
| 文件缺失 | `CRATE_FILE_NOT_FOUND`（404） |

版本查找规则：先按 `(registry_code, crate_name, crate_version)` 精确匹配，未命中再按 `semver_key`（去掉 `+build`）匹配；均排除 `source = 4`（代理缓存）记录，因此代理缓存版本不会通过 hosted 下载入口暴露。

`cargo.merge.proxy-index-enabled = false` 时，sparse index 只输出本地版本、宿主下载入口也不再回源代理（直接返回 `CRATE_VERSION_NOT_FOUND`），但 `/proxy/**` 与 `/proxy-api/**` 两条代理通道仍按原样工作。索引合并与下载回源必须同时开关，否则会出现「索引里有版本但下载 404」。

yank 与 unyank 为 `DELETE` / `PUT .../api/v1/crates/{name}/{version}/{yank|unyank}`：

| 项 | 值 |
| --- | --- |
| 成功响应 | `{"ok":true}` |
| 副作用 | 更新 `crate_version.yanked` 与 `updated_at`，随后按 crate 精确失效该 crate 的索引缓存（`invalidate_crate`，不影响同 registry 其他 crate） |
| 版本缺失 | `CRATE_VERSION_NOT_FOUND`（404） |
| 错误格式 | 与其余 Cargo 端点一致，`{"errors":[{"detail":"..."}]}` |

### Cargo 代理索引与代理下载实现约定

| 端点 | 行为 |
| --- | --- |
| `GET /api/cargo/{registry}/proxy/{*indexPath}` | 回源 `CARGO_INDEX` 端点并落盘到 `cargo/proxy-cache/{registry}/index/{indexPath}`，返回 `text/plain; charset=utf-8` 原文，带 `ETag`/`Last-Modified`，支持 304 |
| `GET /api/cargo/{registry}/proxy-api/v1/crates/{name}/{version}/download` | 回源 `CARGO_CRATES` 端点落盘到 `cargo/proxy-cache/{registry}/crates/{name}/{name}-{version}.crate`，返回 `application/gzip` 文件流，附 `Cache-Control: public, max-age=31536000, immutable` |
| `GET /api/cargo/{registry}/api/v1/crates/{name}/{version}/download` | 本地未命中且返回 `CRATE_VERSION_NOT_FOUND` 时自动回退代理下载，命中后同样附不可变缓存头 |

规则：

- 代理索引正文超过 `cargo.merge.proxy_index_max_bytes`（默认 8388608）或内容空白视为缺失；
- 回源错误码 `PROXY_UPSTREAM_NOT_FOUND`、`PROXY_UPSTREAM_MISSING`、`PROXY_CACHE_MISSING_INTRANET`、`DEPLOYMENT_PROXY_FETCH_DISABLED` 在合并索引场景降级为「无上游内容」，在 `/proxy/...` 端点直接返回该错误；
- 代理缓存命名空间：索引 `CARGO_INDEX = 2`（TTL 取 `proxy.cache.cargo_index_ttl_ms`，默认 30 分钟，source-bound），crate 文件 `CARGO_CRATE = 3`（不可变，TTL 36500 天）；
- 首次回源下载 crate 后登记 `crate_version`（`source = 4`）与 `artifact`（`kind = 1`、`source = 3`），并把 `proxy_cache_entry.domain_registered` 置真，登记失败只记录日志、不影响文件可用；
- 代理下载期望摘要取自本地代理索引缓存中该版本的 `cksum`，缺失则不校验；大小不一致返回 `STORAGE_SIZE_MISMATCH`；
- 内网模式（`offline_lock = true` 或 `environment = 1`）缺缓存返回 `PROXY_CACHE_MISSING_INTRANET`，不回源。

### Cargo 发布、owner 与用户实现约定

`PUT /api/cargo/{registry}/api/v1/crates/new` 采用 Cargo 原生长度前缀协议：

| 段 | 说明 |
| --- | --- |
| 元数据长度 | 小端 `u32`，上限 1 MiB，超限 `CRATE_METADATA_TOO_LARGE` |
| 元数据 JSON | `CargoPublishMetadata`，缺少 `name`/`vers` 返回 `CRATE_METADATA_MISSING` |
| crate 长度 | 小端 `u32`，上限 256 MiB，超限 `CRATE_FILE_TOO_LARGE` |
| crate 字节 | gzip + tar，服务端落盘后读包内 `Cargo.toml` |
| 长度不足 | `CRATE_PUBLISH_BODY_TRUNCATED`（「Cargo publish 请求体长度不完整」） |
| 尾部多余字节 | `CRATE_PUBLISH_BODY_TRAILING` |

请求体按流式解析：crate 内容分块写入 `data/tmp` 下的临时文件，内存占用与上传体积无关；路由层请求体上限为 `269484040` 字节（元数据 1 MiB + crate 256 MiB + 8），不读取 `server.request_body_limit_bytes`。

发布流程：获取并发许可 → 校验元数据 → 读包内 `Cargo.toml` 并比对名称与版本（不一致 `CRATE_METADATA_MISMATCH`）→ owner 权限校验 → 按 `semver_key` 查重（存在 `CRATE_VERSION_EXISTS`）→ 落盘到 `cargo/hosted/{registry}/{crate}/{version}/{uuid}-{crate}-{version}.crate` → 单事务写入 `crate_version`、`cargo_crate_owner` 与 `artifact`（按 `(kind=1, sha256)` 去重，`source=5`，owner 与 artifact 均用 `ON CONFLICT DO NOTHING` 保持幂等）→ 按 crate 精确失效 sparse index 缓存。事务失败会删除已落盘文件。

并发准入：本端点在进程内持有并发许可，许可数为 `database.max_connections` 的 60%（向下取整，至少 1，默认 20 连接时 12）。许可耗尽时直接返回 HTTP 429 与错误码 `CARGO_PUBLISH_CONCURRENCY_LIMIT`，不排队等待数据库连接。详见 [../decisions/0004-cargo-publish-admission.md](../decisions/0004-cargo-publish-admission.md)。

响应为 `{"warnings":{"invalid_categories":[],"invalid_badges":[],"other":[]}}`：分类不在内置 crates.io 分类表（59 个 slug）时原样回传；徽章地址只收集含 `://` 的字符串，非 `https://` 开头即告警。

owner 端点：

| 端点 | 行为 |
| --- | --- |
| `GET .../crates/{crate}/owners` | 按 `owner_login` 升序返回 `{"users":[{"id":1,"login":"alice"}]}`；crate 不存在 `CRATE_INDEX_NOT_FOUND` |
| `PUT .../owners` | 请求体 `{"users":["login"]}`；空列表 `CARGO_OWNER_USERS_REQUIRED`；无权限 `CARGO_OWNER_FORBIDDEN`；用户不存在或禁用 `CARGO_USER_NOT_FOUND`；成功返回 `{"ok":true,"msg":"..."}` |
| `DELETE .../owners` | 删除后至少保留一个 owner，否则 `CARGO_OWNER_LAST` |

`GET .../api/v1/me` 返回当前 token 对应用户，不含 `token` 字段；未认证返回 `CARGO_AUTH_REQUIRED`。

Cargo 用户管理端点（管理端统一响应包装）：

| 端点 | 行为 |
| --- | --- |
| `POST /api/admin/cargo-users` | 创建用户并返回一次性明文 token（UUID v4），库内只存 SHA-256 |
| `GET /api/admin/cargo-users?page&size` | 按 `created_at DESC, id DESC` 分页，全部省略 token |
| `GET /api/admin/cargo-users/{username}` | 详情，省略 token |
| `POST /api/admin/cargo-users/{username}/regenerate-token` | 重置 token 并返回新明文 |
| `PUT /api/admin/cargo-users/{username}/enable` 与 `disable` | 返回「用户已启用」/「用户已禁用」 |
| `PATCH /api/admin/cargo-users/{username}` | 更新描述，返回「用户信息已更新」 |
| `DELETE /api/admin/cargo-users/{username}` | 先清理 `cargo_crate_owner` 再删用户，返回「用户已删除」 |

用户名校验：3–128 字符且只允许 `[A-Za-z0-9_-]`；描述最多 512 字符。

Cargo token 认证中间件（`crates/rsp-api/src/cargo_auth.rs`）只作用于 `/api/cargo/{registry}/...`：

| 项 | 值 |
| --- | --- |
| 免认证路径 | `config.json`、`proxy/config.json`、`login`、`versions`、`indexes/rebuild` |
| 开关 | `cargo.auth.enabled`，关闭时全部放行 |
| 缺少凭据 | 403 `CARGO_AUTH_REQUIRED`，detail 为 `Missing Authorization header` |
| 凭据无效 | 403 `CARGO_AUTH_INVALID`，detail 为 `Invalid or disabled token` |
| 响应体 | 与其余 Cargo 端点一致，`errors[0].detail` 为错误码；`verbose_error` 为真时追加 `: <detail>` |
| 响应头 | `WWW-Authenticate: Cargo login_url="<url>"`，URL 中引号替换为 `%22` |
| login_url | 配置非空则替换 `{registryCode}` 占位符，否则 `{baseUrl}/api/cargo/{registry}/login` |
| last_used_at | `cargo.auth.update_last_used_time` 为真且距上次更新超过 10 分钟时刷新，失败仅告警 |
| 明文兼容 | 先按 SHA-256 摘要查，未命中再按明文查并自动升级为摘要 |

`GET /api/cargo/{registry}/login` 返回纯文本说明，指引管理员在管理端生成 token 后执行 `cargo login`。

### Cargo 检索与版本列表实现约定

| 端点 | 返回格式 | 说明 |
| --- | --- | --- |
| `GET /api/cargo/{registry}/api/v1/crates?q&per_page` | Cargo 原生 JSON | 只检索本地版本（`source <> 4`） |
| `GET /api/cargo/{registry}/proxy-api/api/v1/crates?q&per_page` | Cargo 原生 JSON | 只检索代理缓存（`source = 4`） |
| `GET /api/cargo/{registry}/versions?keyword&page&size` | 统一 `ApiResult<PageResult>` | 管理端版本列表 |
| `GET /api/cargo/{registry}/proxy/config.json` | Cargo 原生 JSON | 代理客户端配置 |

检索规则：

- `per_page` 缺省 10，上限 100，非正数回退缺省值。
- 两阶段查询：先 `SELECT DISTINCT crate_name ... ORDER BY crate_name ASC LIMIT n`，再只取这些 crate 的版本行，避免全表扫描。
- 每个 crate 选版本时优先未 yanked 的最高版本，全部 yanked 时退回最高版本；结果按 crate 名忽略大小写升序。
- `meta.total` 为该过滤条件下的 `COUNT(DISTINCT crate_name)`，可能大于本次返回条数。
- 代理检索不转发上游搜索，避免 hosted 私有 crate 与代理缓存互相泄漏。

版本列表规则：

- `page` 缺省 1、`size` 缺省 20 上限 100；`keyword` 非空时对 `crate_name`、`crate_version`、`sha256` 做小写模糊匹配。
- 排序固定 `updated_at DESC, id DESC`。
- 返回字段：`id`、`registryCode`、`crateName`、`crateVersion`、`yanked`、`sizeBytes`、`sha256`、`source`、`createdAt`、`updatedAt`、`license`、`licenseFile`、`readme`、`documentation`、`homepage`、`repository`、`keywords`、`categories`、`publisher`、`downloads`、`lastDownloadedAt`。
- 元数据来源：`license`、`licenseFile`、`readme`、`documentation`、`homepage`、`repository`、`keywords`、`categories` 均取自 crate 包内 `Cargo.toml` 的 `package` 段；`publisher` 为发布者登录名（导入、代理与本地扫描来源为空）；`downloads` 与 `lastDownloadedAt` 由下载接口累加，每次成功下载 +1，失败不影响下载响应。

代理 `config.json` 规则：

- `api` = `{baseUrl}/api/cargo/{registry}/proxy-api`；`dl` = `{api}/v1/crates/{crate}/{version}/download`。
- `auth-required` 与普通 `config.json` 一致，取 `cargo.auth.enabled`。
### Cargo 索引重建实现约定

`POST /api/cargo/{registry}/indexes/rebuild` 返回统一 `ApiResult<CargoIndexRebuildResponse>`，字段定义：

| 字段 | 含义 |
| --- | --- |
| `registryCode` | 规范化后的 registry 编码 |
| `crateCount` / `versionCount` | 写入物理索引的 crate 数与版本数 |
| `indexRoot` | 物理索引相对路径，固定 `cargo/index/{registry}` |
| `scannedFileCount` | 扫描到的 `.crate` 文件数 |
| `registeredVersionCount` / `refreshedVersionCount` | 补登记与刷新条数 |
| `skippedFileCount` / `failedFileCount` | 跳过与解析失败条数 |
| `validatedVersionCount` / `invalidVersionCount` / `prunedVersionCount` | 校验、不可用与修剪条数 |

重建规则：

- 扫描根目录顺序固定：`cargo/{registry}/uploads`、`cargo/hosted/{registry}`、`cargo/mirror/{registry}`、`cargo/proxy-cache/{registry}/crates`；hosted 追加 `cargo/hosted/imports`，其余追加 `cargo/{registry}/imports`。
- 文件路径推断的 registry 与请求不一致时计入 `skippedFileCount`，不写库。
- artifact 按 `(kind=1, sha256)` 去重：已存在且存储路径可用时保留原路径，否则改用当前相对路径；字段有变化才更新。
- 版本已存在且 SHA-256 不同、旧文件仍可用时跳过，避免覆盖正常记录。
- 校验阶段取 `source <> 4` 的全部版本，存储路径为空、文件缺失、包内名称或版本不一致都判定不可用并直接删除记录。
- 物理索引先写 `cargo/index/{registry}.staging-{uuid}`，再备份旧目录、原子替换；失败时回滚并清理 staging。空 registry 也必须创建目录。
- 重建成功后服务端主动失效该 registry 的内存索引缓存（`invalidate`，整 registry 全清），保证下一次读取拿到新内容；单次 publish 与 yank 走 `invalidate_crate` 精确失效。

### Cargo 仓库离线包实现约定

`/api/cargo-repositories/**` 属管理端接口，受 `admin.auth` 保护，返回统一响应包装或二进制流。

| 端点 | 响应 | 说明 |
| --- | --- | --- |
| `GET /api/cargo-repositories/{registryCode}/export` | 二进制 `application/octet-stream` | 查询参数 `packageName`、`packageVersion`、`source`、`strict`（缺省 `true`）；不返回 ETag |
| `POST /api/cargo-repositories/{registryCode}/import` | `ApiResult<ArtifactImportResponse>` | multipart 字段名固定 `file` |
| `POST /api/cargo-repositories/{registryCode}/import-multivolume` | `ApiResult<ArtifactImportResponse>` | multipart 字段名 `manifest`（唯一）与 `volumes`（可重复），按清单顺序使用 |
| `POST /api/cargo-repositories/{registryCode}/bundles/pack` | 二进制 `application/octet-stream` | multipart 字段名固定 `files`，可重复；非 `.crate`、元数据损坏、文件名与元数据不符、重复版本的条目逐个跳过，跳过数量与明细通过响应头 `x-pack-skipped-count` / `x-pack-skipped-files` 回传 |
| `POST /api/cargo-repositories/bundles/pack` | 二进制 `application/octet-stream` | 兼容入口，路径不含 registry 编码时取默认值 `hosted` |
| `POST /api/cargo-repositories/export-tasks` | `ApiResult<JobResponse>` | 请求体 `CreateCargoExportTaskRequest`，省略 body 等价于默认值；带 `maxVolumeSizeBytes` 时切分为多卷 |
| `GET /api/cargo-repositories/export-tasks/{jobId}` | `ApiResult<JobResponse>` | 任务详情 |
| `GET /api/cargo-repositories/export-tasks/{jobId}/download` | 二进制 | 主制品；任务未成功返回 `CARGO_EXPORT_TASK_NOT_READY`（409） |
| `GET /api/cargo-repositories/export-tasks/{jobId}/artifacts/{fileName}/download` | 二进制 | 单个制品，ETag 为 `"<sha256>"` |

导入与打包端点按 `server.request_body_limit_bytes`（默认 8 GiB）放开请求体上限，覆盖 axum 默认的 2 MiB。

打包端点面向「整目录上传」：浏览器 `webkitdirectory` 选择目录后会递归提交全部文件，因此服务端不再对单个非法文件报错，而是跳过并继续。全部文件都被跳过时返回 `CARGO_REPOSITORY_PACK_EMPTY`（400），消息中带「已跳过 N 个文件」。跳过明细的响应头约定：

- `x-pack-skipped-count`：被跳过的文件数量（十进制整数），为 0 时不出现。
- `x-pack-skipped-files`：跳过明细，多条以 `\n` 分隔，每条形如 `文件名%3A 原因`，整体按 UTF-8 百分号编码（仅保留 `A-Za-z0-9-_.~`），前端 `decodeURIComponent` 后按 `": "` 拆分为文件名与原因。
- 首条命中者胜出：同名文件先进入包的条目会被保留，后续同版本条目计入跳过。

Cargo 发布端点 `PUT /api/cargo/{registryCode}/api/v1/crates/new` 按 Cargo 协议自身的上限放开请求体，不读取 `server.request_body_limit_bytes`：

- 请求体上限 `MAX_METADATA_BYTES + MAX_CRATE_BYTES + 8` = `1048576 + 268435456 + 8` = `269484040` 字节（约 257 MiB）。
- 元数据 JSON 上限 `MAX_METADATA_BYTES = 1048576`（1 MiB），超限 `CRATE_METADATA_TOO_LARGE`。
- crate 内容上限 `MAX_CRATE_BYTES = 268435456`（256 MiB），超限 `CRATE_FILE_TOO_LARGE`。
- 请求体按流式解析，crate 内容分块写入 `data/tmp` 下的临时文件，不在内存中缓冲整个上传。
- 单请求处理时长超过 `server.request_timeout_ms`（默认 30000 ms，`0` 表示不限制）时返回 `408` + `REQUEST_TIMEOUT`「请求处理超时」，响应体与响应头均带同一个 `requestId`。

#### 离线包格式 v2

`format = rust-rsp-cargo-repository-v2` 的 zip 包，条目顺序固定：

| 顺序 | 条目 | 内容 |
| --- | --- | --- |
| 1 | `manifest.json` | `{format, repositoryCode, createdAt, crates[]}`，`crates[]` 每项 `{path, name, version, fileName, sizeBytes, sha256}` |
| 2 | `checksums.sha256` | 每行 `{sha256}  {path}`，SHA-256 小写十六进制 |
| 3.. | `crates/{name}/{version}/{fileName}` | `STORED`（不压缩）的 `.crate` 文件 |

约束：

- `manifest.json` 必须是第一条目，否则 `CARGO_REPOSITORY_ZIP_MANIFEST_FIRST_REQUIRED`；空包返回 `CARGO_REPOSITORY_ZIP_EMPTY`。
- `manifest.json` 上限 64 MiB（`MAX_MANIFEST_BYTES = 67108864`），超限 `CARGO_REPOSITORY_ZIP_MANIFEST_TOO_LARGE`；内容为空或无法解析返回 `CARGO_REPOSITORY_ZIP_MANIFEST_INVALID`。
- `checksums.sha256` 必须是第二条目，否则 `CARGO_REPOSITORY_ZIP_CHECKSUMS_REQUIRED`；内容不可解析或路径重复返回 `CARGO_REPOSITORY_ZIP_CHECKSUMS_INVALID`。
- `path` 必须等于 `crates/{safe(name)}/{safe(version)}/{fileName}`，其中 `safe()` 把 `[A-Za-z0-9._+-]` 之外的字符替换为 `_`；不符返回 `CARGO_REPOSITORY_ZIP_MANIFEST_INVALID`。
- 未在 manifest 声明的条目返回 `CARGO_REPOSITORY_ZIP_UNEXPECTED_ENTRY`；重复条目返回 `CARGO_REPOSITORY_ZIP_DUPLICATE_ENTRY`；非 `STORED` 返回 `CARGO_REPOSITORY_ZIP_COMPRESSION_INVALID`。
- 摘要不一致返回 `CARGO_REPOSITORY_ZIP_SHA256_MISMATCH`，大小不一致返回 `CARGO_REPOSITORY_ZIP_SIZE_MISMATCH`。
- 包内 `Cargo.toml` 的名称（小写归一后）或版本与 manifest 不一致返回 `CARGO_REPOSITORY_ZIP_METADATA_MISMATCH`。
- 导出时 `strict = true` 缺文件返回 `CARGO_REPOSITORY_EXPORT_FILE_MISSING`（409）、大小或摘要不符返回 `CARGO_REPOSITORY_EXPORT_FILE_CORRUPTED`（409）；`strict = false` 只计入 `skippedMissingCount`。

#### 多卷导出与导入

当导出任务请求体携带 `maxVolumeSizeBytes` 时，每个 registry 的产物从单卷 zip 变为「若干自包含卷 + 一份卷清单」，用于绕过反向代理的单请求体积上限。

- `maxVolumeSizeBytes <= 0` 返回 `CARGO_REPOSITORY_VOLUME_SIZE_INVALID`；小于 `67108864`（64 MiB）返回 `CARGO_REPOSITORY_VOLUME_SIZE_TOO_SMALL`；缺省走单卷导出。
- 每个卷都是完整的 v2 zip（各自携带 `manifest.json` 与 `checksums.sha256`），文件名为 `{prefix}-volume-{index}.zip`；单卷导出仍为 `{prefix}.zip`。
- `prefix = rust-rsp-cargo-{registry}-{yyyyMMddHHmmss}-{uuid}`。
- 切卷按导出条目顺序累加 `sizeBytes + 256`（zip 条目开销）并预留 1 MiB 元数据空间，超过上限即开新卷；单个 crate 超过上限时独占一卷，不产生空卷。
- 卷清单 `format = rust-rsp-cargo-repository-v2-multivolume`，`version = 1`，字段 `{format, version, repositoryCode, createdAt, totalVolumes, maxVolumeSizeBytes, crateCount, volumes[]}`，`volumes[]` 每项 `{volumeIndex, fileName, sizeBytes, sha256, crateCount}`，`volumeIndex` 从 1 连续递增。
- 多卷任务的主制品（`GET .../download`）是卷清单；`artifacts[]` 中清单为 `kind = 2`（`registryCode` 空），每个卷为 `kind = 1`。
- 多 registry 且全部为单卷时才额外产出集合清单；含多卷时不写集合清单，避免主制品含义冲突。
- 任一环节失败时删除本任务已写出的全部卷与清单。

导入侧 `POST /api/cargo-repositories/{registryCode}/import-multivolume` 接受 `manifest` 一次与 `volumes` 多次，按上传顺序对齐清单顺序校验：

- 缺少 `manifest` 返回 `CARGO_REPOSITORY_MULTIVOLUME_INVALID`（「多卷导入缺少卷清单」）；未上传任何卷返回 `CARGO_REPOSITORY_MULTIVOLUME_VOLUME_MISSING`。
- 清单 `format` 不符或 `version != 1` 返回 `CARGO_REPOSITORY_MULTIVOLUME_FORMAT_INVALID`；字段缺失、`totalVolumes` 与 `volumes[]` 数量不符、条目字段不合法返回 `CARGO_REPOSITORY_MULTIVOLUME_INVALID`。
- 每个卷按 `sizeBytes` 与 `sha256` 校验，不符返回 `CARGO_REPOSITORY_MULTIVOLUME_VOLUME_MISMATCH`；卷数量与清单不一致由同一码在数量阶段以 `CARGO_REPOSITORY_MULTIVOLUME_INVALID` 报告。
- 全部卷解析后合并 `manifest.json` 与 `checksums.sha256` 再一次性入库，因此跨卷的版本快照一致，不会把上一卷刚导入的版本误判为 `conflicts`；导入计数与完整性报告口径与单卷完全一致。

#### 导入语义

- 目标 registry：请求路径非空白时以路径为准，否则取 manifest 的 `repositoryCode`；均归一为小写并校验 `[a-z0-9_-]{1,64}`。
- 已存在同 `(registry, crate, semver)` 且 SHA-256 相同的版本计入 `skipped`，不同计入 `conflicts`；命中已有 artifact（`kind = 1` 且 `sha256` 相同）时复用其存储路径，不重复落盘。
- 新落盘路径为 `cargo/{registry}/imports/{uuid}-{fileName}`；登记 `artifact.source = 2`（CLI 上传）与 `crate_version.source = 3`。
- 写入按 `cargo.import.batch_size`（默认 100）分批，每批一个事务；批次失败时删除该批已落盘文件。
- `cargo.import.allow_partial = true`（默认）时单条条目异常不会中断整包导入：manifest 声明但包内缺失的条目计入完整性报告，包内未声明条目、非 STORED 压缩、重复条目、`checksums.sha256` 不符、元数据不可读或与声明不符的条目一律跳过，并在 `skippedEntries` 中逐条列出原因；设为 `false` 时任一条目异常都返回对应错误码（如 `CARGO_REPOSITORY_ZIP_MISSING_ENTRY`）并回滚已落盘文件。

`ArtifactImportResponse`：`{imported, skipped, conflicts, skippedEntries, completeness}`，计数均为 `i64`。

`skippedEntries`（`CargoImportSkippedEntry[]`）：`{path, crateName, crateVersion, reason}`，按包内路径给出被跳过的条目与固定中文原因，覆盖 7 类：未声明条目、非 STORED 压缩、重复条目、`checksums.sha256` 不符或缺失、`Cargo.toml` 不可解析、元数据与声明不符、同版本不同内容（保留本地版本）。

`completeness`（`CargoImportCompletenessReport`）：

| 字段 | 含义 |
| --- | --- |
| `registryCode` | 目标 registry |
| `checkedVersions` | 参与依赖检查的版本数 |
| `metadataOnlySkipped` | 仅有元数据、缺少 `.crate` 的条目数 |
| `missingDependencyCount` / `unresolvedDependencyCount` | 缺失依赖与无法判定依赖的数量 |
| `metadataOnlyEntries` | `{registryCode, crateName, crateVersion, sha256, reason}`，`reason` 固定为「manifest 声明但离线包中缺少 .crate 文件」 |
| `missingDependencies` | `{registryCode, crateName, crateVersion, dependencyName, requirement, kind, target, optional}` |
| `unresolvedDependencies` | 同上并追加 `reason`，取值为「依赖指定外部 registry，无法在当前 registry 内自动判定」或「版本约束无法自动解析」 |

#### 导出任务语义

`CreateCargoExportTaskRequest`：`{registryCode?, registryCodes?, packageName?, packageVersion?, source?, strict?, maxVolumeSizeBytes?}`。

- `registryCode` 最长 128，`registryCodes` 每项最长 128，去重保序；全部为空时取 `hosted`；超过 50 个返回 `CARGO_EXPORT_REGISTRY_LIMIT_EXCEEDED`。
- `packageName` 最长 256、`packageVersion` 最长 128，超限返回 `VALIDATION_FAILED`。
- `source` 取值 `1..=6`，否则 `CARGO_EXPORT_SOURCE_INVALID`；`strict` 缺省 `true`。
- 任务类型固定 `type = 8`（Cargo 导出），标题形如 `Cargo 导出 hosted,backup`，可选追加包名与版本。
- `maxVolumeSizeBytes` 非空时按该上限切分为多卷（下限 64 MiB，见下文「多卷导出与导入」），否则单个仓库产出一个 zip 制品（`kind = 1`，带 `registryCode`）。
- 多于一个仓库且全部为单卷时额外产出集合清单（`kind = 2`，`registryCode` 为 `null`）并作为主制品。
- 任一仓库导出失败时删除本任务已生成的包文件，任务标记 `status = 4` 并写入错误信息。

集合清单 `format = rust-rsp-cargo-repository-set-v1`，`version = 1`，字段 `{format, version, createdAt, packageName, packageVersion, source, strict, repositories[]}`，`repositories[]` 每项 `{registryCode, fileName, sizeBytes, sha256, crateCount, skippedMissingCount}`。

`CargoExportTaskResult`（写入 `job.result_json`）：`{relativePath, fileName, sizeBytes, crateCount, skippedMissingCount, registryCode, packageName, packageVersion, source, strict, registryCodes, artifacts[]}`；`artifacts[]` 每项 `{kind, relativePath, fileName, sizeBytes, sha256, registryCode}`。

#### 存储路径

| 用途 | 相对路径 |
| --- | --- |
| 导出包 | `exports/rust-rsp-cargo-{registry}-{yyyyMMddHHmmss}-{uuid}.zip` |
| 打包结果 | `exports/rust-rsp-cargo-{registry}-{yyyyMMddHHmmss}-{uuid}.zip` |
| 集合清单 | `exports/rust-rsp-cargo-repositories-{yyyyMMddHHmmss}-{uuid}-manifest.json` |
| 多卷导出卷 | `exports/rust-rsp-cargo-{registry}-{yyyyMMddHHmmss}-{uuid}-volume-{index}.zip` |
| 多卷卷清单 | `exports/rust-rsp-cargo-{registry}-{yyyyMMddHHmmss}-{uuid}-manifest.json` |
| 导入落地 | `cargo/{registry}/imports/{uuid}-{fileName}` |
| 打包暂存 | `tmp/cargo-pack-{uuid}` |

所有导出产物先写 `.{fileName}.tmp-{uuid}` 再原子改名；导入文件先写 `tmp/` 暂存并校验大小与 SHA-256 后原子改名。


### 制品目录实现约定

实现见 `crates/rsp-api/src/routes/artifact.rs` 与 `crates/rsp-platform/src/artifact.rs`。

| 方法 | 路径 | 响应 |
| --- | --- | --- |
| GET | `/api/artifacts` | `ApiResult<PageResult<ArtifactView>>` |
| GET | `/api/artifacts/{artifactId}/download` | 二进制流，`application/octet-stream` |

查询参数：`keyword`（可选）、`kind`（可选，制品类型稳定 `int code`）、`page`（默认 1）、`size`（默认 20，上限 100）。

- `keyword` 去空白后对 `package_name`、`package_version`、`file_name`、`sha256` 四列做 `LIKE '%keyword%'`，四者取「或」。
- 结果按 `created_at` 倒序，`PageResult` 字段为 `{items, page, size, total, hasNext}`。
- 响应不返回 `storage_path`，避免泄露部署目录。

`ArtifactView` 字段：`{id, kind, source, packageName, packageVersion, fileName, sizeBytes, sha256, contentType, createdAt, updatedAt}`。

下载语义：

| 情形 | 结果 |
| --- | --- |
| 记录不存在 | `404` + `ARTIFACT_NOT_FOUND`「制品不存在」 |
| 记录存在但文件缺失或非普通文件 | `404` + `ARTIFACT_FILE_NOT_FOUND`「制品文件不存在」 |
| 正常 | `200`，`Content-Type: application/octet-stream`，`ETag: "<sha256>"` |

下载响应支持 `If-None-Match`（`304`）、`If-Modified-Since`、`Range`（`206` / `416`），复用通用文件响应实现，见 [../architecture/storage.md](../architecture/storage.md)。

制品检索结果与其他读接口共用服务端检索缓存，语义见下节 [检索结果缓存实现约定](#检索结果缓存实现约定)。

### 检索结果缓存实现约定

进程内 TTL 缓存，用于压低高频检索的数据库压力。

| 项 | 取值 |
| --- | --- |
| TTL | 30 秒（`rsp_platform::search::SEARCH_CACHE_TTL`） |
| 单命名空间容量 | 512 条（默认；由 `[search].cache_max_entries` 配置，覆盖 `SEARCH_CACHE_MAXIMUM_SIZE`），超出后先清理过期项，再按写入时间淘汰最旧项 |
| 缓存键 | 各命名空间自行拼接的 `\|` 分隔字符串，空值段统一写作 `<null>` |
| 作用域 | 进程内，不跨实例共享；重启即清空 |

命名空间清单：

| 常量 | 取值 | 覆盖接口 |
| --- | --- | --- |
| `ARTIFACTS` | `artifacts` | `GET /api/artifacts` |
| `CARGO_SEARCH` | `cargo-search` | `GET /api/cargo/{registry}/api/v1/crates` |
| `CARGO_PROXY_SEARCH` | `cargo-proxy-search` | `GET /api/cargo/{registry}/proxy-api/api/v1/crates` |
| `CRATE_VERSIONS` | `crate-versions` | `GET /api/cargo/{registry}/versions` |
| `RUSTUP_SNAPSHOTS` | `rustup-snapshots` | `GET /api/rustup/snapshots` |
| `RUSTUP_PACKAGE_FILES` | `rustup-package-files` | `GET /api/rustup/snapshots/{id}/files` |
| `RUSTUP_MATRIX` | `rustup-matrix` | `GET /api/rustup/snapshots/{id}/matrix` |

命中顺序固定为「先规整分页与关键字，再查缓存」，因此分页越界与空关键字不会产生重复键。

失效触发点（写操作成功后由路由层或任务处理器显式失效，不做定时扫描）：

| 触发 | 失效命名空间 |
| --- | --- |
| Cargo 发布、yank/unyank、索引重建、代理回退下载新登记 | `cargo-search`、`cargo-proxy-search`、`crate-versions`、`artifacts` |
| Cargo 仓库离线包导入、分片上传导入完成 | `cargo-search`、`crate-versions`、`artifacts` |
| rustup 快照删除、channel 提升、dist/update 新登记、rustup 仓库包导入、同步任务删除与完成 | `artifacts`、`rustup-snapshots`、`rustup-package-files`、`rustup-matrix` |
| 本地扫描任务完成（影响 Cargo 与 rustup 两侧） | 上述两个集合的并集 |
| 导出任务 | 不失效（只读） |

因此客户端若在写入后立刻读到旧数据，最长不超过 30 秒；对一致性敏感的管理端操作应依赖写接口返回体而非随后的一次检索。
### 仓库级离线包实现约定

基址：`/api/repositories/{kind}`，`kind` 兼容 `cargo`/`rustup` 与稳定 code `1`/`2`；未知取值返回 `400` + `VALIDATION_FAILED`「未知仓库类型: {kind}」。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/repositories/{kind}/export` | 导出仓库离线包，返回 zip 二进制 |
| POST | `/api/repositories/{kind}/import` | 导入仓库离线包（multipart 字段 `file`） |

查询参数：

- `registryCode`（可选）：Cargo 仓库编码；缺省时导出使用默认仓库 `hosted`，导入使用包内 `manifest.json` 的 `repositoryCode`。
- `downloadedOnly`（可选，默认 `true`）：仅 rustup 快照导出使用，Cargo 分支忽略。

响应：

- 导出：`Content-Type: application/octet-stream`，不带 `ETag`，支持 `Range`。Cargo 分支包体与 `/api/cargo-repositories/{registryCode}/export` 完全一致（v2 格式）；rustup 分支包体与 `/api/rustup-repositories/rustup/export` 一致（rustup v2 单卷 tar）。
- 导入：`ApiResult<RepositoryImportResponse>`，`RepositoryImportResponse` 字段为 `{repositoryKind, imported, skipped, conflicts, snapshots, completeness}`；Cargo 分支 `snapshots = 0`，`completeness` 为完整性报告；rustup 分支 `completeness` 省略。

约束：

- rustup 分支复用 rustup 仓库 v2 离线包实现：导出固定仓库编码 `rustup`，按 `downloadedOnly` 决定是否携带二进制，包格式与 `/api/rustup-repositories/rustup/export` 完全一致；导入接受同一 tar 包并返回 `snapshots` = 导入快照数，`imported`/`skipped` 为各快照文件计数之和，`conflicts` 固定 `0`、`completeness` 省略。
- rustup 仓库无快照时导出返回 `400` + `RUSTUP_EXPORT_SNAPSHOTS_EMPTY`「没有可导出的快照」。
- 导入请求未携带 `file` 字段或字段内容为空时返回 `400` + `REPOSITORY_IMPORT_FILE_EMPTY`「仓库导入包不能为空」。
- 导入语义、包格式与错误码与 [Cargo 仓库离线包实现约定](#cargo-仓库离线包实现约定) 相同，本端点仅做仓库类型分派与响应包装。

### 分片上传实现约定

分片上传用于在浏览器或 CLI 无法一次提交大文件时，把仓库离线包切成多片顺序上传，全部到齐后由后台任务合并、校验并复用仓库离线包导入流程。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| POST | `/api/chunk-uploads` | 创建或复用会话，返回 `ChunkUploadSessionResponse` |
| GET | `/api/chunk-uploads/{uploadId}` | 查询会话与已上传分片 |
| POST | `/api/chunk-uploads/{uploadId}/chunks/{chunkIndex}` | multipart 字段名固定 `file`，上传单个分片 |
| POST | `/api/chunk-uploads/{uploadId}/complete` | 校验分片齐全后创建 `IMPORT` 任务（`type = 3`） |

创建请求字段：`uploadType`、`fileName`、`totalSize`、`sha256`、`chunkSize`、`toolchain`、`target`、`repositoryKind`、`registryCode`、`selection`。

约束：

- 当前仅支持 `uploadType = 5`（仓库级离线包），其他取值返回 `400` + `CHUNK_UPLOAD_TYPE_INVALID`「分片上传类型不支持」；缺失返回 `400` + `CHUNK_UPLOAD_TYPE_MISSING`。
- `totalSize` 必须在 `1..=274877906944`（256 GiB）之间，否则 `400` + `CHUNK_UPLOAD_SIZE_INVALID`。
- `chunkSize` 缺省取 `[chunk_upload] default_chunk_size`（默认 `67108864`，即 64 MiB），合法区间 `1048576..=536870912`（1 MiB–512 MiB），否则 `400` + `CHUNK_SIZE_INVALID`「分片大小超出允许范围」。客户端应以 `ChunkUploadSessionResponse.chunkSize` 为准切分文件，不要在两侧各写一份常量。
- 超时：`/api/chunk-uploads/**` 用 `[chunk_upload] request_timeout_ms`（默认 `300000`，`0` 表示不限制）单独计时，不继承 `server.request_timeout_ms` 的 30000 默认值；超时返回 `408` + `REQUEST_TIMEOUT`，客户端按分片重试即可，会话与已传分片保留。
- `totalChunks = ceil(totalSize / chunkSize)`，超过 `2147483647` 返回 `400` + `CHUNK_COUNT_INVALID`。
- `sha256` 缺省或空白表示不校验；非空时必须是 64 位十六进制，服务端统一转小写，否则 `400` + `CHUNK_UPLOAD_SHA256_INVALID`。
- `repositoryKind` 必填，取值 `1`（Cargo）或 `2`（rustup）；`registryCode` 可选，小写 `[a-z0-9_-]+`、最长 64，否则 `400` + `CHUNK_UPLOAD_REGISTRY_INVALID`。
- 会话 ID 形如 `{uploadType}-{totalSize}-{安全化文件名}-{后缀}`，同一组参数重复创建返回同一会话；参数不一致返回 `409` + `CHUNK_UPLOAD_SESSION_CONFLICT`。

分片上传：

- `chunkIndex` 必须在 `0..totalChunks` 内，否则 `400` + `CHUNK_INDEX_INVALID`；请求体为空返回 `400` + `CHUNK_FILE_EMPTY`。
- 分片字节数必须等于 `min(chunkSize, totalSize - chunkIndex * chunkSize)`，否则 `400` + `CHUNK_SIZE_INVALID`「分片大小与会话不匹配」。
- 会话已完成时上传或再次提交返回 `409` + `CHUNK_UPLOAD_COMPLETED`；分片未全部到齐时提交返回 `409` + `CHUNK_UPLOAD_INCOMPLETE`「分片未全部上传」。
- 进度记录：`manifest.json` 的 `uploadedChunks` 维护升序去重的已上传分片索引，上传分片、查询会话与提交完成都只读清单，不再逐分片 stat 目录。旧版本写入的清单没有该字段，首次读取时自动扫描 `chunks/` 重建一次并回写，行为与旧版一致。

完成语义：

- 提交成功后创建 `IMPORT` 任务，标题为 `导入仓库离线包 {fileName}`，`requestJson` 为 `{"uploadId":"..."}`；任务进度先置 `5`，合并前推进到 `20`。
- 后台任务按 `4` 路分区并发把 `chunks/{index}.part` 合并为 `bundle.zip`：每个工作线程以 `seek` 定位自己的偏移后调用 `std::io::copy`，同文件系统下由内核完成拷贝，全程不经过用户态缓冲区；合并完成后再顺序读一遍整体计算 SHA-256（SHA-256 无法分段并行，分两步比在拷贝循环里串行喂哈希更快）。总大小不符返回 `CHUNK_UPLOAD_SIZE_MISMATCH`，摘要不符返回 `CHUNK_UPLOAD_SHA256_MISMATCH` 并删除合并结果，任务标记失败并保留原始错误文案。
- 合并成功后调用与 `/api/cargo-repositories/{registryCode}/import` 相同的导入流程，任务结果写入 `CompleteChunkUploadResponse`：`uploadId`、`uploadType`、`artifact`（恒为 `null`）、`importResult`（恒为 `null`）、`rustupSnapshotImportResult`（恒为 `null`）、`repositoryImportResult`。
- 导入成功后会话标记 `completed = true` 并删除 `chunks/` 与合并包，重复查询仍可看到 `completed = true`。

存储布局（相对存储根）：

| 路径 | 说明 |
| --- | --- |
| `tmp/chunk-upload/{uploadId}/manifest.json` | 会话清单，原子写替换；`uploadedChunks` 记录已上传分片索引 |
| `tmp/chunk-upload/{uploadId}/chunks/{index}.part` | 分片文件；上传中的分片先写成 `{index}.part.tmp-{uuid}` 再原子重命名，避免半截分片被计入进度 |
| `tmp/chunk-upload/{uploadId}/bundle.zip` | 合并结果，导入结束后删除 |

清理：服务端按 `[chunk_upload] cleanup_delay_ms`（默认 900000 ms）周期扫描，删除 `manifest.json` 最后修改时间早于 `session_ttl_ms`（默认 86400000 ms）的会话目录。

错误码：`CHUNK_UPLOAD_ID_INVALID`、`CHUNK_UPLOAD_NOT_FOUND`、`CHUNK_UPLOAD_FILENAME_MISSING`、`CHUNK_UPLOAD_REPOSITORY_KIND_MISSING`、`CHUNK_UPLOAD_REPOSITORY_KIND_INVALID`、`CHUNK_UPLOAD_SHA256_INVALID`、`CHUNK_UPLOAD_SHA256_MISMATCH`、`CHUNK_UPLOAD_SIZE_MISMATCH`、`CHUNK_UPLOAD_SIZE_INVALID`、`CHUNK_UPLOAD_SESSION_CONFLICT`、`CHUNK_UPLOAD_INCOMPLETE`、`CHUNK_UPLOAD_COMPLETED`、`CHUNK_UPLOAD_TYPE_MISSING`、`CHUNK_UPLOAD_TYPE_INVALID`、`CHUNK_UPLOAD_REGISTRY_INVALID`、`CHUNK_FILE_EMPTY`、`CHUNK_INDEX_INVALID`、`CHUNK_SIZE_INVALID`、`CHUNK_COUNT_INVALID`。

### 本地扫描实现约定

七个端点：`GET /api/local-scans/config`、`POST /api/local-scans/import-inbox`、`POST /api/local-scans/rebuild-metadata`、`POST /api/local-scans/storage-reconcile`、`POST /api/local-scans/tasks`、`GET /api/local-scans/tasks/{jobId}`、`POST /api/local-scans/tasks/{jobId}/cancel`。

扫描请求体（三个扫描端点均可省略）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `rootPath` | string | 扫描根；`import-inbox` 缺省取 `[local_scan] import_inbox_root`，空时取 `{storage.root}/import-inbox` |
| `dryRun` | bool | 缺省 `true`；为真时只统计不落盘、不移动文件 |

`POST /api/local-scans/tasks` 请求体：`scanType` 必填（`1` 导入目录扫描、`2` 元数据重建、`3` 存储对账），`rootPath`、`dryRun` 同上；缺 `scanType` 返回 `400` + `LOCAL_SCAN_TYPE_REQUIRED`，非法值返回 `400` + `LOCAL_SCAN_TYPE_INVALID`。任务类型映射为 `5`（`LOCAL_IMPORT_SCAN`）、`6`（`METADATA_REBUILD`）、`7`（`STORAGE_RECONCILE`）；`dryRun` 为真时标题追加「（预检）」。

响应结构 `LocalScanResponse`：`scanType`、`rootPath`、`dryRun`、`scannedFiles`、`imported`、`skipped`、`failed`、`moved`、`copied`、`deleted`、`durationMillis`、`items`、`totalItems`、`itemsTruncated`。`items` 最多保留 200 条，`itemsTruncated` 表示 `totalItems > items.length`；条目字段为 `path`、`fileType`、`status`、`message`。

枚举稳定 `int code`：

| 枚举 | 取值 |
| --- | --- |
| 扫描类型 | `1` 导入目录、`2` 元数据重建、`3` 存储对账 |
| 条目状态 | `1` 已导入、`2` 跳过、`3` 失败、`4` 移动、`5` 复制、`6` 删除 |
| 文件类型 | `1` Cargo crate、`2` Cargo 离线包、`3` rustup 单文件、`4` rustup 离线包、`5` 元数据记录 |

导入收件箱语义：

- 依次扫描 `cargo-crates`、`cargo-bundles`、`rustup-files`、`rustup-snapshots` 四个子目录，按路径升序、单次最多 `[local_scan] max_files_per_run` 个文件（负数不限）。
- 后缀必须匹配：`.crate`、`.zip`、`.tar` 以及 rustup 支持的 `.tar.xz`、`.tar.gz`、`.tar.zst`、`.tar`、`.xz`、`.gz`、`.zst`、`.zip`、`.exe`、`.msi`、`.pkg`、`.asc`；否则记 `skipped`「文件后缀不匹配，已跳过」。
- 文件最后修改时间距当前小于 `stable_quiet_period_ms` 时记 `skipped`「文件仍在变化，等待下次扫描」；非 `dryRun` 时先等待该批次最新文件进入稳定期。
- `.crate` 导入受部署模式约束，`directUploadAllowed = false` 时记 `skipped`；`.zip` 按 Cargo v2 离线包导入，`registryCode` 取 manifest 内声明。
- rustup 单文件：受部署模式约束，`directUploadAllowed = false` 时记 `skipped`「当前部署模式禁止 rustup 单文件导入，请使用 rustup 离线包」；否则落盘到 `rustup/uploads/{uuid}-{文件名}` 并登记 `artifact`（`kind = 2`、`source = 2`、`content_type = application/octet-stream`），摘要重复时删除新落盘文件并记 `imported`。
- rustup 离线包（`.tar`）走 rustup 仓库 v2 导入，`imported`/`skipped` 取各快照导入结果之和。
- rustup 单文件与离线包在未注入扫描委托时（例如独立使用 `rsp-cargo` 的服务）记 `skipped`「未注入 rustup 扫描委托，本次跳过」，属显式降级而非静默跳过；完整部署始终由 `rsp-api` 注入 `RustupLocalScanService`。
- 成功导入后归档到 `{importInboxRoot}/processed/{yyyyMMdd}/{相对路径}`，失败归档到 `failed/`；原子移动失败退化为复制 + 删除，分别计入 `moved` 与 `copied`。

元数据重建与存储对账语义：

- `rootPath` 非空时必须与 `storage.root` 指向同一绝对路径，否则 `400` + `LOCAL_SCAN_STORAGE_ROOT_FORBIDDEN`；目录不存在或既无 `cargo/` 也无 `rustup/` 子目录返回 `409` + `LOCAL_SCAN_STORAGE_ROOT_INVALID`。
- 上述两个错误的 `message` 带实际诊断信息，不是固定模板：`FORBIDDEN` 给出服务端解析出的路径与请求传入的路径；`INVALID` 给出解析出的绝对路径、缺失的子目录，以及「`storage.root` 为相对路径时按进程工作目录解析，可用 `RSP_STORAGE__ROOT` 指定绝对路径」的提示并附当前进程工作目录。相对路径配置（例如把 `./data` 的服务启动到 `target/release`）因此能直接从错误消息定位。
- `GET /api/local-scans/config` 的响应供页面在点按钮前提示：`enabled`、`importInboxRoot`、`storageRoot`、`storageRootExists`（存储根是否为已存在的目录）、`hasCargoDir`（是否存在 `cargo/` 子目录）、`hasRustupDir`（是否存在 `rustup/` 子目录）、`fixedDelay`、`stableQuietPeriodMillis`、`maxFilesPerRun`。`hasCargoDir` 与 `hasRustupDir` 同时为假时 `rebuild-metadata` 与 `storage-reconcile` 必然返回 `409`，而 `import-inbox` 不受影响（会按需创建 `import-inbox` 子目录）。`storageRoot` 由 `std::path::absolute` 解析，不做存在性检查，目录缺失时仍正常返回。
- 元数据重建按 `artifact.id` 升序分页（页大小 `[local_scan] batch_update_size`，非正值回退 500），逐条校验 `storage_path` 指向的文件：缺失时按 `sha256`、再按唯一同名文件重新定位并更新路径，仍找不到则按缺失记录处理。
- 存储对账先统计 `cargo/` 下 `.crate` 文件数；为 0 时不删除缺失记录，记 `skipped`「正式存储未发现任何可索引文件，疑似 storage.root 配置错误，本次保留缺失记录」。
- 对账补登记：按 `(kind=1, sha256)` 查重，命中则刷新 `storage_path`/`file_name`/`size_bytes`/`sha256`，未命中则插入 `artifact`（`source` 由路径推断）并在版本缺失时补登记 `crate_version`（`source = 6`，即 `CrateVersionSource.LOCAL_SCAN`）。
- rustup 分支由 `rsp-rustup` 的 `RustupLocalScanService` 通过 `RustupScanDelegate` 注入，`rsp-cargo` 与 `rsp-rustup` 因此互不依赖：
  - 元数据重建：按 `rustup_package_file.id` 升序分页，校验 `storage_path`，缺失时按 `sha256`、再按唯一同名文件（须位于存储根内）重新定位；摘要不一致时置 `status = 4` 并保留 manifest 期望摘要，本地缺失时置 `status = 1` 并写「本地文件缺失，等待重新下载」。随后刷新快照统计（只统计 `available = true`，`status = 2` 的快照跳过），最后按 `rustup/dist-cache` 下的 `channel-rust-{stable,beta,nightly}.toml` 自动提升 channel 指针（描述「本地扫描自动恢复 channel 指针」）。
  - 存储对账：先扫 `rustup/dist-cache` 深度 4 的 `channel-rust-*.toml` 重建缺失快照、补齐包文件与工具链矩阵；再遍历 `rustup/dist-cache` 与 `rustup/uploads`，按 `(kind = 2, sha256)` 查重补登记制品（`source = 3` 当路径含 `/proxy-cache/`，否则 `6`），并按 `upstream_url` 后缀与文件名关联包文件。`.toml` 记 `skipped`「manifest 文件不登记为普通制品」，`.sha256` 记 `skipped`「sha256 侧车文件不登记为普通 rustup 制品」。
  - 对账的 `remove_missing_records` 判定同时计入 Cargo `.crate` 与 rustup 可索引文件（非 `.toml`、非 `.sha256`）。
- 未注入委托时 rustup 分支记 `skipped`「未注入 rustup 扫描委托，本次跳过 rustup 存储对账」。
- `dryRun` 为真时不写库、不移动文件，删除类操作记为状态 `6` 并附「预检」文案。
- SHA-256 计算走 `rsp-platform` 的 `Sha256MtimeCache`：命中 `sha256_mtime_cache`（`file_path` 唯一索引）中 `mtime` 与 `size_bytes` 双匹配的记录时直接复用摘要，不再读盘；未命中按 1 MiB 缓冲计算并回写。`dryRun` 一律 `write_cache = false`，不污染缓存。
- 存储索引与对账的批量摘要走 `index_files_by_sha256`：`[local_scan] sha256_parallelism` 为 `-1` 时取 `max(1, CPU 核数 - 1)`，正数夹到 `1..=32`；并行度 ≤ 1 或文件数 < 10 时退回串行；重复摘要保留输入顺序中的第一个，避免同名副本互相覆盖。
- `sha256_mtime_cache` 默认开启（`[local_scan] sha256_mtime_cache_enabled`），后台每 24 小时删除 `last_accessed_at` 早于 30 天前的记录并清空进程内副本；进程内副本上限 100000 条。
- 元数据重建逐条容错：单条处理失败记 `failed`「处理制品元数据失败：…」并继续处理后续记录；同名本地文件多于一个且无法按 `sha256` 对齐时记 `failed`「存在多个同名本地文件，无法安全匹配，已保留数据库记录」。

任务与租约：

- 扫描任务通过 `JobLifecycle` 落库，状态流转 `PENDING → RUNNING → SUCCESS/FAILED/CANCELED`；有失败条目时任务记 `FAILED`，`errorMessage` 为「存在失败条目，请查看任务结果明细」。
- 手动扫描端点与定时扫描共用 `local_scan_lease` 全局租约（`lock_name = global`），并发触发返回 `409` + `LOCAL_SCAN_ALREADY_RUNNING`；租约过期时间由 `[local_scan] lease_ttl_ms` 控制。
- 定时扫描由 `[local_scan] enabled` 与 `fixed_delay_ms` 控制，默认关闭；开启后以固定间隔执行一次非预检的导入目录扫描。

存储布局（相对存储根）：

| 路径 | 说明 |
| --- | --- |
| `import-inbox/cargo-crates/` | 待导入 `.crate` 文件 |
| `import-inbox/cargo-bundles/` | 待导入 Cargo v2 离线包 |
| `import-inbox/rustup-files/` | 待导入 rustup 单文件（当前跳过） |
| `import-inbox/rustup-snapshots/` | 待导入 rustup 离线包（当前跳过） |
| `import-inbox/processed/{yyyyMMdd}/` | 导入成功归档 |
| `import-inbox/failed/{yyyyMMdd}/` | 导入失败归档 |
| `cargo/hosted/uploads/{uuid}-{file}` | 单 crate 导入落地位置 |

错误码：`LOCAL_SCAN_TYPE_REQUIRED`、`LOCAL_SCAN_TYPE_INVALID`、`LOCAL_SCAN_TASK_REQUEST_INVALID`、`LOCAL_SCAN_TASK_NOT_FOUND`、`LOCAL_SCAN_TASK_TYPE_INVALID`、`LOCAL_SCAN_ALREADY_RUNNING`、`LOCAL_SCAN_PATH_ESCAPE`、`LOCAL_SCAN_STORAGE_ROOT_FORBIDDEN`、`LOCAL_SCAN_STORAGE_ROOT_INVALID`、`LOCAL_SCAN_CRATE_METADATA_INVALID`、`LOCAL_SCAN_ARCHIVE_TARGET_EXHAUSTED`、`LOCAL_SCAN_WALK_FAILED`、`LOCAL_SCAN_JOB_JSON_INVALID`、`LOCAL_SCAN_TASK_JSON_INVALID`、`LOCAL_SCAN_INTERRUPTED`。

### rustup 代理实现约定

实现位置：`crates/rsp-rustup/src/proxy.rs`（服务）、`crates/rsp-rustup/src/path.rs`（路径规整）、`crates/rsp-rustup/src/manifest.rs`（manifest 解析与完整性索引）、`crates/rsp-rustup/src/client_manifest.rs`（客户端地址重写）、`crates/rsp-rustup/src/registry.rs`（制品登记与快照计数）、`crates/rsp-rustup/src/local_scan.rs`（本地扫描 rustup 分支），路由在 `crates/rsp-api/src/routes/rustup.rs`。

端点：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/rustup/dist/{*path}` | dist 通道：channel manifest、`.sha256` 校验文件、工具链产物 |
| GET | `/api/rustup/update/{*path}` | update 通道：rustup 自更新文件 |

两条路径均为公开下载接口，返回二进制流，不套统一响应包装；错误仍使用统一错误模型（`code` / `message` / `requestId` / `timestamp`）。

路径规整（`normalize_proxy_path`）：

- 空白返回 `400` + `PROXY_PATH_EMPTY`。
- 去掉一个前导 `/`，按路径分段折叠 `.`；结果为空、以 `..` 开头、包含 `/../`、以 `/..` 结尾或为绝对路径返回 `400` + `PROXY_PATH_INVALID`。

dist 通道分支：

1. `identity_from_path` 识别三类 manifest：`channel-rust-{stable|beta|nightly}.toml`、`{yyyy-mm-dd}/channel-rust-{channel}.toml`、`channel-rust-{version}.toml`，`.sha256` 后缀先剥离。
2. rolling channel（`stable` / `beta` / `nightly`）命中 `rustup_channel_pointer` 中 `status = 4`（PROMOTED）且 `manifest_path` 非空时，直接生成本地 manifest：把 manifest 内的 `url` / `xz_url` / `zst_url` 重写为 `{distServer}/dist/{cachePath}`，写入同目录 `client-manifests/channel-rust-{channel}.toml`；请求 `.sha256` 时额外生成 `{sha256}  {fileName}` 校验文件。
3. 未命中本地指针或精确版本快照时回源：按 `RustupManifest` 命名空间缓存到 `rustup/dist-cache/dist/...`，再按同一规则重写并落地到 `client-manifests/`。
4. 非 manifest 路径按 `RustupDist` 命名空间缓存到 `rustup/dist-cache/dist/...`；缓存前用 `RustupManifestIntegrityResolver` 在 `rustup/dist-cache/dist` 下扫描深度 3 的 `.toml`（跳过 `client-manifests`）建立「上游路径 → size/sha256」索引，命中则带上 `expected_size` 与 `expected_sha256` 做完整性校验。
5. 上游根地址已以 `/dist` 结尾时不再重复拼接 `dist/`。

update 通道：按 `RustupUpdate` 命名空间缓存到 `rustup/update-cache/{path}`，无期望大小与摘要；命中后登记 artifact（`kind = 2`、`source = 3`），避免被孤儿文件回收。

缓存与制品：

| 命名空间 | 缓存根 | TTL |
| --- | --- | --- |
| `RustupDist` (4) | `rustup/dist-cache` | 不可变，36500 天 |
| `RustupManifest` (6) | `rustup/dist-cache` | `[proxy.cache] rustup_manifest_ttl_ms`，带 stale 与 SWR |
| `RustupUpdate` (5) | `rustup/update-cache` | `[proxy.cache] rustup_update_ttl_ms`，带 stale 与 SWR |

- 制品登记：`kind = 2`（rustup 文件）、`source = 3`（代理缓存）、`content_type = application/octet-stream`，按 `(kind, sha256)` 去重；`.toml` 不登记（由快照模型管理）。
- 回填：按 `rustup_package_file.upstream_url LIKE '%/{cachePath}'` 找候选，再用「存储路径以 `fileName` 结尾」过滤；多候选时用 sha256 唯一匹配，仍不唯一则跳过并告警。命中后更新 `storage_path`、`sha256`、`size_bytes`、`status = 3`（DOWNLOADED）并清空 `error_message`。
- 快照计数：`refresh_snapshot_counters` 在事务内锁定快照行，聚合 `available = true` 的包文件：`total_files`、`downloaded_files`、`failed_files`、`total_bytes`、`downloaded_bytes`；`failed_files > 0` 时快照记 `status = 4`（FAILED）并写「部分 rustup 文件下载失败，请查看文件明细」，否则记 `status = 3`（SUCCESS）；`failed_files == 0` 且 `downloaded_files > 0` 时 `release_status = 3`（READY）。

客户端 dist 服务地址（`resolve_dist_server`）：

- 优先级：`[proxy.rustup] client_dist_server` 显式配置 → `server.public_base_url` + `/api/rustup` → 请求头推断地址 + `/api/rustup` → `http://localhost:{server.port}/api/rustup`。
- 必须是带 host 的 `http` / `https` 站点根地址，且不能带 query、fragment；路径不能以 `/dist` 结尾，否则返回 `400` + `RUSTUP_CLIENT_DIST_SERVER_INVALID`。
- 请求头推断仅在 `server.forward_headers = true`（默认）时启用：优先 `X-Forwarded-Proto` + `X-Forwarded-Host`，其次 `Host`；推断失败时回落到 `http://localhost:{server.port}/api/rustup`，内网部署必须显式配置 `client_dist_server` 或 `server.public_base_url`。
- `[proxy.rustup] dist_server` 是上游回源根地址，不参与客户端地址重写，避免 manifest 中的下载地址指回上游而绕过本镜像。

错误码：

- `PROXY_PATH_EMPTY`、`PROXY_PATH_INVALID`（400）
- `PROXY_CACHE_MISSING_INTRANET`（404）：dist 非 manifest 缺缓存，或 update 缺缓存（文案追加「rustup 自更新文件未预缓存: {path}，请先执行 update-root 同步预缓存，或导入包含该文件的离线包」）
- `RUSTUP_CHANNEL_POINTER_MISSING`（404）：内网 rolling channel 未提升且无缓存
- `RUSTUP_CLIENT_DIST_SERVER_INVALID`（400）
- `RUSTUP_MANIFEST_INVALID`、`RUSTUP_MANIFEST_PACKAGE_MISSING`、`RUSTUP_MANIFEST_URL_INVALID`、`RUSTUP_MANIFEST_FETCH_FAILED`
- `RUSTUP_CHANNEL_MANIFEST_INVALID`、`RUSTUP_CHANNEL_MANIFEST_MISSING`
- `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`（400）：部署模式禁止在线 rustup 下载
- `PROXY_UPSTREAM_MISSING`（404）、`PROXY_UPSTREAM_URL_INVALID`（400）

存储布局（相对存储根）：

| 路径 | 说明 |
| --- | --- |
| `rustup/dist-cache/dist/{path}` | dist 通道缓存与上游 manifest |
| `rustup/dist-cache/dist/{...}/client-manifests/{fileName}` | 重写后的客户端 manifest 与 `.sha256` |
| `rustup/update-cache/{path}` | update 通道缓存 |
| `tmp/` | 缓存写入暂存目录（写入后原子改名） |

### 代理缓存治理与下载并发限流实现约定

实现位置：`crates/rsp-platform/src/proxy/cleanup.rs`（缓存治理）、`crates/rsp-platform/src/proxy/concurrency.rs`（下载并发限流与活跃路径集合）、`crates/rsp-platform/src/proxy/cache.rs`（元数据查询扩展）、`crates/rsp-platform/src/proxy/fetch.rs`（接入点），后台任务在 `crates/rsp-api/src/background.rs` 的 `spawn_proxy_cache_cleanup`。

#### 缓存治理

`ProxyCacheCleanupService::cleanup` 每 `[proxy.cache] cleanup_delay_ms`（默认 1 小时）执行一次，按顺序四步，返回 `ProxyCacheCleanupReport`（`expiredEntries` / `capacityEntries` / `orphanFiles` / `temporaryFiles` / `bytesFreed`）：

| 步骤 | 判定 | 行为 |
| --- | --- | --- |
| 过期 | `last_access_at < now - orphan_retention_ms` | 删除元数据与缓存文件 |
| 容量 | `max_total_bytes > 0` 且总量超限 | 按 `last_access_at` 升序淘汰至 `max_total_bytes * eviction_target_percent / 100` |
| 孤儿文件 | 扫描 `cargo/proxy-cache`、`rustup/dist-cache`、`rustup/update-cache` 下未登记元数据、未被领域表引用、且 `mtime < now - orphan_retention_ms` 的文件 | 删除文件（不回写元数据） |
| 临时文件 | `tmp/` 深度 2 内文件名以 `upload-` 开头且超过 `tmp_retention_ms` | 删除文件 |

三处固定保护，任何一步都不得删除：

1. `rustup/update-cache/dist/**`：rustup 引导目录。该目录的 `rustup-init` 与 `archive/**` 内容相同，`uk_artifact_kind_sha256` 只允许同一 SHA-256 登记一条，若按孤儿回收会让内网首次安装永久失败。
2. 任一路径段等于 `client-manifests` 的派生产物：由 manifest 重写生成，可随时重建。
3. 正在下载中的缓存路径（见下节活跃路径集合）。

删除元数据前先做安全判定：路径为空、含 `\0` 或无法在存储根内解析时，只删除元数据并告警「代理缓存元数据路径非法，删除元数据但不访问文件」；命中活跃路径、引导目录或领域引用时不删除元数据（保留记录等待下次判定）。领域引用通过 `find_domain_referenced_paths` 分 500 一批查询 `artifact.storage_path`、`crate_version.storage_path`、`rustup_package_file.storage_path`，查询异常时按「全部已引用」处理，宁可少删。

#### 下载并发限流

所有代理回源（`ProxyFetcher::fetch_object` 与 `fetch_text`）在每次尝试前申请名额，`ProxyDownloadPermit` 释放时同时归还代理级与全局级许可：

- 代理级上限取端点 `maxConcurrentDownloads`（`<= 0` 回退 64），同一代理的并发上限可在运行期被端点配置改写。
- 全局级上限取 `[proxy.concurrency]`：Cargo 通道用 `effective_cargo()`，rustup 通道用 `effective_rustup()`，缺省继承 `max`（默认 64）。
- 代理键优先级：`proxyRepositoryId` → `proxyCode` → `upstreamRoot`，即 `id:{id}` / `code:{code}` / `upstream:{root}`。
- 等待名额被取消时返回 `500` + `PROXY_FETCH_INTERRUPTED`「等待代理下载并发名额时被中断」。

#### 后台重新验证有界执行器

实现位置：`crates/rsp-platform/src/proxy/revalidation.rs`，由 `ProxyFetcher::start_revalidation` 调用：

- 并发上限取 `[proxy.cache] swr_max_concurrency`（`clamp(1, 1024)`，默认 64），排队容量取 `swr_queue_capacity`（最小 1，默认 512）；准入总量上限为「并发数 + 排队容量」，超出即拒绝。
- 同一 `flightKey`（`{namespace}|{repositoryCode}|{cacheKey}`）同时只允许一个在飞任务，重复提交返回 `Inflight` 并跳过，不做排队。
- 队列满返回 `Rejected`：不阻塞客户端、保留旧缓存内容直接返回，并记告警「代理缓存后台重新验证队列已满，保留旧内容」。
- 任务开始先置 `REVALIDATING`，失败置 `STALE` 并记告警「后台重新验证代理缓存失败」，成功则更新元数据；无论成功、失败还是 panic，守卫都会归还在飞键与准入名额。
- 队列为进程级单例（`global_revalidation_queue`），关闭语义由进程退出隐式完成。

#### 活跃缓存路径

`ProxyFetcher::fetch_object` 进入时把 `request.cacheKey()` 归一化后登记到进程级活跃集合，返回结果或报错时由守卫自动移除；`ProxyCacheCleanupService` 用同一集合判定「正在下载」，避免清理任务删掉正在写入的缓存文件。该集合仅进程内可见。
