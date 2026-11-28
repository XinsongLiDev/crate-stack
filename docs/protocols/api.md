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
| GET | `/api/proxy-repositories/page` | `listProxyRepositories` |
| GET | `/api/proxy-repositories/test` | `testEffectiveEndpoints` |
| GET | `/api/proxy-repositories/presets` | `listProxyUpstreamPresets` |
| GET | `/api/proxy-repositories/{proxyRepositoryId}/test` | `testProxyRepository` |
| POST | `/api/proxy-repositories/discover` | `discoverProxyUpstream` |
| POST | `/api/proxy-repositories` | `createProxyRepository` |
| PUT | `/api/proxy-repositories/{proxyRepositoryId}` | `updateProxyRepository` |
| DELETE | `/api/proxy-repositories/{proxyRepositoryId}` | `deleteProxyRepository` |
| GET | `/api/proxy-repositories/bindings` | `listBindings` |
| GET | `/api/proxy-repositories/bindings` | `listBindings` |
| POST | `/api/proxy-repositories/bindings` | `createBinding` |
| PUT | `/api/proxy-repositories/bindings/{bindingId}` | `updateBinding` |
| DELETE | `/api/proxy-repositories/bindings/{bindingId}` | `deleteBinding` |

## RepositoryController

基址：`/api/repositories`

| 方法 | 路径 | 处理器 |
| --- | --- | --- |
| GET | `/api/repositories/page` | `listRepositories` |
| GET | `/api/repositories/configs` | `listRepositoryConfigs` |
| GET | `/api/repositories/{repositoryId}/config` | `getRepositoryConfig` |
| POST | `/api/repositories` | `createRepository` |
| POST | `/api/repositories/configs` | `createRepositoryConfig` |
| PUT | `/api/repositories/{repositoryId}/config` | `updateRepositoryConfig` |
| DELETE | `/api/repositories/{repositoryId}/config` | `deleteRepositoryConfig` |
| GET | `/api/repositories/{kind}/export` | `exportRepository` |
| POST | `/api/repositories/{kind}/import` | `importRepository` |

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
