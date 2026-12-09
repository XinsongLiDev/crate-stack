# 枚举协议

## 本文档回答什么

跨 API、数据库、GUI 传输的枚举取值约定。

## 规则

- 枚举在 JSON、数据库、跨服务传输中**一律使用稳定 `int code`**，禁止持久化或传输枚举名称。
- 已发布的 code 不可修改、不可复用；废弃枚举保留 code 并标注废弃。
- Rust 侧使用 `#[repr(i32)]` 枚举 + `TryFrom<i32>`，转换失败返回 `AppError`。
- 数据库列使用 `INTEGER`，不使用 PG enum 类型。

## 取值表

### 管理端权限

| 枚举 | code |
| --- | --- |
| `AccessLevel` | ANONYMOUS=0, VIEWER=1, OPERATOR=2, SUPER_ADMIN=3 |
| `AdminRole` | SUPER_ADMIN=1, OPERATOR=2, VIEWER=3 |

- `AccessLevel` 是「请求需要多高权限」与「当前账号拥有多高权限」的统一刻度，数值越大权限越高，
  比较用 `allows`（拥有级别 ≥ 需要级别）。级别只决定**页面入口**与前端菜单裁剪。
- `AdminRole` 是配置文件里 `users[].role` 的兼容取值，映射到内置角色编码
  `super_admin` / `operator` / `viewer`；数据库中的角色以 `admin_role.code` 为准，可以是任意自定义编码。

`Permission` 是业务权限（不是枚举落库，而是稳定 int code，见下表），决定**接口是否放行**。
编号按域分段：100 仓库与代理、200 Cargo、300 Rustup、400 运维、500 配置与集成、600 用户与角色；
新增权限只能在对应域末位追加。

| code | 名称 | 说明 |
| --- | --- | --- |
| 101 | `REPOSITORY_READ` | 查看仓库与代理源配置 |
| 102 | `REPOSITORY_WRITE` | 新增、修改、删除仓库与代理源 |
| 201 | `CARGO_USER_READ` | 查看 Cargo 用户 |
| 202 | `CARGO_USER_WRITE` | 管理 Cargo 用户与其发布令牌 |
| 211 | `CARGO_REPOSITORY_READ` | 查看 Cargo 仓库导入导出任务 |
| 212 | `CARGO_REPOSITORY_WRITE` | 执行 Cargo 仓库导入导出与本地打包 |
| 301 | `RUSTUP_READ` | 查看 rustup 快照、通道与同步任务 |
| 302 | `RUSTUP_WRITE` | 触发 rustup 同步、修改通道指针 |
| 311 | `RUSTUP_REPOSITORY_READ` | 查看 rustup 仓库导入导出任务 |
| 312 | `RUSTUP_REPOSITORY_WRITE` | 执行 rustup 仓库导入导出与上传会话 |
| 401 | `JOB_READ` | 查看任务中心 |
| 402 | `JOB_WRITE` | 取消、重试任务 |
| 411 | `SYSTEM_READ` | 查看仪表盘、指标、内存、日志与网络探测 |
| 412 | `SCAN_WRITE` | 触发本地扫描 |
| 421 | `ARTIFACT_READ` | 查看制品 |
| 422 | `ARTIFACT_WRITE` | 删除或登记制品 |
| 501 | `WEBHOOK_READ` | 查看 Webhook 端点与投递记录 |
| 502 | `WEBHOOK_WRITE` | 管理 Webhook 端点与重投 |
| 511 | `CHUNK_UPLOAD` | 使用分片上传会话 |
| 601 | `USER_READ` | 查看管理端用户 |
| 602 | `USER_WRITE` | 新增、修改、停用、删除管理端用户 |
| 611 | `ROLE_READ` | 查看角色 |
| 612 | `ROLE_WRITE` | 新增、修改、删除角色 |

上表的名称与说明是文档描述；接口 `GET /api/admin/permissions` 只下发 `code`、
`name`（英文标识）与 `categoryCode`（分组键 `repository`/`cargo`/`rustup`/`operations`/`integration`/`identity`），
分组标题与说明由前端按 code 本地化；角色编辑对话框以 `categoryCode` 为父节点、
权限为叶子渲染两层勾选树，勾选父节点等于整组授权。

内置角色的权限集合（`crates/rsp-common/src/permission.rs`）：

| 内置角色 | 级别 | 权限数 | 权限范围 |
| --- | --- | --- | --- |
| `super_admin` | 3 | 23 | 权限目录全集 |
| `operator` | 2 | 19 | 只读全集 + 全部写操作，除去 601/602/611/612（用户与角色） |
| `viewer` | 1 | 11 | 只读类：101/201/211/301/311/401/411/421/501/601/611 |

权限集合在 JSON 里是升序 int code 数组（如 `[101,401,411,421]`），落库为
`admin_role.permissions_json` 的 JSON 文本；进程内用 `PermissionSet`（64 位位图）判定。
权限目录与「路径 → 权限」映射见 [auth.md](auth.md)。

### 仓库与制品

| 枚举 | code |
| --- | --- |
| `RepositoryKind` | CARGO=1, RUSTUP=2 |
| `ArtifactKind` | CARGO_CRATE=1, RUSTUP_FILE=2, EXPORT_BUNDLE=3 |
| `ArtifactSource` | WEB_UPLOAD=1, CLI_UPLOAD=2, PROXY_CACHE=3, SYNC=4, CARGO_PUBLISH=5, LOCAL_SCAN=6 |
| `CrateVersionSource` | CARGO_PUBLISH=1, WEB_UPLOAD=2, CLI_UPLOAD=3, PROXY_CACHE=4, SYNC=5, LOCAL_SCAN=6 |

### 任务

| 枚举 | code |
| --- | --- |
| `JobStatus` | PENDING=1, RUNNING=2, SUCCESS=3, FAILED=4, CANCELED=5 |
| `JobType` | RUSTUP_SYNC=1, CARGO_PROXY_PREFETCH=2, IMPORT=3, EXPORT=4, LOCAL_IMPORT_SCAN=5, METADATA_REBUILD=6, STORAGE_RECONCILE=7, CARGO_EXPORT=8, RUSTUP_IMPORT=9 |

### 代理

| 枚举 | code |
| --- | --- |
| `ProxyProtocolType` | CARGO=1, RUSTUP=2 |
| `ProxyEndpointKind` | CARGO_INDEX=1, CARGO_CRATES=2, RUSTUP_DIST=3, RUSTUP_UPDATE=4 |
| `ProxyCacheNamespace` | GENERIC=1, CARGO_INDEX=2, CARGO_CRATE=3, RUSTUP_DIST=4, RUSTUP_UPDATE=5, RUSTUP_MANIFEST=6 |
| `ProxyCacheEntryState` | READY=1, STALE=2, REVALIDATING=3, INVALID=4 |
| `ProxyDiscoverySource` | PRESET=1, CARGO_CONFIG=2, CONVENTION=3 |
| `ProxyDiscoveryConfidence` | HIGH=1, MEDIUM=2, LOW=3 |

### rustup

| 枚举 | code |
| --- | --- |
| `RustupSnapshotMode` | METADATA=1, SELECTED=2, FULL=3 |
| `RustupSnapshotStatus` | PENDING=1, RUNNING=2, SUCCESS=3, FAILED=4 |
| `RustupChannelPointerStatus` | DISCOVERED=1, MIRRORING=2, READY=3, PROMOTED=4 |
| `RustupPackageFileStatus` | PENDING=1, DOWNLOADING=2, DOWNLOADED=3, FAILED=4 |
| `RustupSyncTaskStatus` | PENDING=1, RUNNING=2, PAUSED=3, STOPPING=4, STOPPED=5, SUCCESS=6, PARTIAL_FAILED=7, FAILED=8, CANCELED=9, CANCELING=10 |
| `RustupSyncTaskPhase` | METADATA=1, PLANNING=2, DOWNLOADING=3, VERIFYING=4, COMPLETED=5 |
| `RustupSyncTaskAction` | PAUSE=1, RESUME=2, STOP=3, CANCEL=4, RETRY_FAILED=5, DELETE=6 |
| `RustupSyncFileStatus` | PENDING=1, QUEUED=2, RUNNING=3, PAUSED=4, DOWNLOADED=5, FAILED=6, SKIPPED=7 |
| `RustupExportSelectionMode` | ALL=1, VERSIONS=2, CHANNEL_POINTERS=3 |
| `RustupProxySelectionMode` | AUTO=1, INCLUDE=2 |
| `RustupVersionChainScope` | FULL=1, SELECTED=2 |

### 本地扫描与分片上传

| 枚举 | code |
| --- | --- |
| `LocalScanType` | IMPORT_INBOX=1, REBUILD_METADATA=2, STORAGE_RECONCILE=3 |
| `LocalScanFileType` | CARGO_CRATE=1, CARGO_REPOSITORY_BUNDLE=2, RUSTUP_FILE=3, RUSTUP_REPOSITORY_BUNDLE=4, METADATA_RECORD=5 |
| `LocalScanItemStatus` | IMPORTED=1, SKIPPED=2, FAILED=3, MOVED=4, COPIED=5, DELETED=6 |
| `ChunkUploadType` | REPOSITORY_BUNDLE=5 |

### 部署与网络环境

| 枚举 | code |
| --- | --- |
| `DeploymentMode` | AUTO=1, INTRANET=2, INTERNET=3, MIXED=4 |
| `NetworkEnvironment` | UNKNOWN=0, INTRANET=1, INTERNET=2, MIXED=3, LOCKED_OFFLINE=4 |

两个枚举含义不同：`DeploymentMode` 是 `[deployment] mode` 的配置值（1 为自动判定，服务端再推导出实际环境），`NetworkEnvironment` 是推导结果，`0` 表示尚未判定。二者 code 重叠但不可互换：`GET /api/system/network-environment` 同时返回 `deploymentMode` 与 `environment` 两个字段。

### 供应链治理与事件订阅

| 枚举 | code |
| --- | --- |
| `WebhookEventType` | CRATE_PUBLISHED=1, CRATE_YANKED=2, CRATE_UNYANKED=3, OWNER_ADDED=4, OWNER_REMOVED=5 |
| `WebhookDeliveryStatus` | PENDING=1, DELIVERING=2, SUCCEEDED=3, FAILED=4 |

`WebhookEventType` 的协议名称（`X-RSP-Event` 请求头取值）依次为 `crate.published`、`crate.yanked`、
`crate.unyanked`、`owner.added`、`owner.removed`；数字 code 用于数据库 `webhook_delivery.event_type`
与订阅的 `events` 数组，协议名称仅出现在 HTTP 头，两者不可互换。

## 新增枚举流程

1. 在本文档登记名称与 code。
2. 在 `rsp-common/src/enums/` 增加 `#[repr(i32)]` 定义与 `TryFrom<i32>`。
3. 数据库列使用 `INTEGER`，迁移脚本只加列不加约束枚举。
4. 若属于破坏性变更，必须新增 ADR。