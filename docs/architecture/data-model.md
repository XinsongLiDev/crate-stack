# 数据模型

## 本文档回答什么

24 张表的列语义与索引清单，以及 SeaORM 迁移约定。**列类型与方言映射不在这里重复**，
见 [database.md](database.md#方言差异)；表结构的唯一事实来源是迁移文件，实体定义与本文档
必须与迁移一致，不一致时先改迁移再改文档。

## 通用约定

- 主键统一自增 `id`；时间列由应用写入（PG `TIMESTAMPTZ` / SQLite 文本 RFC 3339），实体层统一 `DateTimeWithTimeZone`。
- 枚举列统一 `INTEGER`，取值见 [../protocols/enums.md](../protocols/enums.md)。
- 大文件不入库：只保存 `storage_path`（相对存储根）、`size_bytes`、`sha256`。
- 迁移文件命名 `YYYYMMDDHHMMSS_name.sql`，禁止手改生产库结构。

## 表清单

| 表 | 说明 | 列数 |
| --- | --- | --- |
| `admin_role` | 管理端角色表 | 9 |
| `admin_user` | 管理端用户表 | 11 |
| `artifact` | 制品元数据表 | 12 |
| `cargo_crate_owner` | Cargo crate owner 关系表 | 6 |
| `cargo_user` | Cargo registry 用户表 | 8 |
| `crate_version` | Cargo registry crate 版本表 | 32 |
| `job` | 后台任务表 | 13 |
| `local_scan_lease` | 本地扫描全局租约表 | 6 |
| `proxy_cache_entry` | 代理缓存条目元数据表 | 24 |
| `proxy_repository` | 代理仓库表 | 24 |
| `repository` | 仓库配置表 | 8 |
| `repository_proxy_binding` | 本地仓库代理绑定表 | 8 |
| `rustup_channel_pointer` | rustup 内网 channel 指针表 | 11 |
| `rustup_package_file` | rustup 快照包文件表 | 18 |
| `rustup_release_version` | rustup 官方发布版本目录表 | 10 |
| `rustup_snapshot` | rustup 工具链版本快照表 | 19 |
| `rustup_snapshot_scope` | rustup 快照显式同步范围表 | 8 |
| `rustup_sync_task` | rustup 同步任务表 | 28 |
| `rustup_sync_task_file` | rustup 文件级同步任务表 | 22 |
| `rustup_sync_task_proxy` | rustup 同步任务代理快照表 | 19 |
| `rustup_target_matrix` | rustup host target 矩阵表 | 9 |
| `sha256_mtime_cache` | SHA-256 mtime 缓存表 | 6 |
| `webhook_endpoint` | Webhook 订阅端点表 | 9 |
| `webhook_delivery` | Webhook 投递记录表 | 13 |

合计 24 张表 + 71 条索引。每节只列「列名 + 非显然语义 + 索引」，列类型、长度与非空约束由迁移文件
与 `crates/cratestack-infra/tests/entity_columns.rs` 保证。

## admin_role

管理端角色表：角色 = 访问级别 + 权限集合，内置角色不可删除。

列（9）：`id`、`code`、`name`、`description`、`level`、`permissions_json`、`builtin`、`created_at`、`updated_at`。

- `code`：稳定角色编码，如 `super_admin` / `operator` / `viewer`，用户与令牌都按它引用
- `name`：展示名称
- `level`：入口访问级别 code，0 匿名 / 1 只读 / 2 运维 / 3 超级用户
- `permissions_json`：权限 int code 数组的 JSON 文本，如 `[101,401,411]`
- `builtin`：是否内置角色；内置角色不可删除，编码与级别不可修改

索引（1）：`uk_admin_role_code`（UNIQUE ``code``）。

## admin_user

管理端用户表：口令以 Argon2id 摘要保存，角色按 code 引用 admin_role。

列（11）：`id`、`username`、`password_hash`、`display_name`、`role_code`、`enabled`、`description`、`last_login_at`、`created_at`、`updated_at`、`credential_version`。

- `username`：登录名，入库前统一小写，长度 3–64
- `password_hash`：Argon2id 口令摘要（PHC 字符串），响应中永不返回
- `role_code`：角色编码，引用 `admin_role.code`
- `last_login_at`：最近登录时间
- `credential_version`：凭据版本，默认 1；口令变更时递增，旧会话令牌中的版本不匹配即失效

索引（2）：`uk_admin_user_username`（UNIQUE ``username``）、`idx_admin_user_role`（INDEX ``role_code``）。

## artifact

制品元数据表。

列（12）：`id`、`kind`、`source`、`package_name`、`package_version`、`file_name`、`storage_path`、`size_bytes`、`sha256`、`content_type`、`created_at`、`updated_at`。

- `kind`：制品类型 code
- `source`：制品来源 code
- `package_name`：包名或工具链名称
- `package_version`：包版本或工具链版本
- `file_name`：原始文件名
- `storage_path`：存储相对路径
- `size_bytes`：文件字节数
- `sha256`：文件 SHA-256
- `content_type`：内容类型

索引（7）：`uk_artifact_kind_sha256`（UNIQUE ``kind,sha256``）、`idx_artifact_kind_name`（INDEX ``kind,package_name``）、`idx_artifact_kind_version`（INDEX ``kind,package_version``）、`idx_artifact_file_name`（INDEX ``file_name``）、`idx_artifact_sha256`（INDEX ``sha256``）、`idx_artifact_storage_path`（INDEX ``storage_path``）、`idx_artifact_created_at`（INDEX ``created_at``）。

## cargo_crate_owner

Cargo crate owner 关系表。

列（6）：`id`、`registry_code`、`crate_name`、`cargo_user_id`、`owner_login`、`created_at`。

- `registry_code`：registry 编码
- `crate_name`：crate 小写名称
- `cargo_user_id`：Cargo 用户 ID
- `owner_login`：Cargo 用户登录名

索引（3）：`uk_cargo_owner_registry_crate_login`（UNIQUE ``registry_code,crate_name,owner_login``）、`idx_cargo_owner_user_id`（INDEX ``cargo_user_id``）、`idx_cargo_owner_registry_crate`（INDEX ``registry_code,crate_name``）。

## cargo_user

Cargo registry 用户表。

列（8）：`id`、`username`、`token`、`enabled`、`description`、`created_at`、`updated_at`、`last_used_at`。

- `username`：用户名
- `token`：API Token
- `description`：用户描述
- `last_used_at`：最后使用时间

索引（4）：`uk_cargo_user_username`（UNIQUE ``username``）、`uk_cargo_user_token`（UNIQUE ``token``）、`idx_cargo_user_enabled`（INDEX ``enabled``）、`idx_cargo_user_created_at`（INDEX ``created_at``）。

## crate_version

Cargo registry crate 版本表。

列（32）：`id`、`registry_code`、`crate_name`、`crate_display_name`、`crate_version`、`semver_key`、`dependencies_json`、`features_json`、`features2_json`、`links`、`rust_version`、`description`、`license`、`license_file`、`readme`、`documentation`、`homepage`、`repository`、`keywords_json`、`categories_json`、`publisher`、`downloads`、`last_downloaded_at`、`published_at`、`yanked`、`size_bytes`、`sha256`、`file_name`、`storage_path`、`source`、`created_at`、`updated_at`。

- `registry_code`：registry 编码
- `crate_name`：crate 名称
- `crate_display_name`：crate 展示名称
- `crate_version`：crate 版本
- `semver_key`：忽略 build metadata 的 SemVer 唯一键
- `dependencies_json`：Cargo index 依赖 JSON
- `features_json`：Cargo index features JSON
- `features2_json`：Cargo index features2 JSON
- `links`：Cargo links 字段
- `rust_version`：rust-version 字段
- `description`：crate 描述
- `license`：许可证 SPDX 表达式
- `license_file`：许可证文件相对路径
- `readme`：README 相对路径
- `documentation`：文档地址
- `homepage`：主页地址
- `repository`：源码仓库地址
- `keywords_json`：关键词 JSON 数组
- `categories_json`：分类 JSON 数组
- `publisher`：发布者登录名
- `downloads`：累计下载次数，默认 0
- `last_downloaded_at`：最近一次下载时间
- `published_at`：上游发布时间，稀疏索引 `pubtime` 的来源；本地发布取发布时刻，重建/导入缺失时为 NULL
- `yanked`：是否 yanked
- `size_bytes`：文件字节数
- `sha256`：crate 文件 SHA-256
- `file_name`：原始文件名
- `storage_path`：存储相对路径
- `source`：来源 code

索引（8）：`uk_crate_version_registry_name_semver`（UNIQUE ``registry_code,crate_name,semver_key``）、`idx_crate_version_name`（INDEX ``crate_name``）、`idx_crate_version_registry_name`（INDEX ``registry_code,crate_name``）、`idx_crate_version_sha256`（INDEX ``sha256``）、`idx_crate_version_storage_path`（INDEX ``storage_path``）、`idx_crate_version_updated_at`（INDEX ``updated_at``）、`idx_crate_version_downloads`（INDEX ``downloads``）、`idx_crate_version_published_at`（INDEX ``published_at``）。

## job

后台任务表。

列（13）：`id`、`type`、`status`、`title`、`progress`、`request_json`、`result_json`、`error_message`、`attempts`、`lease_expires_at`、`lease_owner`、`created_at`、`updated_at`。

- `type`：任务类型 code
- `status`：任务状态 code
- `title`：任务标题
- `progress`：进度百分比
- `request_json`：请求参数 JSON
- `result_json`：结果 JSON
- `error_message`：失败原因
- `attempts`：已领取次数，每次 `Pending → Running` 的原子领取都会 +1，用于判定重试预算是否用尽
- `lease_expires_at`：运行租约到期时间；为空或已过期且 `status = Running` 时视为原进程崩溃，
  启动恢复会把它退回 `Pending` 并重新投递
- `lease_owner`：租约持有者的进程级唯一标识（`pid-启动时刻纳秒`）；续租与停机退回只作用于本进程持有的任务，避免多实例下误改其他进程的任务

索引（3）：`idx_job_status_created_at`（INDEX ``status,created_at``）、`idx_job_type_created_at`（INDEX ``type,created_at``）、`idx_job_status_lease`（INDEX ``status,lease_expires_at``）。

## local_scan_lease

本地扫描全局租约表。

列（6）：`id`、`lock_name`、`owner_token`、`expires_at`、`created_at`、`updated_at`。

- `lock_name`：租约名称
- `owner_token`：当前持有者令牌
- `expires_at`：租约到期时间毫秒

索引（1）：`uk_local_scan_lease_name`（UNIQUE ``lock_name``）。

## proxy_cache_entry

代理缓存条目元数据表。

读取该表时的数据库错误向上返回错误码 `50001`（`InternalError`，HTTP 500）的服务端错误，不再伪装成「无元数据」：缓存命中路径必须中止并报告错误，避免把数据库故障误判为未命中、复用陈旧状态或错误回源。元数据写入失败仍只记录日志，不影响已落盘文件继续被使用。

列（24）：`id`、`namespace`、`repository_code`、`cache_key`、`storage_path`、`size_bytes`、`sha256`、`content_type`、`upstream_etag`、`upstream_last_modified`、`source_fingerprint`、`source_proxy_repository_id`、`source_proxy_code`、`source_upstream_root`、`state`、`verified`、`domain_registered`、`file_modified_at`、`fetched_at`、`last_validated_at`、`last_access_at`、`expires_at`、`created_at`、`updated_at`。

- `namespace`：缓存命名空间 code
- `repository_code`：仓库编码
- `cache_key`：缓存键
- `storage_path`：文件存储相对路径
- `size_bytes`：文件字节数
- `sha256`：文件 SHA-256
- `content_type`：内容类型
- `upstream_etag`：上游 ETag
- `upstream_last_modified`：上游 Last-Modified
- `source_fingerprint`：来源指纹
- `source_proxy_repository_id`：来源代理仓库 ID
- `source_proxy_code`：来源代理仓库编码
- `source_upstream_root`：来源上游根地址
- `state`：条目状态 code
- `verified`：是否已校验
- `domain_registered`：是否已登记领域表
- `file_modified_at`：文件最后修改时间毫秒
- `fetched_at`：最近完整下载时间毫秒
- `last_validated_at`：最近验证时间毫秒
- `last_access_at`：最近访问时间毫秒
- `expires_at`：新鲜期截止时间毫秒

索引（6）：`uk_proxy_cache_entry_key`（UNIQUE ``namespace,repository_code,cache_key``）、`idx_proxy_cache_entry_state`（INDEX ``state``）、`idx_proxy_cache_entry_expires`（INDEX ``expires_at``）、`idx_proxy_cache_entry_access`（INDEX ``last_access_at``）、`idx_proxy_cache_entry_registered`（INDEX ``domain_registered``）、`idx_proxy_cache_entry_proxy`（INDEX ``source_proxy_repository_id``）。

## proxy_repository

代理仓库表。

列（24）：`id`、`code`、`name`、`protocol_types`、`upstream_base_url`、`cargo_index_url`、`cargo_crates_url`、`rustup_dist_url`、`rustup_update_url`、`enabled`、`connect_timeout_ms`、`read_timeout_ms`、`response_timeout_ms`、`download_idle_timeout_ms`、`download_total_timeout_ms`、`retry_count`、`retry_backoff_ms`、`max_redirects`、`max_concurrent_downloads`、`http_proxy_url`、`tls_verify`、`user_agent`、`created_at`、`updated_at`。

- `code`：代理仓库编码
- `name`：代理仓库名称
- `protocol_types`：代理支持的协议类型 code 列表，逗号分隔（如 `1,2`），至少一项
- `upstream_base_url`：镜像基础地址
- `cargo_index_url`：Cargo sparse index 上游根地址
- `cargo_crates_url`：Cargo crate 文件上游根地址
- `rustup_dist_url`：rustup dist server 上游根地址
- `rustup_update_url`：rustup update root 上游根地址
- `connect_timeout_ms`：连接超时毫秒
- `read_timeout_ms`：读取超时毫秒
- `response_timeout_ms`：响应超时毫秒
- `download_idle_timeout_ms`：下载空闲超时毫秒
- `download_total_timeout_ms`：下载总超时毫秒
- `retry_count`：失败重试次数
- `retry_backoff_ms`：重试退避毫秒
- `max_redirects`：最大重定向次数
- `max_concurrent_downloads`：最大并发下载数
- `http_proxy_url`：HTTP 代理地址
- `tls_verify`：是否校验证书
- `user_agent`：自定义 User-Agent

索引（2）：`uk_proxy_repository_code`（UNIQUE ``code``）、`idx_proxy_repository_enabled`（INDEX ``enabled``）。

## repository

仓库配置表。

列（8）：`id`、`code`、`name`、`kind`、`description`、`enabled`、`created_at`、`updated_at`。

- `code`：仓库编码
- `name`：仓库名称
- `kind`：仓库类型 code
- `description`：仓库说明

索引（1）：`uk_repository_code`（UNIQUE ``code``）。

## repository_proxy_binding

本地仓库代理绑定表。

列（8）：`id`、`repository_id`、`proxy_repository_id`、`priority`、`failover_policy`、`enabled`、`created_at`、`updated_at`。

- `repository_id`：本地仓库 ID
- `proxy_repository_id`：代理仓库 ID
- `priority`：优先级
- `failover_policy`：失败切换策略

索引（2）：`uk_repository_proxy_binding_pair`（UNIQUE ``repository_id,proxy_repository_id``）、`idx_repository_proxy_binding_priority`（INDEX ``repository_id,priority``）。

## rustup_channel_pointer

rustup 内网 channel 指针表。

列（11）：`id`、`channel`、`version`、`snapshot_id`、`status`、`scope_kind`、`scope_file_count`、`manifest_path`、`description`、`created_at`、`updated_at`。

- `channel`：内网 channel 名称
- `version`：指向的精确 Rust 版本
- `snapshot_id`：指向的 rustup 快照 ID
- `status`：指针状态 code
- `scope_kind`：提升范围 code，`0` 完整快照、`1` 仅同步选中范围
- `scope_file_count`：参与提升校验的包文件数量
- `manifest_path`：指向版本 manifest 存储相对路径；局部提升时指向冻结的派生 manifest
- `description`：指针操作说明

索引（2）：`uk_rustup_channel_pointer_channel`（UNIQUE ``channel``）、`idx_rustup_channel_pointer_version`（INDEX ``version``）。

## rustup_package_file

rustup 快照包文件表。

列（18）：`id`、`snapshot_id`、`package_name`、`component_kind`、`host_triple`、`target_triple`、`file_name`、`upstream_url`、`storage_path`、`sha256`、`size_bytes`、`available`、`selected`、`status`、`retry_count`、`error_message`、`created_at`、`updated_at`。

- `snapshot_id`：所属快照 ID
- `package_name`：package 名称
- `component_kind`：组件分类
- `host_triple`：host triple
- `target_triple`：target triple
- `file_name`：文件名
- `upstream_url`：上游下载 URL。写入前由 `crates/cratestack-rustup/src/manifest.rs` 的 `is_valid_upstream_url` 校验：只接受 `http` / `https` 且带 host 的地址，`username` / `password` / `query` / `fragment` 任一非空即判定非法（凭据会被写进客户端 manifest 与缓存键，查询参数与锚点在地址重写后也无法保持语义），非法条目在解析 manifest 时直接跳过、不入库
- `storage_path`：存储相对路径
- `sha256`：文件 SHA-256
- `size_bytes`：文件大小
- `available`：是否可用
- `selected`：是否被同步任务选中，用于局部提升时确定范围与最小安装闭包
- `status`：文件状态 code
- `retry_count`：重试次数
- `error_message`：失败原因

索引（6）：`uk_rustup_package_file_snapshot_url`（UNIQUE ``snapshot_id,upstream_url``）、`idx_rustup_package_file_snapshot_package`（INDEX ``snapshot_id,package_name``）、`idx_rustup_package_file_snapshot_status`（INDEX ``snapshot_id,status``）、`idx_rustup_package_file_snapshot_host_target`（INDEX ``snapshot_id,host_triple,target_triple``）、`idx_rustup_package_file_host_target`（INDEX ``host_triple,target_triple``）、`idx_rustup_package_file_storage_path`（INDEX ``storage_path``）。

## rustup_release_version

rustup 官方发布版本目录表。

列（10）：`id`、`version`、`channel`、`release_date`、`announcement_url`、`manifest_path`、`available`、`source`、`created_at`、`updated_at`。

- `version`：Rust 精确发布版本
- `channel`：版本所属 channel
- `release_date`：发布日期
- `announcement_url`：官方发布公告 URL
- `manifest_path`：rustup channel manifest 相对路径
- `available`：是否可选择
- `source`：同步来源

索引（3）：`uk_rustup_release_version`（UNIQUE ``version``）、`idx_rustup_release_date`（INDEX ``release_date``）、`idx_rustup_release_available`（INDEX ``available,release_date``）。

## rustup_snapshot

rustup 工具链版本快照表。

列（19）：`id`、`requested_version`、`version`、`version_key`、`channel`、`release_date`、`sync_mode`、`status`、`release_status`、`promoted_channel`、`total_files`、`downloaded_files`、`failed_files`、`total_bytes`、`downloaded_bytes`、`manifest_path`、`error_message`、`created_at`、`updated_at`。

- `requested_version`：用户请求版本
- `version`：精确 Rust 工具链版本
- `version_key`：快照唯一身份
- `channel`：channel 名称
- `release_date`：发布日期
- `sync_mode`：同步模式 code（`1` 元数据、`2` 部分、`3` 完整）；后续同步只允许按 `max(已有模式, 请求模式)` 升级，元数据同步或部分同步不会把完整快照降级
- `status`：快照状态 code
- `release_status`：发布状态 code
- `promoted_channel`：已提升到的内网 channel
- `total_files`：有效同步范围的文件总数（存在 `available = true` 且 `selected = true` 的包文件时只统计选中行，否则统计全部 available 行）
- `downloaded_files`：有效同步范围内已下载文件数
- `failed_files`：有效同步范围内失败文件数；大于 0 时快照 `status = 4`（FAILED）
- `total_bytes`：有效同步范围的总字节数
- `downloaded_bytes`：有效同步范围的已下载字节数
- `manifest_path`：manifest 存储相对路径
- `error_message`：失败原因

索引（3）：`uk_rustup_snapshot_version_key`（UNIQUE ``version_key``）、`idx_rustup_snapshot_version`（INDEX ``version``）、`idx_rustup_snapshot_status_created_at`（INDEX ``status,created_at``）。

## rustup_snapshot_scope

rustup 快照显式同步范围表：记录快照的权威范围（模式、平台、组件与 update-root 开关），与 `rustup_package_file.selected` 解耦，供补拉、补齐缓存与后续规划合并使用。

列（8）：`snapshot_id`、`sync_mode`、`host_triples`、`target_triples`、`components`、`include_rustup`、`last_task_id`、`scope_updated_at`。

- `snapshot_id`：快照 ID，主键
- `sync_mode`：范围模式 code（2 部分、3 完整）
- `host_triples`：host triple 列表 JSON
- `target_triples`：target triple 列表 JSON
- `components`：组件名列表 JSON
- `include_rustup`：是否包含 update-root 资源
- `last_task_id`：最近一次修改该范围的任务 ID
- `scope_updated_at`：范围最近更新时间

索引（0）：主键 `snapshot_id`，无业务二级索引。迁移会为已有快照回填：存在 `selected = true` 包文件时为模式 `2` 并聚合选中行的 host/target/component，否则为模式 `3`（完整范围）。

## rustup_sync_task

rustup 同步任务表。

列（28）：`id`、`job_id`、`jobrunr_job_id`、`snapshot_id`、`requested_version`、`resolved_version`、`sync_mode`、`include_rustup`、`status`、`phase`、`proxy_selection_mode`、`host_triples_json`、`target_triples_json`、`components_json`、`total_files`、`finished_files`、`failed_files`、`skipped_files`、`total_bytes`、`downloaded_bytes`、`pause_requested`、`stop_requested`、`error_message`、`preserve_selected`、`scope_file_ids`、`skip_file_ids`、`created_at`、`updated_at`。

- `job_id`：关联通用 job ID
- `jobrunr_job_id`：JobRunr 后台任务 ID
- `snapshot_id`：关联快照 ID
- `requested_version`：用户请求版本
- `resolved_version`：解析后的精确版本
- `sync_mode`：同步模式 code
- `include_rustup`：是否同步 rustup update-root 资源
- `status`：任务状态 code
- `phase`：任务阶段 code
- `proxy_selection_mode`：代理选择模式 code
- `host_triples_json`：host triple 过滤条件 JSON
- `target_triples_json`：target triple 过滤条件 JSON
- `components_json`：组件过滤条件 JSON
- `total_files`：文件总数
- `finished_files`：已完成文件数
- `failed_files`：失败文件数
- `skipped_files`：跳过文件数
- `total_bytes`：总字节数
- `downloaded_bytes`：已下载字节数
- `pause_requested`：是否请求暂停
- `stop_requested`：是否请求停止
- `error_message`：错误摘要
- `preserve_selected`：规划时是否保留快照既有 `selected = true` 包文件（补齐缓存任务使用）
- `scope_file_ids`：任务限定规划的 `rustup_package_file.id` 列表 JSON（补齐缓存任务使用）
- `skip_file_ids`：任务规划时视为已命中缓存而跳过的包文件 ID 列表 JSON

索引（2）：`idx_rustup_sync_task_status_created`（INDEX ``status,created_at``）、`idx_rustup_sync_task_snapshot`（INDEX ``snapshot_id``）。

## rustup_sync_task_file

rustup 文件级同步任务表。

列（22）：`id`、`task_id`、`snapshot_id`、`rustup_package_file_id`、`run_token`、`status`、`upstream_url`、`cache_path`、`temp_path`、`expected_sha256`、`expected_size_bytes`、`downloaded_bytes`、`etag`、`last_modified`、`accept_ranges`、`retry_count`、`last_proxy_repository_id`、`last_error`、`locked_by`、`lock_until`、`created_at`、`updated_at`。

- `task_id`：任务 ID
- `snapshot_id`：快照 ID
- `rustup_package_file_id`：rustup 包文件 ID
- `run_token`：运行令牌
- `status`：文件任务状态 code
- `upstream_url`：上游 URL
- `cache_path`：本地缓存路径
- `temp_path`：断点临时文件路径
- `expected_sha256`：期望 SHA-256
- `expected_size_bytes`：期望大小
- `downloaded_bytes`：已下载字节数
- `etag`：上游 ETag
- `last_modified`：上游 Last-Modified
- `accept_ranges`：是否支持 Range
- `retry_count`：重试次数
- `last_proxy_repository_id`：最后代理仓库 ID
- `last_error`：最后错误
- `locked_by`：锁持有者
- `lock_until`：锁过期时间

索引（3）：`uk_rustup_sync_task_file_package`（UNIQUE ``task_id,rustup_package_file_id``）、`idx_rustup_sync_task_file_status`（INDEX ``task_id,status``）、`idx_rustup_sync_task_file_cache`（INDEX ``cache_path``）。

## rustup_sync_task_proxy

rustup 同步任务代理快照表。

列（19）：`id`、`task_id`、`proxy_repository_id`、`proxy_code`、`priority`、`rustup_dist_url`、`connect_timeout_ms`、`read_timeout_ms`、`response_timeout_ms`、`download_idle_timeout_ms`、`download_total_timeout_ms`、`retry_count`、`retry_backoff_ms`、`max_redirects`、`max_concurrent_downloads`、`http_proxy_url`、`tls_verify`、`user_agent`、`created_at`。

- `task_id`：任务 ID
- `proxy_repository_id`：代理仓库 ID
- `proxy_code`：代理编码
- `priority`：优先级
- `rustup_dist_url`：rustup dist 上游根地址
- `connect_timeout_ms`：连接超时毫秒
- `read_timeout_ms`：读取超时毫秒
- `response_timeout_ms`：响应超时毫秒
- `download_idle_timeout_ms`：下载空闲超时毫秒
- `download_total_timeout_ms`：下载总超时毫秒
- `retry_count`：重试次数
- `retry_backoff_ms`：重试退避毫秒
- `max_redirects`：最大重定向次数
- `max_concurrent_downloads`：最大并发下载数
- `http_proxy_url`：HTTP 代理地址
- `tls_verify`：是否校验证书
- `user_agent`：自定义 User-Agent

索引（1）：`idx_rustup_sync_task_proxy_task`（INDEX ``task_id,priority``）。

## rustup_target_matrix

rustup host target 矩阵表。

列（9）：`id`、`snapshot_id`、`host_triple`、`target_triple`、`component_name`、`component_kind`、`available`、`created_at`、`updated_at`。

- `snapshot_id`：所属快照 ID
- `host_triple`：host triple
- `target_triple`：target triple
- `component_name`：组件名称
- `component_kind`：组件分类
- `available`：是否可用

索引（5）：`uk_rustup_target_matrix_snapshot_host_target_component`（UNIQUE ``snapshot_id,host_triple,target_triple,component_name``）、`idx_rustup_target_matrix_snapshot`（INDEX ``snapshot_id``）、`idx_rustup_target_matrix_snapshot_host`（INDEX ``snapshot_id,host_triple``）、`idx_rustup_target_matrix_snapshot_target`（INDEX ``snapshot_id,target_triple``）、`idx_rustup_target_matrix_snapshot_component`（INDEX ``snapshot_id,component_name``）。

## sha256_mtime_cache

SHA-256 mtime 缓存表。

列（6）：`id`、`file_path`、`mtime`、`size_bytes`、`sha256`、`last_accessed_at`。

- `file_path`：文件相对路径
- `mtime`：文件最后修改时间毫秒
- `size_bytes`：文件字节数
- `sha256`：文件 SHA-256
- `last_accessed_at`：最后访问时间毫秒

索引（1）：`uk_sha256_cache_path`（UNIQUE ``file_path``）。

## webhook_endpoint

Webhook 订阅端点表。

列（9）：`id`、`name`、`url`、`secret`、`events_json`、`enabled`、`description`、`created_at`、`updated_at`。

- `name`：订阅名称
- `url`：回调地址，必须为 http/https 绝对地址
- `secret`：HMAC-SHA256 签名密钥，长度 16–256
- `events_json`：订阅的事件类型 code 数组（JSON）
- `description`：备注

索引（2）：`uk_webhook_endpoint_url`（UNIQUE ``url``）、`idx_webhook_endpoint_enabled`（INDEX ``enabled``）。

## webhook_delivery

Webhook 投递记录表。

列（13）：`id`、`endpoint_id`、`event_type`、`event_key`、`payload_json`、`status`、`attempts`、`last_error`、`response_status`、`next_retry_at`、`created_at`、`updated_at`、`lease_expires_at`。

- `endpoint_id`：订阅 ID
- `event_type`：事件类型 code
- `event_key`：事件业务键，如 `hosted:demo:1.0.0`
- `payload_json`：投递体（JSON），上限 65536 字节
- `status`：投递状态 code
- `attempts`：已尝试次数，含首次
- `last_error`：最近一次失败原因
- `response_status`：最近一次上游 HTTP 状态码
- `next_retry_at`：下次可投递时间，`<= now` 才被循环取出
- `lease_expires_at`：投递租约到期时间；worker 以 `status = DELIVERING` + `lease_expires_at` 原子抢占记录，租约为空或已过期时其他 worker 可重新抢占，投递结束后清空

索引（3）：`idx_webhook_delivery_endpoint`（INDEX ``endpoint_id,id``）、`idx_webhook_delivery_pending`（INDEX ``status,next_retry_at``）、`idx_webhook_delivery_lease`（INDEX ``status,lease_expires_at``）。

## Rust 侧落地

- 迁移共十二份：`20260101000000_init_schema.sql`（19 张表 + 60 条索引）、`20261203000000_crate_metadata.sql`
  （crate_version 扩展 11 列 + 1 条索引）、`20261204000000_webhook.sql`（webhook_endpoint / webhook_delivery
  两张表 + 4 条索引）、`20261205000000_admin_rbac.sql`（admin_role / admin_user 两张表 + 3 条索引）、
  `20261206000000_crate_published_at.sql`（crate_version 增加 `published_at` 列 + 1 条索引）、
  `20261207000000_job_lease.sql`（job 增加 `attempts` / `lease_expires_at` 两列 + 1 条索引）、
  `20261209000000_webhook_delivery_lease.sql`（webhook_delivery 增加 `lease_expires_at` 列 + 1 条索引）、
  `20261217000000_rustup_channel_scope.sql`（rustup_package_file 增加 `selected`，rustup_channel_pointer 增加 `scope_kind` / `scope_file_count`）与
  `20261217010000_job_lease_owner.sql`（job 增加 `lease_owner` 列）、
  `20261217020000_admin_user_credential_version.sql`（admin_user 增加 `credential_version` 列）、
  `20261220000000_rustup_snapshot_scope.sql`（新增 rustup_snapshot_scope 表并回填现有快照范围）、
  `20261220000100_rustup_sync_task_plan_meta.sql`（rustup_sync_task 增加 preserve_selected / scope_file_ids / skip_file_ids 列），
  PostgreSQL 版本在 `migrations/`，SQLite 版本在 `migrations/sqlite/`，两侧版本号必须一致
  （`verify_versions_align` 校验）；初始结构全部 `IF NOT EXISTS`，可重复执行。
- 实体：`crates/cratestack-infra/src/entity/`，每个表一个文件，由 `DeriveEntityModel` 生成 `Entity` / `Column` / `ActiveModel`。
- 迁移执行：`cratestack_infra::run_migrations(&db)` 读取迁移目录下全部 `.sql`（按 `db.get_database_backend()` 选择
  `migrations/` 或 `migrations/sqlite/`），按文件名前缀版本号排序，已应用版本记录在
  `cratestack_schema_migrations(version, file_name, applied_at)`，每个文件在独立事务内执行。
- 保留字列：`job.type` 在 Rust 中映射为 `job_type` 字段 + `#[sea_orm(column_name = "type")]`。
- 一致性校验：`crates/cratestack-infra/tests/entity_columns.rs` 断言 24 张表的列数与本文档一致；
  `crates/cratestack-infra/tests/sqlite_migrations.rs` 在临时 SQLite 文件上执行迁移并核对表与幂等性；
  `crates/cratestack-infra/examples/schema_verify.rs`（`cargo run -p cratestack-infra --features testing --example schema_verify`）在独立 PostgreSQL schema 中执行**全部十二份迁移**并核对
  24 张表的列数、71 条业务二级索引（不含主键索引）与表数量（仅 PG），退出码非 0 表示与本文档不一致。
- 时间列在实体中为 `DateTimeWithTimeZone`，`sha256_mtime_cache.mtime` / `last_accessed_at` 为毫秒时间戳 `i64`。
