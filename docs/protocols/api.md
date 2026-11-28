# API 端点清单

由 Java 控制器机械提取（源：/home/xinsongli/projects/rust-rsp/server），迁移到 Rust 时必须逐条对齐路径、方法与语义。

统一响应模型见 [http.md](http.md)，错误码见 [errors.md](errors.md)。

## AdminSessionController

基址：`/api/admin/session`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/admin/session` | `status` |
| POST | `/api/admin/session` | `login` |
| DELETE | `/api/admin/session` | `logout` |

## ArtifactController

基址：`/api/artifacts`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/artifacts` | `searchArtifacts` |
| GET | `/api/artifacts/{artifactId}/download` | `downloadArtifact` |

## CargoExportTaskController

基址：`/api/cargo-repositories/export-tasks`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/cargo-repositories/export-tasks` | `createTask` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}` | `getTask` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}/download` | `downloadTask` |
| GET | `/api/cargo-repositories/export-tasks/{jobId}/artifacts/{fileName}/download` | `downloadArtifact` |

## CargoRegistryController

基址：`/api/cargo/{registryCode}`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/cargo/{registryCode}/config.json` | `config` |
| GET | `/api/cargo/{registryCode}/versions` | `searchVersions` |
| POST | `/api/cargo/{registryCode}/indexes/rebuild` | `rebuildIndex` |
| GET | `/api/cargo/{registryCode}/proxy/config.json` | `proxyConfig` |
| GET | `/api/cargo/{registryCode}/login` | `loginInfo` |
| GET | `/api/cargo/{registryCode}/proxy/{*indexPath}` | `proxyIndex` |
| GET | `/api/cargo/{registryCode}/proxy-api/v1/crates/{crateName}/{version}/download` | `proxyDownload` |
| GET | `/api/cargo/{registryCode}/proxy-api/api/v1/crates` | `proxySearch` |
| GET | `/api/cargo/{registryCode}/{*indexPath}` | `index` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/new` | `publish` |
| GET | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{version}/download` | `download` |
| GET | `/api/cargo/{registryCode}/api/v1/crates` | `search` |
| DELETE | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{version}/yank` | `yank` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/{version}/unyank` | `unyank` |
| GET | `/api/cargo/{registryCode}/api/v1/me` | `me` |
| GET | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` | `listOwners` |
| PUT | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` | `addOwners` |
| DELETE | `/api/cargo/{registryCode}/api/v1/crates/{crateName}/owners` | `removeOwners` |

## CargoRepositoryBundleController

基址：`/api/cargo-repositories`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/cargo-repositories/{registryCode}/export` | `exportRepository` |
| POST | `/api/cargo-repositories/{registryCode}/import` | `importRepository` |
| POST | `/api/cargo-repositories/{registryCode}/bundles/pack` | `packRepository` |

## CargoUserController

基址：`/api/admin/cargo-users`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/admin/cargo-users` | `createUser` |
| GET | `/api/admin/cargo-users` | `listUsers` |
| GET | `/api/admin/cargo-users/{username}` | `getUser` |
| POST | `/api/admin/cargo-users/{username}/regenerate-token` | `regenerateToken` |
| PUT | `/api/admin/cargo-users/{username}/enable` | `enableUser` |
| PUT | `/api/admin/cargo-users/{username}/disable` | `disableUser` |
| PATCH | `/api/admin/cargo-users/{username}` | `updateUser` |
| DELETE | `/api/admin/cargo-users/{username}` | `deleteUser` |

## ChunkUploadController

基址：`/api/chunk-uploads`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/chunk-uploads` | `createSession` |
| GET | `/api/chunk-uploads/{uploadId}` | `getSession` |
| POST | `/api/chunk-uploads/{uploadId}/chunks/{chunkIndex}` | `uploadChunk` |
| POST | `/api/chunk-uploads/{uploadId}/complete` | `complete` |

## DashboardController

基址：`/api/dashboard`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/dashboard` | `getDashboard` |

## HealthController

基址：`/`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/health` | `health` |

## JobController

基址：`/api/jobs`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/jobs/page` | `listJobs` |
| GET | `/api/jobs/{jobId}` | `getJob` |
| POST | `/api/jobs/rustup-sync` | `createRustupSync` |

## LocalScanController

基址：`/api/local-scans`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/local-scans/config` | `getConfig` |
| POST | `/api/local-scans/import-inbox` | `scanImportInbox` |
| POST | `/api/local-scans/rebuild-metadata` | `rebuildMetadata` |
| POST | `/api/local-scans/storage-reconcile` | `reconcileStorage` |
| POST | `/api/local-scans/tasks` | `createTask` |
| GET | `/api/local-scans/tasks/{jobId}` | `getTask` |
| POST | `/api/local-scans/tasks/{jobId}/cancel` | `cancelTask` |

## ProxyRepositoryController

基址：`/api/proxy-repositories`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/proxy-repositories` | `listProxyRepositories` |
| GET | `/api/proxy-repositories/test` | `testEffectiveEndpoints` |
| GET | `/api/proxy-repositories/presets` | `listProxyUpstreamPresets` |
| GET | `/api/proxy-repositories/{proxyRepositoryId}/test` | `testProxyRepository` |
| POST | `/api/proxy-repositories/discover` | `discoverProxyUpstream` |
| POST | `/api/proxy-repositories` | `createProxyRepository` |
| PUT | `/api/proxy-repositories/{proxyRepositoryId}` | `updateProxyRepository` |
| DELETE | `/api/proxy-repositories/{proxyRepositoryId}` | `deleteProxyRepository` |
| GET | `/api/proxy-repositories/bindings` | `listBindings`（不带 page/size 返回数组，带齐返回分页对象） |
| POST | `/api/proxy-repositories/bindings` | `createBinding` |
| PUT | `/api/proxy-repositories/bindings/{bindingId}` | `updateBinding` |
| DELETE | `/api/proxy-repositories/bindings/{bindingId}` | `deleteBinding` |

### 代理仓库域实现约定

- 列表端点统一为 `GET /api/proxy-repositories`，分页参数 `page`（默认 1）、`size`（默认 20，上限 100）。
- 排序：代理仓库按 `protocol_type ASC, id ASC`；绑定按 `priority ASC, id ASC`。
- 预设内置于 `crates/rsp-platform/src/proxy/preset.rs`，共 11 条（`rsproxy`、`crates-io`、`rustup-official`、`tuna`、`ustc`、`sjtu`、`aliyun`、`huawei`、`nju`、`bfsu`、`tencent`），不再读取外部 YAML。
- 上游发现：`POST /api/proxy-repositories/discover` 命中预设时返回 `source = 1`（PRESET）、`confidence = 1`（HIGH）；否则读取上游 `config.json`，成功返回 `source = 2`（CARGO_CONFIG）/`confidence = 2`（MEDIUM），失败回退通用路径返回 `source = 3`（CONVENTION）/`confidence = 3`（LOW）。
- 网络默认值：`connectTimeoutMs = 10000`、`readTimeoutMs = 30000`、`responseTimeoutMs = 30000`、`downloadIdleTimeoutMs = 60000`、`downloadTotalTimeoutMs = 300000`、`retryCount = 0`、`retryBackoffMs = 500`、`maxRedirects = 10`、`maxConcurrentDownloads = 64`、`tlsVerify = true`。
- 探测路径：Cargo sparse index 用 `config.json`，Cargo crates 用 `cfg-if/cfg-if-1.0.0.crate`（或 `{crate}/{version}/download` 形式），rustup dist 用 `dist/channel-rust-stable.toml`，rustup update 用 `release-stable.toml`。
- 默认代理仓库编码 `crates-io`、`rust-lang-static` 与默认绑定（`hosted` + `crates-io`、`rustup` + `rust-lang-static`）禁止删除，需改为禁用。

## RepositoryController

基址：`/api/repositories`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/repositories` | `listRepositories` |
| GET | `/api/repositories/configs` | `listRepositoryConfigs` |
| GET | `/api/repositories/{repositoryId}/config` | `getRepositoryConfig` |
| POST | `/api/repositories` | `createRepository` |
| POST | `/api/repositories/configs` | `createRepositoryConfig` |
| PUT | `/api/repositories/{repositoryId}/config` | `updateRepositoryConfig` |
| DELETE | `/api/repositories/{repositoryId}/config` | `deleteRepositoryConfig` |
| GET | `/api/repositories/{kind}/export` | `exportRepository` |
| POST | `/api/repositories/{kind}/import` | `importRepository` |

### 仓库域请求与响应

七个已实现端点（导出/导入待实现）的字段与规则如下，JSON 一律 camelCase。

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

## RustupChannelPointerController

基址：`/api/rustup/channels`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/rustup/channels` | `listPointers` |
| GET | `/api/rustup/channels/page` | `listPointers` |
| POST | `/api/rustup/channels/{snapshotId}/promote` | `promoteSnapshot` |

## RustupExportTaskController

基址：`/api/rustup/export-tasks`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/rustup/export-tasks` | `createTask` |
| GET | `/api/rustup/export-tasks/{jobId}` | `getTask` |
| GET | `/api/rustup/export-tasks/{jobId}/download` | `downloadTask` |
| GET | `/api/rustup/export-tasks/{jobId}/artifacts/{fileName}/download` | `downloadArtifact` |

## RustupProxyController

基址：`/api/rustup`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/rustup/dist/{*path}` | `dist` |
| GET | `/api/rustup/update/{*path}` | `updateRoot` |

## RustupReleaseVersionController

基址：`/api/rustup/releases`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/rustup/releases` | `listReleaseVersions` |
| POST | `/api/rustup/releases/sync` | `syncReleaseVersions` |
| POST | `/api/rustup/releases/sync-bundled` | `syncBundledReleaseVersions` |

## RustupRepositoryBundleController

基址：`/api/rustup-repositories`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions` | `createMultiVolumeUploadSession` |
| GET | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}` | `getMultiVolumeUploadSession` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/volumes/{volumeIndex}` | `uploadMultiVolume` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume-sessions/{uploadId}/complete` | `completeMultiVolumeUpload` |
| GET | `/api/rustup-repositories/{repositoryCode}/export` | `exportRepository` |
| POST | `/api/rustup-repositories/{repositoryCode}/export` | `exportRepositoryWithSelection` |
| GET | `/api/rustup-repositories/{repositoryCode}/export-multivolume` | `exportRepositoryMultiVolume` |
| POST | `/api/rustup-repositories/{repositoryCode}/export-multivolume` | `exportRepositoryMultiVolumeWithSelection` |
| GET | `/api/rustup-repositories/{repositoryCode}/exports/{fileName}` | `downloadRepositoryFile` |
| POST | `/api/rustup-repositories/{repositoryCode}/import` | `importRepository` |
| POST | `/api/rustup-repositories/{repositoryCode}/import-multivolume` | `importRepositoryMultiVolume` |

## RustupSnapshotController

基址：`/api/rustup/snapshots`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/rustup/snapshots` | `listSnapshots` |
| GET | `/api/rustup/snapshots/{snapshotId}` | `getSnapshot` |
| GET | `/api/rustup/snapshots/{snapshotId}/files` | `listPackageFiles` |
| GET | `/api/rustup/snapshots/{snapshotId}/matrix` | `getMatrix` |
| GET | `/api/rustup/snapshots/{snapshotId}/options` | `getOptions` |
| DELETE | `/api/rustup/snapshots/{snapshotId}` | `deleteSnapshot` |

## RustupSyncTaskController

基址：`/api/rustup/sync-tasks`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| POST | `/api/rustup/sync-tasks` | `createTask` |
| GET | `/api/rustup/sync-tasks` | `listTasks` |
| GET | `/api/rustup/sync-tasks/{taskId}` | `getTask` |
| GET | `/api/rustup/sync-tasks/{taskId}/files` | `listFiles` |
| GET | `/api/rustup/sync-tasks/{taskId}/live` | `liveTask` |
| POST | `/api/rustup/sync-tasks/{taskId}/pause` | `pause` |
| POST | `/api/rustup/sync-tasks/{taskId}/resume` | `resume` |
| POST | `/api/rustup/sync-tasks/{taskId}/stop` | `stop` |
| POST | `/api/rustup/sync-tasks/{taskId}/cancel` | `cancel` |
| POST | `/api/rustup/sync-tasks/{taskId}/retry-failed` | `retryFailed` |
| DELETE | `/api/rustup/sync-tasks/{taskId}` | `deleteTask` |

## SystemEnvironmentController

基址：`/api/system`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/system/network-environment` | `getNetworkEnvironment` |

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
7. 探测使用 `HEAD` 请求，超时 `5000` ms，状态码 `200..500` 视为可达；受部署模式能力约束的端点直接判定为不可达。
