# API 实现约定

## 本文档回答什么

各业务域的接口实现约定：字段约束、状态机、默认值、错误码，以及 OpenAPI 文档与 Swagger UI 的维护方式。

**端点清单不在这里维护**。路径、方法与参数的唯一事实来源是各路由 handler 上的
`#[utoipa::path]` 声明与路由模块 `routes()` 中的 `utoipa_axum::routes!` 注册，
`GET /api/openapi.json` 是它的投影，Swagger UI 与 Web 管理端
「系统 → 接口文档」页是它的可视化。路径参数名同样以代码为准（本站路由是 `{crate_version}`，
Cargo 客户端看到的 `{version}` 只是协议侧占位名）。

统一响应模型见 [http.md](http.md)，错误码见 [errors.md](errors.md)。

## AdminRoleController

基址：`/api/admin/roles`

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

登录名 3–64 字符（小写字母、数字、下划线、中划线，入库前统一小写），口令 8–128 字符，
口令以 Argon2id PHC 串存储，响应中永不出现。系统始终保留至少一个启用的超级用户账号，
停用或删除最后一个会返回 `400 `40008``（「系统必须保留至少一个启用的超级用户」）。

## AdminSessionController

基址：`/api/admin/session`

## ArtifactController

基址：`/api/artifacts`

## CargoExportTaskController

基址：`/api/cargo-repositories/export-tasks`

## CargoRegistryController

基址：`/api/cargo/{registryCode}`

### crate 检索与索引实现约定

实现位置：`crates/cratestack-cargo/src/search.rs`（检索）、`crates/cratestack-cargo/src/service.rs`（稀疏索引快照与缓存）、
`crates/cratestack-cargo/src/line.rs`（索引行生成）、`crates/cratestack-api/src/routes/cargo.rs`（协议路由）。

- **检索口径**：`GET /api/cargo/{registryCode}/api/v1/crates?q=` 在 `[cargo.merge].proxy_index_enabled = true`（默认）时
  按「本地 + 代理缓存」合并口径检索，与 sparse index 输出保持一致；该开关为 `false` 时只查本地行（`source != 4`）。
  代理检索 `GET /api/cargo/{registryCode}/proxy-api/api/v1/crates?q=` 始终只查代理缓存行（`source = 4`），不受开关影响。
- **匹配范围**：`crate_name`、`description`、`keywords_json` 三列，均为大小写不敏感的包含匹配（SQL 侧统一 `LOWER()`）。
  管理端版本列表 `GET /api/cargo/{registryCode}/versions?keyword=` 匹配 `crate_name`、`crate_version`、`sha256` 三列。
- **通配符转义**：关键字里的 `%`、`_` 与转义字符 `!` 一律按字面量匹配（`LIKE ... ESCAPE '!'`），
  因此 `?q=%` 只匹配名称里真的含百分号的 crate，不再返回全量。列表与 `meta.total` 使用同一套转义规则。
- **分页**：`per_page` 缺省 10、上下限归一化到 `1..=100`；`page`/`size` 仅管理端版本列表使用。
- **错误体**：查询串无法反序列化（如 `?per_page=abc`）返回 `400` + Cargo 原生错误体
  `{"errors":[{"detail":"查询参数无法解析"}]}`，不向客户端回传反序列化细节（仅记录服务端日志），不再由框架渲染 `text/plain`；管理端版本列表返回统一响应体 + `40008`。
- **索引行 `pubtime`**：来自 `crate_version.published_at`。本地发布写入发布时刻，代理缓存写入落库时刻，
  重建索引与离线包导入缺失该值时为 `NULL` 且不输出 `pubtime` 字段。
  输出格式固定为 UTC 的 `%Y-%m-%dT%H:%M:%SZ`（例如 `2026-01-02T03:04:05Z`）：cargo 用 `strptime` 解析该字段，
  RFC 3339 的 `+00:00` 偏移会让它整行解析失败并把该版本判为无效（表现为 `cargo info` 找不到 crate）。
- **下载缓存语义**：本地制品与代理缓存制品都返回 `Cache-Control: public, max-age=31536000, immutable`，
  同一版本同一 SHA-256 属不可变内容，两类来源不再有差异。
- **下载计数**：托管 crate 下载在返回文件描述前同步执行
  `crate_version.downloads = downloads + 1` 与 `last_downloaded_at` 更新；数据库更新失败时返回服务端错误，
  不返回成功下载响应，避免 fire-and-forget 任务在进程退出时丢失计数。
- **索引重建与版本来源**：`POST /api/cargo/{registryCode}/indexes/rebuild` 校验已有 `crate_version` 时直接沿用该记录的 `source` 值，不再从制品来源二次映射，因此 `CARGO_PUBLISH(1)`、`WEB_UPLOAD(2)`、`CLI_UPLOAD(3)`、`PROXY_CACHE(4)` 等来源在重建后保持不变；文件缺失或元数据不匹配的版本按既有规则修剪。重建先把扫描结果按唯一键分批 upsert 制品与版本（每批 200 行），版本只更新磁盘派生字段，保留发布者、下载计数、最近下载时间、上游 `publishedAt` 与 `yanked` 等使用侧状态。

## CargoRepositoryBundleController

基址：`/api/cargo-repositories`

### Cargo 离线包 v2 格式

`format = "cratestack-cargo-repository-v2"`，zip 内 `manifest.json` + `checksums.sha256` + `{crate}/{version}/{file}.crate`。
`manifest.json` 为 `{format, repositoryCode, createdAt, crates[]}`，每个条目是
`{path, name, version, fileName, sizeBytes, sha256, yanked, publishedAt}`：

- `yanked`（`bool`，可选，缺省 `false`）：导出时取 `crate_version.yanked`，导入时写回同名列；
  从散装 `.crate` 文件打包（`/bundles/pack`、`/bundles/pack-tasks`）时输入不含该状态，固定写 `false`。
- `publishedAt`（RFC 3339，可选）：导出时取 `crate_version.published_at`，导入时写回，作为索引行 `pubtime` 的来源；
  缺失表示未知，导入后该版本不输出 `pubtime`。

多 registry 集合包导出时额外产出的 `cratestack-cargo-repository-set-v1` 清单由 `POST /import-set` 消费（见下）。

### 散装 crate 批量导入与打包任务化

`POST /api/cargo-repositories/{registryCode}/import-crates` 与
`POST /api/cargo-repositories/{registryCode}/bundles/pack-tasks` 都把 `files` 字段（可重复）直接流式落到
存储根下的 `imports/` 目录，再创建任务并立即返回 `JobView`，请求不再承担解析与入库耗时：

- 导入任务类型 `CARGO_CRATE_IMPORT = 10`，标题 `Cargo 散装 crate 导入 {registryCode}`；
  `requestJson` 为 `{registryCode, files: [{name, path}]}`，其中 `path` 是相对存储根的暂存路径。
- 打包任务类型 `CARGO_BUNDLE_PACK = 11`，标题 `Cargo 仓库包打包 {registryCode}`；registry 由路径参数
  `{registryCode}` 指定，不做默认回落。
- 暂存文件落在 `imports/` 的直接子文件层级，因此由 `import_staging` 保留策略按 `ttl_ms` 兜底回收；
  任务启动后无论成功失败都会删除自己持有的暂存文件。
- 导入任务的 `resultJson` 是 `ArtifactImportResponse`（与同步导入一致）；打包任务的 `resultJson` 是
  `CargoBundlePackTaskResult`，包含 `relativePath`、`fileName`、`sizeBytes`、`crateCount`、
  `skippedCount`、`skippedFiles`，产物通过 `GET /api/cargo-repositories/bundles/pack-tasks/{jobId}/download` 下载。
- 重复与冲突语义：同一 registry 下 crate 名称与版本相同且 SHA-256 一致记为 `skipped`（不新增制品与版本，删除暂存副本）；版本相同但 SHA-256 不同记为 `conflicts`（保留本地已有版本，并在 `skippedEntries` 追加 `reason = SKIP_CONTENT_CONFLICT` 的条目）。准备阶段的文件名不符、元数据不可读等跳过也计入 `skipped`。并发写入触发唯一键冲突时按数据库现状重新归类并重试，最多 3 轮；失败批次只清理本轮未入库的文件，已提交批次不回滚也不删除文件。
- 严格导入（`cargo.import.allow_partial = false`）在解包、读取条目或校验阶段遇到任何错误都会终止整个请求，不再产生 `skippedEntries`；失败前已经解包到 `imports/` 的未入库文件会全部清理，不会残留。非严格模式跳过条目的 `reason` 区分摘要不一致（`checksums.sha256 与 manifest 记录的 SHA-256 不一致或缺失`）与读取/解压失败（`读取 crate 条目失败，SHA-256 校验未完成`）。
- 多卷 Cargo 离线包导入会合并各卷清单：同一相对路径重复出现或同一文件在校验和中重复声明时返回 `400` + `40003`，并清理本次已解包但未入库的文件；任意一卷读取、校验或解包失败同样先清理本轮新文件再返回原始错误码。
- Web 导入页的散装 crate 支持选择单个目录：浏览器递归给出目录下全部文件，前端过滤出 `.crate` 并按 `webkitRelativePath` 排序后提交；其余文件被忽略并在页面提示。冲突数与跳过明细由导入任务结果 `ArtifactImportResponse` 返回。
- 任务查询与下载只接受对应任务类型，类型不符返回 `400 CARGO_CRATE_IMPORT_TASK_TYPE_INVALID` /
  `400 CARGO_BUNDLE_PACK_TASK_TYPE_INVALID`；任务不存在返回 `404`；任务未成功返回 `409`。
- 同步端点 `POST /api/cargo-repositories/{registryCode}/bundles/pack` 返回二进制流并用
  `x-pack-skipped-count` / `x-pack-skipped-files` 响应头报告跳过明细。

### 多 registry 集合包导入

多 registry 异步导出任务在导出两个以上仓库时，会在产物首位额外生成一份集合清单
（`format = cratestack-cargo-repository-set-v1`、`version = 1`，文件名为
`cratestack-cargo-repositories-{timestamp}-{uuid}-manifest.json`）。
`POST /api/cargo-repositories/import-set` 是该清单的消费入口：

- multipart 字段 `manifest` 上传集合清单，`bundles` 可重复上传各 registry 的离线包 zip。
- 清单校验：`format` 必须等于 `cratestack-cargo-repository-set-v1`、`version` 必须等于 `1`、
  `repositories` 数量在 `1..=50`、每个条目的 `registryCode` 合法、`fileName` 非空、
  `sizeBytes > 0`、`sha256` 为 64 位十六进制。
- 配对：优先用上传时的原始文件名匹配清单条目的 `fileName`（大小写不敏感），匹配不到时按清单顺序
  取下一个未占用的 zip；上传数量与清单条数不一致返回 `400`，
  单个 zip 的字节数或 SHA-256 与清单不符返回 `400` + `40003`。
- 导入：每个 zip 复用单包导入流程（同样的清单/校验和/元数据校验与完整性报告），
  目标 registry 取集合清单条目的 `registryCode`。
- 响应 `data` 为 `CargoRepositoryImportSetResponse`：`repositories` 逐 registry 给出
  `{registryCode, fileName, imported, skipped, conflicts, skippedEntries}`，并附全量合计的
  `imported`、`skipped`、`conflicts`。

## CargoUserController

基址：`/api/admin/cargo-users`

## ChunkUploadController

基址：`/api/chunk-uploads`

### 分片上传实现约定

`POST /api/chunk-uploads/{uploadId}/complete` 校验分片齐全后创建 `JobType = 3`（`IMPORT`）后台任务并返回 `JobView`；任务进度按导入批次推进，不再停在固定 20%：

- `status = 2`（执行中）时 `progress` 取值区间：合并分片完成 20%，Cargo 离线包按 `cargo.import.batch_size` 分批入库期间线性推进到 95%，任务成功后置 100%。
- `progress` 采用阈值节流（每 3% 写一次库），大包导入不会产生密集 UPDATE。
- `resultJson` 为 `CompleteChunkUploadResponse`，其 `repositoryImportResult` 承载导入明细。
- 会话磁盘清单 `manifest.json` 显式包含 `format = "cratestack-chunk-upload-session-v1"` 与 `version = 1`，读取时校验不通过返回 `400` + `40003`。

## DashboardController

基址：`/api/dashboard`

### 统计口径

- `cargoArtifacts` / `cargoRegistryVersions` / `rustupArtifacts` / `repositories` 是 `COUNT(*)` 计数，每次请求实时统计。
- `storageBytes` 是**登记字节**去重后的总和，不是磁盘实际占用：对 `artifact`、`crate_version`、`rustup_package_file`、`proxy_cache_entry` 四张表做 `UNION ALL`，按 `storage_path` 取 `MAX(size_bytes)` 后求和。这条 SQL 是全表扫描，因此按 `[storage].usage_cache_ttl_ms`（默认 `60000`，`0` 表示禁用）缓存；缓存命中时响应里没有额外标志，只保证数值在有效期内不变。磁盘真实占用见 `GET /api/system/storage`。

## HealthController

基址：`/`

## JobController

基址：`/api/jobs`

## LocalScanController

基址：`/api/local-scans`

### 收件箱导入实现约定

- 待处理文件由 `local_scan.import_inbox_root` 下的四个子目录驱动，按 `cargo-crates` → `cargo-bundles` → `rustup-files` → `rustup-snapshots` 顺序串行扫描；`local_scan.max_files_per_run` 按**扫描单元**计数而不是按文件计数。
- `rustup-snapshots/` 里的多卷离线包按「清单 + 同前缀分卷」归为一个单元：`{prefix}-manifest.json` 与 `{prefix}-volume-{i}.tar` 必须位于同一目录且前缀一致，导出侧生成的命名天然满足该条件。
- 单元内缺少清单的分卷不导入，记为跳过（明细文案「多卷离线包缺少清单，等待同批清单」）并留在原目录，等清单落盘后的下一轮扫描一起处理，因此分卷不会被单独消费。
- 单元内任一文件仍在 `local_scan.stable_quiet_period_ms` 静默期内时整单元跳过（文案「文件仍在变化，等待下次扫描」）。
- 导入成功后整单元归档到 `processed/{yyyyMMdd}/`（清单与全部分卷一起移动）；导入失败时整单元归档到 `failed/{yyyyMMdd}/`。归档失败记为失败项，不中断其余单元。
- 一个扫描单元的 `imported > 0` 且 `skipped > 0` 时（例如离线包部分文件新增、部分文件已存在被复用），`items` 会为该单元各记一条导入项与跳过项，因此 `items` 条数可能大于 `scannedFiles`；`scannedFiles` 始终按扫描单元计数。
- 单卷 `*.tar` 仍按单文件处理；`-manifest.json` 无论同目录是否已有分卷都会被识别为待处理文件。
- 收件箱 `cargo-crates/` 中的单个 `.crate` 复用散装 crate 导入流程且保留源文件：同版本同内容记为跳过；同版本不同内容记入 `LocalScanResponse.conflicts`（不计入 `skipped`，保留本地已有版本，`items` 追加状态为 `Skipped` 的原因条目）；文件名与 `{name}-{version}` 不一致或元数据不可读记为跳过。导入、跳过与冲突的单元完成后都归档到 `processed/{yyyyMMdd}/`，不会在 `imports/` 留下孤儿文件。
- `LocalScanResponse` 保留 `imported`、`skipped`、`conflicts`、`failed` 与 `items` 等字段；`conflicts` 单列同版本不同内容的条目数，`scannedFiles` 仍按扫描单元计数。

### 元数据重建与存储对账语义

- `POST /api/local-scans/rebuild-metadata`（`scanType = 2`）：按数据库已有的 `artifact` 记录逐条核对本地文件，修复 `storage_path`、`file_name`、`size_bytes`、`sha256`，并同步刷新对应的 `crate_version` 与 rustup 包文件元数据；**不会发现仅存在于磁盘的纯新增 crate，也不会从 rustup manifest 创建或补齐快照**。完成后按受影响仓库刷新 sparse index。
- `POST /api/local-scans/storage-reconcile`（`scanType = 3`）：遍历 `{storage.root}/cargo/`、`{storage.root}/rustup/dist-cache/` 与 `{storage.root}/rustup/uploads/`，补登记磁盘上新增的文件与 Cargo 版本、按 manifest 重建/补齐 rustup 快照，并刷新已有制品与版本元数据；需要回收数据库中的缺失记录时，只有对应类型的存储子根（Cargo 制品看 `cargo/`，rustup 文件看 `rustup/`）至少存在一个可索引文件才会删除，避免存储根配错导致批量误删。删除 Cargo 制品时仅移除同仓库、同存储路径的 `crate_version`。
- rustup 本地扫描恢复的元数据快照（`syncMode = 1`）：快照身份按 manifest 相对路径判定——精确版本 manifest 的 `requested_version` 为版本号、`channel` 为版本号，滚动 channel manifest 的 `requested_version` 为 `stable`/`beta`/`nightly`、`channel` 为对应 channel，日期化 manifest（`YYYY-MM-DD/channel-rust-<channel>.toml`）的 `requested_version` 与 `version_key` 为 `stable-YYYY-MM-DD` 形式的日期身份、`channel` 仍为 `stable`；精确版本 manifest（`channel-rust-<version>.toml`）继续走 `version_manifest`，不依赖 channel 指针。`refresh_rustup_snapshot_counters` 会把已发现的本地包文件（`status = 3` DOWNLOADED）同步为 `selected = true`，其余可用包文件为 `selected = false`，并按选中范围统计计数与状态，因此只缓存部分包文件的快照也会得到 `status = 3`（SUCCESS），可以出现在通道指针页的提升候选里；元数据重建按 `upstream_url` 匹配包文件并同步平台/组件元数据，同文件名不同 URL 的行都会保留，本地文件缺失时只有 `selected = true` 的行写入错误提示「本地文件缺失，等待重新下载」，未选中行保持 `error_message = NULL`；快照文件汇总的 `missingFiles` 只统计 `selected = true` 的缺失行。自动恢复 `stable`/`beta`/`nightly` 滚动通道指针时，若快照仅部分可用文件被选中，则按 `scopeKind = 1`（SELECTED）生成派生 manifest 提升，完整缓存仍按 `scopeKind = 0` 提升。精确版本 manifest（`channel-rust-<version>.toml`）继续走 `version_manifest`，不依赖 channel 指针。
- 两者都支持 `dryRun`：预检不写库、不删记录，明细消息以「预检:」开头；正式执行时按受影响仓库（从 `cargo/` 路径推断的 registry 与数据库中已有 `crate_version.registry_code` 的并集）刷新 sparse index，不限于默认 `hosted`。
- 两者与 `scan_import_inbox` 共用全局 `local_scan_lease` 租约（`lock_name = global`），同一时间只允许一个本地扫描动作；已有租约未释放时同步端点返回 `409` + 错误码 `40901`，异步任务在队列中等待或按队列策略失败。租约在正常完成、取消与请求异常退出时都会释放。
- 同步端点与异步任务完成（或失败）后都会失效本地扫描相关检索缓存与 Cargo sparse index 缓存，保证返回结果与后续查询一致。

### 异步任务与任务历史

- 长耗时扫描使用 `POST /api/local-scans/tasks`，请求体 `scanType`（1 收件箱、2 重建元数据、3 存储对账）、`rootPath`、`dryRun`；查询进度用 `GET /api/local-scans/tasks/{job_id}`，取消用 `POST /api/local-scans/tasks/{job_id}/cancel`。
- 任务历史通过任务中心按类型查询：`GET /api/jobs?type=5`（收件箱）、`type=6`（重建元数据）、`type=7`（存储对账），返回分页 `JobView`，按 `created_at DESC, id DESC` 排序；本地扫描页面的任务列表即合并这三类任务按 `id` 倒序展示并轮询进行中的任务。
- 同步端点默认受 `local_scan.sync_request_timeout_ms`（默认 `1800000`，0 为不限制）约束，超过时返回 `408` + `40801`；超过该时长预期的扫描应改用异步任务。

## ProxyRepositoryController

基址：`/api/proxy-repositories`

### 代理仓库域实现约定

- 列表端点统一为 `GET /api/proxy-repositories`，分页参数 `page`（默认 1）、`size`（默认 20，上限 100）。
- 排序：代理仓库按 `id ASC`；绑定按 `priority ASC, id ASC`。
- 协议字段为 `protocolTypes`（整数数组，1 Cargo、2 rustup）：同一条代理可以同时服务两种协议，落库为逗号分隔字符串，至少一项且不允许重复，空列表、未知 code 或重复项返回 `40008`。
- 预设来源：`proxy.presets.external_path`（默认 `config/proxy-upstream-presets.toml`）指向的外部 TOML 文件存在时，**整体替换**内置预设；文件不存在时回退 `crates/cratestack-platform/src/proxy/preset.rs` 的 13 条内置预设，数组顺序即默认优先级：`rsproxy`、`ustc`、`tuna`、`aliyun`、`sjtu`、`nju`、`cernet`、`bfsu`、`tencent`、`huawei`、`zju`、`rustup-official`、`crates-io`（国内低延迟镜像在前，官方源兜底）。
- 内置预设的可用性按本文「探测路径」逐条实测（sparse index 取 4 个 crate、crate 下载取同 4 个 crate 并与官方 `cksum` 比对 SHA-256、dist 与 update 取清单文件）：13 条中 `huawei` 的 crate 制品覆盖不全（部分版本返回 404）、`zju` 响应较慢且大文件偶发断流、`cernet` 的 crate 下载会重定向到成员镜像、`aliyun` 的 rustup dist 镜像更新滞后，这几条的限制都写在各自的 `warnings` 里。`cqu`（`mirrors.cqu.edu.cn`）实测不可达，因此未收录。
- 预设列表 `GET /api/proxy-repositories/presets` 返回 `id`、`name`、`baseUrl`、`protocolTypes` 与 `warnings`；`warnings` 为该预设的已知限制（与发现接口返回的 `warnings` 同源），管理端在选择预设时直接展示，避免用户把受限镜像当作完全可用。
- 外部预设文件在启动期一次性加载并校验：`[[presets]]` 数组，每条必须提供 `id`、`name`、`hosts` 与四个端点（`cargo_index_url`、`cargo_crates_url`、`rustup_dist_url`、`rustup_update_url`）；`id` 重复、四个端点任一为空、列表为空都会导致启动失败并返回 `50002`。文件格式为 TOML（不使用 YAML）。
- 预设列表与上游发现均只依赖预设注册表与 HTTP 客户端，不需要数据库连接。
- 上游发现：`POST /api/proxy-repositories/discover` 命中预设时返回 `source = 1`（PRESET）、`confidence = 1`（HIGH）；否则读取上游 `config.json`，成功返回 `source = 2`（CARGO_CONFIG）/`confidence = 2`（MEDIUM），失败回退通用路径返回 `source = 3`（CONVENTION）/`confidence = 3`（LOW）。
- 网络默认值：`connectTimeoutMs = 10000`、`readTimeoutMs = 30000`、`responseTimeoutMs = 30000`、`downloadIdleTimeoutMs = 60000`、`downloadTotalTimeoutMs = 0`（0 表示不限制单文件总时长，只受读取空闲超时兜底）、`retryCount = 1`、`retryBackoffMs = 500`、`maxRedirects = 10`、`maxConcurrentDownloads = 64`、`tlsVerify = true`、`userAgent = "cratestack/<版本>"`。`userAgent` 留空时自动填充默认值：`aliyun`、`cernet` 等镜像对缺少 User-Agent 的请求直接返回 403，而 HTTP 客户端默认不发送该头，因此代理抓取、rustup 下载与连通性探测三处客户端都会带上它。`retryCount` 是「同一个代理失败后再试几次」，因此每个代理最多尝试 `retryCount + 1 = 2` 次；跨代理的轮询由端点遍历负责，与 `retryCount` 无关。公开代理抓取（Cargo sparse index、crate 代理下载、rustup dist/update）与 rustup 同步任务共用同一策略：按轮次遍历端点，同一轮内每个端点只尝试一次，任何失败立即切换到下一个端点，不在坏源上连续等待；一轮内所有可用端点都失败后才进入下一轮，最多执行 `max(retryCount + 1)` 轮（`retryCount` 默认 `1`，即每个端点最多尝试 2 次），轮间按剩余端点最短 `retryBackoffMs` 等待。遇到 `ArtifactFileNotFound`（上游 404）记录负缓存并只在本次请求的后续轮次跳过该端点；全部端点失败后返回最后一个错误。端点切换顺序按 `[proxy.health]` 的运行时健康状态重排：连续失败达到 `failure_threshold` 的端点在 `cooldown_ms` 冷却期内被跳过（Open），冷却到期只放行一次探测请求（HalfOpen），成功恢复 Closed、失败把冷却翻倍（上限 8 倍）；健康状态不可用时退回 `priority ASC, id ASC`；404、「代理上游未配置」与本地上游地址/路径校验失败不计入连续失败，只有真正的上游错误才触发熔断。404 结果还会写入进程内负缓存（`[proxy.health].not_found_ttl_ms`，默认 `300000` 毫秒，0 表示禁用）：缓存键为「端点 + 上游请求路径」，成功响应会清除对应项；命中的端点跳过回源，全部端点都命中时返回 `40402`（`ArtifactFileNotFound`），过期后重新回源。流式下载按 `[proxy.health].slow_source_min_bytes_per_second`（默认 `32768`）、`slow_source_window_ms`（默认 `30000`）与 `slow_source_initial_window_ms`（默认 `10000`，0 或大于统计窗口时按统计窗口）检测慢源：窗口平均吞吐低于下限即中止当前端点并立即切换到下一个代理，错误归为可重试的 `ProxyUpstreamError`（`50203`）。健康排序同时参考 EWMA 延迟与实测吞吐（响应体不小于 64 KiB 时更新吞吐 EWMA），慢源失败额外增加排序惩罚。单文件总超时 `downloadTotalTimeoutMs` 默认仍为 `0`（不限制）：大文件由轮次换源、首窗慢源判定与读取空闲超时共同约束，避免冷启动跨多源下载被中途误杀；需要严格上限时可按端点显式配置。rustup 同步任务的 `rustup_sync_task_proxy` 快照保持创建时顺序用于追溯，下载时按当前健康状况重排本轮尝试顺序。
- 探测路径：Cargo sparse index 用 `config.json`，Cargo crates 用 `cfg-if/cfg-if-1.0.0.crate`（或 `{crate}/{version}/download` 形式），rustup dist 用 `dist/channel-rust-stable.toml`，rustup update 用 `release-stable.toml`。
- 默认代理仓库编码 `rsproxy`（内置预设的第一条，同时服务 Cargo 与 rustup）与默认绑定（`hosted` + `rsproxy`、`rustup` + `rsproxy`）禁止删除，需改为禁用。
- 启动自举：服务启动时（`cratestack_api::ensure_builtin_repositories`）先注入 13 条内置预设代理，再补齐 `hosted`（Cargo）与 `rustup`（rustup）两个默认仓库，最后按协议把全部同协议代理绑成成员：默认代理（`rsproxy`）排 `priority = 0`，其余按内置预设顺序从 1 递增（`ustc`、`tuna`、`aliyun`……`crates-io` 兜底）。全新库首次启动即得到 13 个代理、2 个仓库与 26 条绑定，无需手工配置。

## RepositoryController

基址：`/api/repositories`

### 仓库域请求与响应

九个已实现端点（含仓库级离线包导出与导入）的字段与规则如下，JSON 一律 camelCase。

`CreateRepositoryRequest`：`code, name, kind, description?, enabled`。只创建仓库本体，不写代理成员。

`RepositoryConfigRequest` 在以上字段外增加 `proxyMembers`（数组，每项 `proxyRepositoryId, failoverPolicy?, enabled?`，**不接受 `priority`**）。`POST /api/repositories/configs` 在同一事务内建仓库并写入成员，是管理端「新建仓库」实际使用的端点；`POST /api/repositories` 仅用于不需要成员的场景。

`proxyMembers` 的**数组顺序即优先级**：第 1 个成员落库 `priority = 0`，依次递增。请求体带 `priority` 会按未知字段返回 422（`deny_unknown_fields`），客户端只提交数组顺序；管理端用拖动排序决定顺序。

`failoverPolicy` 去空白转大写，缺省 `FIRST_SUCCESS`，最长 64。

`RepositoryResponse`：`id, code, name, kind, description, enabled, createdAt, updatedAt`。

`RepositoryConfigResponse`：`repository, proxyMembers[], availableProxyRepositories[]`；
`proxyMembers` 按 `priority` 升序、`id` 升序，内嵌 `proxyRepository`；
`availableProxyRepositories` 为 `protocolTypes` 含该仓库 `kind` 对应协议且尚未绑定的代理仓库，按 `id` 升序。

代理仓库响应中 `httpProxyUrl` 必须脱敏：`http://user:pass@host:port` 渲染为 `http://********:********@host:port`。

业务规则：

1. `code` 全局唯一，重复返回 `40901`。
2. 更新时 `kind` 变化返回 `40002`，`code` 变化返回 `40002`。
3. 删除 `hosted` 与 `rustup` 两个默认仓库返回 `40002`。
4. 代理成员 `proxyRepositoryId` 重复返回 `40001`，不存在返回 `40402`，协议与仓库 `kind` 不一致返回 `40003`。
5. 代理成员顺序完全由请求数组决定：`POST /api/repositories/configs` 与 `PUT /api/repositories/{id}/config` 都会先按数组下标重排 `priority`，再整体覆盖该仓库的绑定，因此不存在「优先级重复」这种非法状态。
5. 仓库不存在返回 `40402`，提示语「本地仓库不存在」。
6. 成员替换在单个事务内完成：先按 `repository_id` 全删，再按请求顺序插入。

## RustupCatalogController

基址：`/api/rustup/catalog`

### 候选值目录

同步任务的「目标平台」、「组件范围」（默认最小工具链，按 `componentGroups` 展开成具体 `components` 提交），以及导出页的平台范围（勾选结果直接写入 `versionSelections[].hostTriples`）、组件组、压缩格式、提升 channel，候选项统一由该端点下发，前端不手抄 triple 与分组常量。本端点提供全局候选目录；新建同步任务与快照补拉在「选择模式（`mode = 2`）」下改为调用「版本化平台目录」`GET /api/rustup/versions/{version}/platforms`，以目标版本真实可用的平台与组件为准。前端用 `PlatformPicker`（`el-cascader` + `filterable`）以「系统 → 架构 → ABI」三列联动面板呈现 `platforms`，支持按系统、架构、ABI 或 triple 多关键字检索，勾选结果按面板顺序写回请求字段；版本化目录会在候选项上标注 `hostAvailable` / `targetAvailable` 角色，同一平台只需选择一次：具备主机角色的 triple 同时写入 `hostTriples` 与 `targetTriples`，仅具备目标角色的交叉平台只写入 `targetTriples`。

- `hosts`、`targets`、`components`：`rustup_target_matrix` 全表（不限快照）在 `available = true` 下的去重取值，`trim` 后去空、剔除通配值 `*`，按字典序升序。
- `platformsSource`：`platforms` 的来源标记。`matrix` 表示取自已同步的目标矩阵；`builtin` 表示矩阵为空（全新部署尚未同步任何快照）时回落到内置平台白名单，此时 `targets` 与 `hosts` 为同一份白名单取值（官方 rustup-init 平台 `RUSTUP_INIT_TRIPLES` 与 `PLATFORM_GROUPS` 中具体 triple 的并集，跳过通配符 `*`），保证新建同步任务时平台选择器不为空。前端据此提示「候选来自内置白名单」。
- `platforms`：`targets` 的三维拆解，与 `targets` 一一对应且顺序一致。每项为 `{triple, arch, system, systemLabel, environment, environmentLabel, rustupInit}`：`arch` 取 triple 第一段；`system` 取**从右向左第一个已知系统段**（例如 `aarch64-linux-android` 的 system 为 `android`，`x86_64-fortanix-unknown-sgx` 为 `sgx`），未命中回退 `unknown`；`environment` 为系统段之后的部分，为空时取 `default`。`rustupInit` 表示该平台在 `static.rust-lang.org/rustup/dist/{triple}/` 下是否存在 `rustup-init`（Windows 为 `rustup-init.exe`），是 update-root 预缓存查看平台集合的依据（见下文「update-root 预缓存」）；无论 `hostTriples` 是否为空，不具备官方 `rustup-init` 的平台都会在 update-root 预缓存时被过滤。
- `packages`：`rustup_package_file.package_name` 在 `available = true` 下的去重取值，同样排序去重。
- `platformGroups`、`componentGroups`：来自 `crates/cratestack-rustup/src/bundle/groups.rs` 的 `PLATFORM_GROUPS` 与 `COMPONENT_GROUPS`，每项为 `{name, label, values}`。它们是**前端快捷勾选分组**，仅用于把一组取值一次性填进 `hostTriples` 或 `components`；服务端不接受分组名作为过滤条件。`full` 组件组的 `values` 为空数组，表示不限组件。
- `channels`：`["stable", "beta", "nightly"]`（`ROLLING_CHANNELS`）。
- `archiveFormats`：`["xz", "gz", "zst"]`（`ARCHIVE_FORMATS`）。

访问级别为只读（`VIEWER`），匿名不可访问。`components` 与 `packages` 在目录为空时返回空数组而非 404；`platforms` 仅在矩阵为空时回落到内置白名单（`platformsSource = builtin`），已有快照但矩阵无可用行时同样回落。

错误码：

- `50001`（500）：数据库不可用或查询失败

### 版本化平台目录

`GET /api/rustup/versions/{version}/platforms`（`operationId = getRustupVersionPlatforms`）按目标版本返回真实可用的主机平台、目标平台与组件。`version` 接受滚动 channel、日期化 channel 或精确版本，归一化规则统一由 `crates/cratestack-rustup/src/version.rs` 的 `normalize_version` 实现；访问级别为只读（`VIEWER`）。

响应 `RustupVersionPlatformsView`：

- `version`：归一化后的请求版本或 channel；`resolvedVersion`：解析出的精确 Rust 工具链版本（来自 manifest 的 `pkg.rust.version` 或既有快照版本）。
- `source`：平台目录来源，取值 `snapshot`（已有快照的可用包文件）、`manifest-cache`（本地 `rustup/dist-cache/dist` 下的 manifest 缓存）或 `upstream`（按 rustup 代理拉取 manifest）。解析顺序固定为 `snapshot → manifest-cache → upstream`。
- `hostPlatforms` / `targetPlatforms`：每项为 `{triple, available, components}`；`components` 为该平台在 manifest 中可用的包名（按字母序去重）；manifest 中 `target = "*"` 的平台无关包（如 `rust-src`）会合并进所有平台的 `components`，并允许在任务范围中选择。`hostPlatforms` 仅包含基础组件 `cargo`、`rust`、`rust-std`、`rustc` 齐备或包含 `rust` 包的主机平台；`targetPlatforms` 包含该版本全部可用平台（含交叉目标）；通配符 `*` 不计入平台列表。
- `warnings`：留作非致命提示；当前成功解析时返回空数组。单个代理拉取失败后自动切换到下一个代理只写入服务端日志，不把中间失败作为告警返回给前端，避免误显示为错误。

上游 manifest 通过 `ProxyFetcher::fetch_text` 按 rustup 代理顺序拉取，复用代理的轮次重试（每个代理 `retry_count + 1` 次）、退避、健康熔断与 404 负缓存；某个代理失败（例如返回 504）时自动尝试下一个代理，不中断请求，全部代理失败才按上表错误码返回最后一个错误。拉取结果按「manifest 路径 + 代理签名（`proxyRepositoryId`、`proxyCode`、`rustupDistUrl`）」在进程内缓存，TTL 取 `[proxy.cache].rustup_manifest_ttl_ms`；命中缓存时 `warnings` 为空。

错误码：

- `40003`（400）：版本号不合法，或 manifest 中解析出的版本不合法
- `40004`（400）：没有可用的 rustup 代理，或代理未配置 rustup dist 根地址
- `40402`（404）：所有可用代理均返回 manifest 不存在（404）
- `50201`（502）：代理上游配置或响应无效（如 manifest 解析失败）
- `50202`（502）：上游 manifest 超过 `[proxy.cache].max_text_bytes` 文本大小上限
- `50203`（502）：代理上游请求失败；全部代理失败时返回最后一个错误
- `50001`（500）：数据库不可用或查询失败

### 客户端接入配置

`GET /api/rustup/catalog/client-config` 返回当前请求下客户端应使用的两个环境变量值，供管理端页面直接展示并复制，避免用户手工拼接地址。

`RustupClientConfigView`：`distServer, updateRoot, manifestDistServer, configured`。

- `distServer`：对应 `RUSTUP_DIST_SERVER`，即 `{基地址}/api/rustup`，工具链清单与包都走它。
- `updateRoot`：对应 `RUSTUP_UPDATE_ROOT`，即 `{distServer}/update`，`rustup-init` 引导阶段只读它。
- `manifestDistServer`：服务端写回 channel manifest 的下载前缀（`[proxy.rustup] client_dist_server`），正常情况下与 `distServer` 相同。
- `configured`：`distServer` 是否来自显式配置（`[proxy.rustup] client_dist_server` 或 `[server] public_base_url`）。为 `false` 时地址由请求头（`Host`、`X-Forwarded-Proto`、`X-Forwarded-Host`）推断，仅在 `forward_headers = true` 时信任转发头；都取不到时回落到 `http://127.0.0.1:{port}`。

推断顺序与 manifest 重写完全一致：`proxy.rustup.client_dist_server` → `server.public_base_url` → 请求头 → 本机地址，因此页面上看到的地址就是客户端实际需要配置的地址。

访问级别为只读（`VIEWER`），匿名不可访问。错误码：

- `50001`（500）：配置中的地址无法解析为合法 URL

## RustupChannelPointerController

基址：`/api/rustup/channels`

### channel 指针实现约定

实现位置：`crates/cratestack-rustup/src/channel_service.rs`（服务与校验）、`crates/cratestack-rustup/src/client_manifest.rs`（客户端 manifest 重写），路由在 `crates/cratestack-api/src/routes/rustup_channel.rs`。

三个端点均为管理端接口：提升通道指针是写操作，受 `AdminAuthLayer` 的 `OPERATOR` 级别约束（`/api/rustup/channels/**` 不在超级用户前缀内，也不是匿名路径）。

`PromoteRustupChannelRequest`：`{channel, description?, scopeKind?}`。`scopeKind` 取 `0`（FULL，缺省）或 `1`（SELECTED，仅同步任务选中的范围）；其它值返回 `40008`（400，「仅支持按完整快照或同步范围提升 channel」）。

`RustupChannelPointerResponse`：`id, channel, version, snapshotId, status, scopeKind, scopeFileCount, manifestPath, description, createdAt, updatedAt`，时间一律 RFC 3339 UTC。`scopeKind` 为 `0` 时 `scopeFileCount` 为快照全部 `available = true` 包文件数，为 `1` 时为被选中包文件数。

列表与分页均按 `channel` 升序；分页默认 `page = 1`、`size = 20`，响应为统一 `{items, page, size, total, hasNext}`。

`GET /api/rustup/channels` 固定返回分页结构：`data` 为 `{items, page, size, total, hasNext}`，
省略 `page`/`size` 时按 `page = 1`、`size = 20` 归一化。

提升流程（单事务）：

1. 按 `snapshotId` 加排他锁读取 `rustup_snapshot`，不存在返回 `404` + `40402`。
2. 校验快照可提升：`status` 必须为 `3`（SUCCESS），否则 `400` + `40008`（消息「rustup 快照未就绪，无法提升 channel」）；`manifest_path` 为空、路径不合法或文件不存在分别返回 `400` + `40004`；该快照存在状态为 `1`（PENDING）、`2`（RUNNING）、`4`（STOPPING）或 `10`（CANCELING）的活动同步任务时返回 `409` + `40901`（消息含任务 ID 与状态）；范围内包文件为空，或任一文件 `status != 3`、缺 `storage_path` / `sha256`、文件缺失、大小或摘要不一致，返回 `409` + `40901`。完整范围检查全部 `available = true` 包文件；`scopeKind = 1` 只检查 `rustup_package_file.selected = true` 的文件，并先用 `missing_closure_packages` 校验最小安装闭包（每个 host 需要 `rust`、`rustc`、`cargo`、`rust-std`；每个非 `*` target 除 `rust-src`、`rust-docs` 外需要 `rust-std`），缺项返回 `409` + `40901`，消息列出形如 `rustc@<triple>` 的缺项。不完整消息以「rustup 快照不完整：」开头并给出范围内总数、已完成数、未完成数、失败数与前几个示例文件。
3. 按 `channel` upsert `rustup_channel_pointer`：`version`、`snapshot_id`、`status = 4`（PROMOTED）、`scope_kind`、`scope_file_count`、`created_at` 仅首次写入。首次并发提升由 `channel` 唯一约束保护：插入冲突时在事务内重读已有指针，再按当前版本重新校验并更新，不因唯一冲突返回 500。自动提升（导入后 `promoteChannels`、本地扫描恢复通道）在写事务内比较版本，已有指针版本相同或更新时跳过，旧版本不会覆盖较新的指针；显式提升接口不受版本比较限制。`scopeKind = 0` 时 `manifest_path` 取快照值；`scopeKind = 1` 时用 `build_scoped_manifest` 从快照原始 manifest 生成限定平台范围的派生清单：保留所选平台上的全部组件元数据（含未缓存、未选中与上游 `available = false` 的组件，客户端执行 `rustup component add` 时可继续按需下载）以及通配 target `*` 的包，只裁剪未选中平台的 target，并同步裁剪 `components`/`extensions` 引用与 `profiles`；仅删除真正被裁剪包对应的 rename，避免 `missing package for the target of a rename`。派生清单写到 `rustup/channel-scopes/{snapshotId}-{sha256前16位}.toml` 并在同目录写同名 `.sha256`（`{sha256}  {fileName}\n`），`manifest_path` 指向该派生文件；文件已存在时复用。派生清单写入后不再随快照原始 manifest 变化，指针提升即冻结范围；提升后的 dist 请求按指针的 `manifest_path` 生成客户端清单。
4. 把同 `channel` 的其他快照 `promoted_channel` 清空并回退 `release_status = 3`（READY）。
5. 当前快照写 `promoted_channel = channel`、`release_status = 4`（PROMOTED）。

包文件校验（`verify_package_file`）在 `spawn_blocking` 中执行，逐项比对磁盘文件大小与 SHA-256（摘要比较忽略大小写）；API 路由注入 `AppState` 共享的 `Sha256MtimeCache`，提升校验命中缓存时不重复读取大文件，缓存未命中或文件大小/mtime 变化时重新计算。

客户端 manifest 生成：提升后的指针可被 dist 通道直接使用——`crates/cratestack-rustup/src/proxy.rs` 在 `channel-rust-{channel}.toml` 与 `.sha256` 请求上命中 `status = 4` 的指针时，把快照 manifest 的 `url` / `xz_url` / `zst_url` 重写为 `{distServer}/dist/{cachePath}`，落到同目录 `client-manifests/channel-rust-{channel}.toml`；精确版本走 `version_manifest`，按 `version_key` 优先、再按 `version` 匹配快照。物化时同时删除 `renames` 中 `to` 指向不存在 `pkg` 的条目，使已提升的旧派生清单在下一次请求时自动消除悬空 rename。dist/update 代理在 `debug` 日志记录 `cache_hit`（由 `ProxyFetchResult.fetched_from_upstream` 取反）与请求路径，便于区分缓存命中与回源。重写实现在 `crates/cratestack-rustup/src/client_manifest.rs`，规则为：

  - 逐行解析 `key = "value"`，`key` 取 `url` / `xz_url` / `zst_url` 三者之一（键前可带缩进、值可用单引号或双引号、行尾可带注释），只替换引号内的地址，缩进、分隔符、引号与行尾注释逐字节保留；非这三个键（例如 `hash`）与未加引号的值不改写。
  - 地址（`http`/`https`）的 `path` 必须含 `dist` 路径段才重写——以 `/dist/` 开头（`https://static.rust-lang.org/dist/...`）或中间含 `/dist/` 段（`<镜像前缀>/dist/...`）；`/distribution/`、`/dist`、`/distfile.tar.zst`、`/release-stable.toml` 等一律原样保留。
  - 命中后改写为 `{distServer}/dist/{cachePath}`，`cachePath` 为去掉该 `dist` 段之后的相对路径。

错误码：

- `40008`（400）：channel 为空或不在白名单，channel 超过 64 字符、description 超过 512 字符，或 `scopeKind` 不是 `0` / `1`
- `40402`（404）：快照不存在
- `40004`（400）：快照 manifest 为空、路径不合法或文件不存在
- `40901`（409）：快照包文件不完整
- `40402`（404）：channel 指针不存在、channel manifest 缺失、版本 manifest 缺失
- `50002`（500）：channel manifest 无效；`40402`（404）：版本 manifest 无效

## RustupExportTaskController

基址：`/api/rustup/export-tasks`

### 导出任务实现约定

实现位置：`crates/cratestack-rustup/src/export_task.rs`（服务与请求规整）、`crates/cratestack-api/src/routes/rustup_export_task.rs`（路由）。任务类型复用 `JobType::Export = 4`。

请求体 `CreateRustupExportTaskRequest`：

- `mode = 2` 且 `versions` 为空、`versionSelections` 也无选择时返回 `40006`；`maxVolumeSizeBytes <= 0` 返回 `40003`。
- 任务标题：`mode = 1` 为「rustup 导出 全部版本」，`mode = 2` 为「rustup 导出 {版本逗号列表}」（`versionSelections` 优先），其余为「rustup 导出 channel 指针版本」。
- 创建后立即返回 `JobView`（`type = 4`），导出在后台执行：起始进度 5，按已完成字节数线性推进到最多 95，进度变化 `>= 2` 才写库。
- `resultJson` 为 `RustupExportTaskResult`（OpenAPI 里通过 `JobView.resultJson` 的 `contentSchema` 关联到该组件）：`relativePath`、`fileName`、`sizeBytes`、`sha256`、`snapshotCount`、`versions`、`downloadedOnly`、`mode`、`includeReleaseCatalog`、`includeChannelPointers`、`maxVolumeSizeBytes`、`artifacts[]`。单卷时 `artifacts[0].kind = 1`（`ARCHIVE`）；多卷时为 `kind = 2`（`MANIFEST`）加每个分卷的 `kind = 3`（`VOLUME`）。多卷产物同样带真实 `sizeBytes` 与 `sha256`，顶层 `sha256` 为清单摘要；按产物下载时响应 `ETag` 为 `"{sha256}"`。
- `GET /{jobId}/download` 只对 `status = 3`（成功）开放，返回主产物二进制流（单卷为 `.tar`，多卷为清单 `.json`）。
- `GET /{jobId}/artifacts/{fileName}/download` 先校验文件名（空、超过 255 字符、含 `/`、`\`、`..` 均返回 `40003`），再在 `artifacts` 中精确匹配，未命中返回 `40402`；响应带 `ETag: "{sha256}"`。
- 错误码：`40402`（404）、`40003`（400）、`40901`（400）、`50002`（500）、`40402`（404）、`40003`（400）、`40402`（404）。

## RustupProxyController

基址：`/api/rustup`

### rustup 代理实现约定

两条公开端点（`crates/cratestack-api/src/auth.rs` 的公开前缀 `/api/rustup/dist/**`、`/api/rustup/update/**`，不带 Cookie 与 `Authorization`），直接返回二进制流：

- `GET /api/rustup/dist/{*path}`：dist 通道。路径先经 `normalize_proxy_path` 规整（去前导斜杠、折叠 `.`/`..`、拒绝越界，失败 `40003`，400）。命中 manifest 身份（`channel-rust-{stable,beta,nightly}.toml`、`{yyyy-mm-dd}/channel-rust-{channel}.toml`、`channel-rust-{version}.toml`，含同名 `.sha256`）时：滚动 channel 若存在 `status = 4` 的提升指针，用指针指向的本地 manifest 生成客户端清单并就地写 `client-manifests/`，`.sha256` 请求返回 `<sha256>  <file_name>` 单行而不是清单正文；否则按代理缓存回源拉取上游 manifest、改写包地址，并立即执行一次缓存 manifest 导入（见「快照查询实现约定」），新生成快照时令响应的 `registered = true` 以失效 rustup 检索缓存，使快照列表无需等待缓存过期或本地扫描即可见。只支持带 `.toml` 后缀的 manifest 路径，不提供 v1（无后缀）历史清单兼容。其余非 manifest 路径按 `rustup/dist-cache/{cachePath}` 缓存，先查本地 manifest 完整性索引取 `expectedSizeBytes` / `expectedSha256`；索引缺该文件时，若目标缓存文件已存在则直接复用本地缓存、不再请求上游侧车，否则优先读取本地已缓存的同名 `.sha256` 侧车，仍缺失才回退到上游同名 `.sha256` 侧车（缺失或非法都视为无期望值，不影响下载）。
- 非 manifest 路径首次回源成功或 manifest 回源成功登记时，按上游 URL 把缓存文件关联回 `rustup_package_file`，将匹配行置为 `selected = true`、`status = 3`（DOWNLOADED）并写入相对 `storage_path`，随后刷新所属快照计数；若 manifest 先拉取而包文件后到可立即关联，若包文件先于 manifest 缓存则在 manifest 导入时由磁盘扫描补标。
- `GET /api/rustup/update/{*path}`：update 通道，按 `rustup/update-cache/{path}` 缓存，用于 `rustup self update` 的发布清单与安装包。
- 两条通道命中缓存且需要登记制品时，写代理缓存元数据并登记 artifact（`kind = 2`、`source = 3`），同时失效 rustup 检索缓存；manifest 代理拉取新导入快照也会失效检索缓存；响应带 `ETag: "{sha256}"`。
- 客户端侧的环境变量与两条通道的对应关系见 [../operations/rustup-client.md](../operations/rustup-client.md)。

## RustupReleaseVersionController

基址：`/api/rustup/releases`

### 发布版本目录实现约定

查询参数：`keyword`（匹配 `version` 或 `release_date`）、`page`（默认 1）、`size`（默认 100，上限 `CATALOG_MAX_SIZE=500`）。只返回 `available = true` 的记录，按 `release_date DESC, version DESC` 排序。

- **空目录兜底**：`rustup_release_sync.bundled_fallback_enabled = true` 且可用记录数为 0 时，列表请求会先执行一次内置目录导入，再返回结果。
- **官方同步** `POST /sync`：先经 `EnvironmentService::require_online_rustup_allowed` 校验部署模式（失败返回 `40002`，400）；随后按 `rustup_release_sync.official_releases_url` 拉取公告页 HTML，用正则提取 `<a href>` 中的 `/{yyyy}/{mm}/{dd}/` 日期与 `Rust x.y[.z]` 版本号，按版本去重后以 `source = rust-blog-releases`、`sourceKind = 1`、`overwriteExisting = true` 写入。拉取或解析失败且允许兜底时，自动改用内置目录，返回 `fallbackUsed = true`、`sourceKind = 2` 与消息「官方 Rust 发布版本目录不可用，已使用服务内置版本目录兜底: …」。
- **内置导入** `POST /sync-bundled`：读取编译期资源 `crates/cratestack-rustup/resources/rustup/bundled-release-versions.json`（`include_str!`），以 `source = classpath:{bundled_catalog_path}`、`sourceKind = 2`、`overwriteExisting = false` 写入；已存在的版本不覆盖。
- **写入字段**：`version`、`channel = "stable"`、`release_date`、`announcement_url`、`manifest_path = channel-rust-{version}.toml`、`available = true`、`source`、`updated_at`；`created_at` 仅首次写入。全部写入在单个事务内完成。
- **响应**：`{imported, updated, total, source, sourceKind, fallbackUsed, message}`。
- **定时任务**：`rustup_release_sync.enabled = true` 时，服务启动后先等待 `initial_delay_ms`，再按 `fixed_delay_ms` 周期执行官方同步；部署模式禁止在线 rustup 时跳过本轮，`AtomicBool` 防止上一轮未完成时重入。
- **错误码**：`50202`（502，官方目录为空）、`50004`（500）、`50002`（500）、`50003`（500）、`40002`（400）。

## RustupRepositoryBundleController

基址：`/api/rustup-repositories`

### 仓库离线包实现约定

实现位置：`crates/cratestack-rustup/src/bundle/`（`planner.rs` 选材、`exporter.rs` 写包、`importer.rs` 导入、`upload.rs` 多卷上传会话）、`crates/cratestack-rustup/src/export_task.rs`（异步导出任务）、`crates/cratestack-api/src/routes/rustup_repository.rs`（路由）。

**仓库编码**：`{repositoryCode}` 经 `trim` + 小写后必须等于 `rustup`，否则返回 `40003`（400，「rustup 仓库当前只支持 rustup」）。

**v2 包格式**（`format = "cratestack-rustup-repository-v2"`，`version = 2`）：单层 tar，第一条必须是 `manifest.json`，随后是 7 个 zstd 压缩的 JSONL 元数据（`metadata/snapshots.jsonl.zst`、`metadata/package-files.jsonl.zst`、`metadata/matrix.jsonl.zst`、`metadata/release-catalog.jsonl.zst`、`metadata/channel-pointers.jsonl.zst`、`metadata/dist-cache-files.jsonl.zst`、`metadata/update-cache-files.jsonl.zst`），最后是原始 blob（`blobs/dist/`、`blobs/manifests/`、`blobs/dist-cache/`、`blobs/update-cache/` 前缀）。`manifest.json` 记录 `counts`（各类条目数与 `blobFiles`、`metadataOnlyFiles`、`blobBytes`）、`metadata` 路径映射与 `requiredFeatures`（白名单 `single-layer-tar`、`zstd-jsonl`、`raw-blobs`）。

**多卷布局**：**头部只写首卷**——第 0 卷以 `manifest.json` 与 7 个元数据开头，后续卷只装 blob；额外生成 `{prefix}-manifest.json`（`format = "cratestack-rustup-repository-v2-multivolume"`，`version = 1`，含 `totalVolumes`、`maxVolumeSizeBytes`、`volumes[{volumeIndex,fileName,sizeBytes,sha256}]`）。切卷判定在写入下一个 blob 前进行：仅当本卷已写入至少一个 blob（`current.size() > header_size`，后续卷 `header_size = 0`）且「当前大小 + 该 blob 的 tar 占用（512 字节头 + 内容按 512 向上取整）+ 预留 1024 字节」超过上限时才切卷，因此单卷可能略超上限（最多一个 blob 的增量），不会出现空卷。默认单卷上限 `4294967296` 字节（4 GiB），最小 `67108864` 字节。

**导出**：`GET /export?downloadedOnly=true` 与 `POST /export` 返回单卷 tar 二进制（`POST` 的请求体为 `RustupRepositoryExportSelection`，字段为 `mode`、`versions`、`versionSelections`、`downloadedOnly`、`includeReleaseCatalog`、`includeChannelPointers`、`archiveFormats`，带 `deny_unknown_fields`）；`GET|POST /export-multivolume` 的 `downloadedOnly` 与 `maxVolumeSizeBytes` **只能通过查询参数传递，不接受写在请求体里**（请求体同样是 `RustupRepositoryExportSelection`，多写 `maxVolumeSizeBytes` 返回 422），返回 `RustupRepositoryMultiVolumeExportResponse`（`manifestRelativePath`、`manifestFileName`、`manifestSizeBytes`、`manifestSha256`、`volumes[{volumeIndex,fileName,sizeBytes,sha256}]`、`volumeRelativePaths`、`volumeFileNames`、`totalVolumes`、`totalSizeBytes`、`snapshotCount`、`versions`、`downloadedOnly`、`maxVolumeSizeBytes`）。`downloadedOnly` 默认 `true`，为 `true` 时缺失磁盘文件的条目会被跳过，且若无任何可用 blob 则返回 `40006`。产物写入 `exports/`，文件名前缀 `cratestack-rustup-repository-v2-{%Y%m%d%H%M%S}-{uuid}`。

**导入** `POST /import`（multipart：`file` 必填、`selection` 可选 JSON）：流式解析 tar，校验顺序为「首条 manifest」→ 条目路径安全 → 重复条目 → 元数据条目 → blob 声明与摘要。落库在单个事务内完成：快照 upsert（`versionKey` 取 `requestedVersion` 的 dated 形式优先，否则取解析后版本）、包文件 upsert（内容冲突只计 `duplicateFiles` 并告警）、矩阵 upsert、发布目录 upsert、channel 指针 upsert（包内指针版本必须比本地指针更新才覆盖，更旧时跳过并告警，不得让 `stable`/`beta`/`nightly` 回退）、快照提升标记与本地指针校准（指针未指向的快照清空 `promoted_channel` 并回退 `release_status = 3`）、制品登记（`kind = 2`、`source = 4`）与快照计数刷新。响应为 `RustupSnapshotImportResponse[]`：`{snapshotId, version, importedFiles, skippedFiles, reusedFiles, metadataOnlyFiles, updatedMetadata, duplicateFiles, promotedChannels}`。

**导入后提升 channel**：`selection.promoteChannels` 非空时，每个导入完成的快照会依次尝试提升到列出的 channel（单文件、多卷包、多卷上传会话三条路径一致）。提升是尽力而为：目标 channel 尚无已提升指针、或已有指针但版本更旧时才写入；已存在同版本或更新版本时跳过且不覆盖（记录 `tracing::info`）。单个 channel 提升失败只记 `tracing::warn`，不影响导入结果，成功的 channel 记入响应的 `promotedChannels`。内网部署（`deployment.mode = intranet`）建议在导入时勾选 `stable`，否则 rustup 客户端在内网拿不到本地 manifest。

**包内通道指针与导入后提升的关系**：导出默认包含 `channel-pointers.jsonl`（`includeChannelPointers = true`）。这类 tar 导入时包内指针先按版本新旧落库（可能已存在同版本 `stable` 指针，`scopeKind = 0`、`scopeFileCount = 0` 亦会保留），后续 `promoteChannels` 因目标 channel 已有同版本指针而跳过（`promotedChannels` 为空）；若需要导入后按所选范围重新生成派生 manifest 并提升，应在导出时传 `selection` 的 `includeChannelPointers = false`，再在导入 `selection` 中传 `promoteChannels`，或导入完成后显式调用 `POST /api/rustup/channels/{snapshotId}/promote` 并指定 `scopeKind`。

**导出选择细节**：
- `archiveFormats`（`string[]`，可选）取值 `xz`、`gz`、`zst`，缺省为 `["xz"]`；按包文件名后缀 `.tar.xz`、`.tar.gz`、`.tar.zst` 过滤，未列出的格式整行不进入包体。非法取值返回 `40003`（400）。
- `versionSelections[].hostTriples`、`targetTriples`、`components`（`string[]`，可选）是唯一的选择通道，仅在 `scope = 2`（指定维度）时生效，**必须写具体的 triple 与组件名**；不接受任何分组名或预设名。导出页的「组件组」下拉只是把所选组的成员一次性写进 `components`（例如 `minimal` → `rustc`/`cargo`/`rust-std`，`standard` 另含 `rust-docs`/`rustfmt-preview`/`clippy-preview`，`full` 表示不限组件），平台范围同理写具体 triple 到 `hostTriples`。
- 通配值 `*` 在 host/target/组件维度上一律放行；库内 `host_triple` 或 `target_triple` 本身为 `*` 的行（如 `rust-src`）同样被放行，不再被白名单误排除。WASM 目标在库中是独立 host 行，勾选对应 triple 即可覆盖。
- 同一 `storage_path` 在一个包内只写一份 blob（去重），重复行仍写入包内 `package-files` 元数据并计入 `metadataOnlyFiles`。
- 按平台与格式过滤后若无任何包文件，返回 `40006`（400，「按所选平台与压缩格式过滤后没有可导出的文件」）。

**导出预检** `POST /export-precheck`：请求体同 `RustupRepositoryExportSelection`，查询参数可带 `maxVolumeSizeBytes`；只做选材与体积统计，不写任何制品文件（也不写元数据临时文件），返回 `RustupExportPrecheck`：`{snapshotCount, versions, packageFiles, blobFiles, metadataOnlyFiles, blobBytes, estimatedBytes, maxVolumeSizeBytes?, estimatedVolumes?, selectedVersions, versionSelections}`。`estimatedVolumes` 按与导出器完全一致的切卷规则模拟得出（首卷计入 `manifest.json` 与 7 个元数据的 tar 占用，逐 blob 累加 tar 头与 512 字节对齐后判断是否切卷），不是简单的 `ceil(estimatedBytes / maxVolumeSizeBytes)`；未传 `maxVolumeSizeBytes` 时省略。元数据体积在预检阶段用只计数的 zstd 编码估算，不会落盘。

**导入筛选条件** `selection` 的字段与导出不同：含 `versionSelections`（`RustupVersionChainSelection[]`，每项 `version` 必填，可选 `scope`、`hostTriples`、`targetTriples`、`components`）与 `promoteChannels`（`string[]`，可选，取值 `stable`、`beta`、`nightly`）；带 `deny_unknown_fields`，出现其它字段即 400 `40008`（单卷与多卷一致，不允许静默退化为全量导入）。命中筛选时元数据与 blob 都按下发白名单裁剪，未命中的 `blobs/**` 条目视为「按选择跳过」而非 `40003`。

**多卷导入** `POST /import-multivolume`（multipart：`manifest`、多个 `volumes`、可选 `selection`）：先按清单顺序校验每个分卷的大小与 SHA-256，再逐卷以 `strictBlobCompleteness = false` 解析。第 0 卷必须自带 `manifest.json` 与完整 7 个元数据；后续卷允许无头部（`manifest` 与元数据集合均空），此时继承首卷的 blob 声明集合，因此跨卷仍能校验「无重复 blob、无缺失 blob」；声明了头部的后续卷必须与首卷完全一致，否则返回 `40003`。所有卷合并后校验 `blobBytes` 与实测一致。

后续无头卷只携带 blob 与继承的包文件/矩阵记录，落库时按快照版本关联首卷已写入的快照：包 blob 落盘后更新对应 `rustup_package_file`（置为已下载、写入相对 `storage_path`）、登记 artifact（`kind = 2`、`source = 4`）并刷新快照计数，响应 `importedFiles` 计入这些新增 blob。

> 直传 `volumes` 时，服务端按以下三级规则把上传分卷匹配到清单 `volumes[]`，兼容既有精确文件名调用与改名上传：
>
> 1. **精确 basename 优先**：multipart 分卷文件名（basename）与清单 `volumes[].fileName` 完全一致时直接占用该卷（例如 `cratestack-rustup-repository-v2-20261227130112-...-volume-0.tar`）。同一清单卷被重复上传返回 `40003`。
> 2. **内容 SHA-256 匹配**：未精确匹配的分卷按上传内容 SHA-256 在清单中查找唯一未被占用的分卷；唯一命中后校验大小，大小不符返回 `40003`。摘要同时命中多个未占用候选返回 `40003`（「内容摘要命中多个候选分卷」）；摘要命中已被占用的分卷视为重复上传，返回 `40003`（「重复上传分卷内容」）。
> 3. **上传顺序兜底**：仍未匹配的分卷与尚未占用的清单分卷分别按 multipart 上传顺序、`volumeIndex` 升序一一配对，并严格校验大小与 SHA-256，任一项不符返回 `40003`（「内容与清单不匹配」）；重复占用或上传卷数超过清单返回 `40003`，少于清单卷数属于缺卷返回 `40004`。
>
> 全部分卷匹配完成后，若仍缺少清单声明的分卷返回 `40004`（缺少清单声明的分卷）。校验通过后的导入流程、成功响应统计与导入结果不变；需要断点续传或按 `volumeIndex` 显式上传时仍可使用下方的多卷上传会话。每个 multipart 字段使用独立暂存文件，同名分卷不会互相覆盖。

> 多卷导入按卷提交事务，**不是全局原子操作**：某一卷落库失败时，之前已成功的卷仍然生效，错误消息会显式标注进度，形如「第 2 卷导入失败（共 5 卷，已完成 1 卷导入）: {原始错误}」，错误码沿用原始错误的稳定码。重试前应先核对已导入的版本，避免重复写同一卷。

**多卷上传会话**（会话目录 `tmp/rustup-multivolume-upload/{uploadId}`，`uploadId` 为清单与筛选条件字节的 SHA-256 小写十六进制）：

1. `POST .../import-multivolume-sessions` 提交 `{manifest, selection}`，校验 `totalVolumes` 与 `volumes` 数量一致、索引连续、文件名安全、`sizeBytes > 0`、`sha256` 为 64 位十六进制；返回 `{uploadId, uploadedVolumes, manifest}`。`uploadedVolumes` 是已落盘卷的 `volumeIndex` 列表，`manifest` 回传会话绑定的完整清单，客户端断点续传时据此按文件名恢复真实卷序号。
2. `POST .../{uploadId}/volumes/{volumeIndex}` 整卷上传（multipart 字段 `file`）：文件名必须与清单一致，请求体直接流式写到会话目录的暂存名 `volumes/{index}.tar.part.tmp-{uuid}`，写入后比对大小与 SHA-256，不符删除暂存文件并返回 `40003`；通过则一次原子改名就位为 `volumes/{index}.tar`。`uploadedVolumes` 只比对文件大小，不重算摘要。
3. **卷内分片**（单卷超过分片阈值或弱网需要断点续传时使用，与第 2 步二选一）：
   - `GET .../volumes/{volumeIndex}/chunks` 返回 `{uploadedChunks, uploadedBytes, totalChunks, totalBytes, chunkSize}`；`chunkSize` 固定取 `chunk_upload.default_chunk_size`（默认 `67108864`），`totalChunks = ceil(sizeBytes / chunkSize)`，客户端据此切片并跳过 `uploadedChunks` 中已完成的索引。
   - `POST .../volumes/{volumeIndex}/chunks/{chunkIndex}`（multipart 字段 `file`）上传单个分片，请求体直接流式写到 `volumes/{index}.tar.part.{chunkIndex}.tmp-{uuid}` 后原子改名为 `volumes/{index}.tar.part.{chunkIndex}`；同一索引重复上传覆盖旧内容。`chunkIndex` 必须落在 `0..totalChunks`，越界返回 `40003`（400，「分片索引超出本卷范围」）；分片全部落盘前整卷不算已上传，`uploadedVolumes` 保持不含该卷。
   - `POST .../volumes/{volumeIndex}/complete` 按索引顺序合并分片到暂存名，校验总字节数与清单 `sizeBytes` 一致、SHA-256 与清单一致后原子改名为 `volumes/{index}.tar` 并删除分片残留；分片缺号、总数不符或摘要不符分别返回 `40901`（409）与 `40003`（400）。该端点**只落盘不触发导入**。
   - `DELETE .../volumes/{volumeIndex}/chunks` 删除该卷全部分片，用于放弃续传重新开始。
4. `POST .../{uploadId}/complete` 只校验分卷齐全，随后创建 `JobType = 9`（`RUSTUP_IMPORT`）后台任务并返回 `JobView`（`id`、`type`、`status`、`progress`、`resultJson` 等），**不再同步返回导入结果**；导入进度与结果通过 `GET /api/jobs/{id}` 查询，`resultJson` 为 `RustupSnapshotImportResponse[]`。任务成功后删除会话目录，此时查询该会话返回 `40402`；同一 `uploadId` 正在导入时重复提交返回 `40901`（409，「多卷上传会话正在导入，请查询任务状态」）。

> 会话路径不再重复计算整卷 SHA-256：每一卷在落盘时（整卷上传的第 2 步或卷内分片合并的第 3 步）已校验过大小与摘要，导入侧直接复用该结论，避免 20 GB 级包在导入时再完整读一遍；`POST /import-multivolume`（外部 multipart 上传）仍会逐卷校验，因为那是刚落盘、尚未验证的文件。
5. `GET .../{uploadId}` 返回会话状态；会话 `manifest.json` 的修改时间超过 `chunk_upload.session_ttl_ms`（默认 24 小时）后由后台任务按 `chunk_upload.cleanup_delay_ms`（默认 15 分钟）周期清理。

`GET /{repositoryCode}/exports/{fileName}` 下载已导出的包文件，文件名含 `/`、`\`、`..` 时返回 `40003`。

错误码（除上述）：`40004`（400，缺少 manifest / 缺少元数据 / 缺少 blob / 多卷直传缺少清单声明的分卷）、`40004`（404，多卷 manifest 不存在）、`40003`（400，格式不兼容 / 条目未声明或路径无效 / blob 未声明或大小与 SHA-256 校验失败 / 条目计数不一致 / 上传卷数超出清单 / 卷元数据不一致 / 分卷匹配冲突或内容与清单不匹配）、`40001`（400，条目重复 / blob 重复）、`40006`（400，多卷包未包含分卷）、`40004`（404，多卷文件不存在）、`40003`（400，分卷大小或 SHA-256 校验失败）、`40003`（400，上传 manifest 无效 / 上传 ID 不合法 / 上传分卷无效或校验失败）、`40402`（404，多卷上传会话不存在）、`40901`（409，上传尚未完整）。

## RustupSnapshotController

基址：`/api/rustup/snapshots`

### 快照查询实现约定

- 列表 `GET /api/rustup/snapshots?keyword=&page=1&size=20`：按 `created_at` 倒序；`keyword` 非空时对 `version` 与 `requested_version` 做 `LIKE` 匹配；`size` 上限 `100`（`DEFAULT_MAX_SIZE`）。列表结果在检索缓存未命中时会先扫描本地 `rustup/dist-cache/dist` 下的 manifest（扫描深度上限 3），支持精确版本（`channel-rust-<version>.toml`）、滚动 channel（`channel-rust-<stable|beta|nightly>.toml`）与日期化 channel（`YYYY-MM-DD/channel-rust-<stable|beta|nightly>.toml`）：精确版本要求 manifest 内 `pkg.rust.version` 与文件名版本一致，滚动与日期化 manifest 要求解析出精确版本；`requested_version` 记录路径身份（如 `1.88.0`、`stable`、`stable-2025-04-17`），`version_key` 对日期化 channel 取路径身份、其余取解析后的版本；同一解析版本存在多个 manifest 时按精确版本 > 滚动 channel > 日期化 channel 的优先级去重。扫描按进程内 5 秒窗口节流：窗口内到达的请求直接复用数据库中的快照列表，不重复扫盘；窗口外的并发请求串行执行且只扫描一次，扫描失败同样推进窗口。对数据库中尚无同版本快照的版本自动创建快照，`syncMode = 2`（SELECTED）：已缓存包文件（磁盘文件存在且大小与 manifest 一致）标记为 `selected = true`、`status = 3`（DOWNLOADED）并写入相对 `storage_path`，其余 available 文件保留 `selected = false`；只有 manifest 而无任何包文件缓存时同样创建快照（全部 available 文件 `selected = false`、`downloaded = 0`），以便缓存页发现该版本并在后续补拉/补下。已有快照不修改，避免同步任务或导入维护的范围被覆盖。替代时机有两处：代理拉取 manifest 时同步导入并主动失效检索缓存（立即可见），或检索缓存 30 秒过期后的下一次列表请求（以及本地扫描）。
- `releaseStatus` 落库为空时按 `status` 推导：`status = 3`（SUCCESS）取 `3`（READY），其余取 `1`（DISCOVERED）。
- 快照计数与状态按有效同步范围统计：若快照存在 `available = true` 且 `selected = true` 的包文件，则 `total_files`、`downloaded_files`、`failed_files`、`total_bytes`、`downloaded_bytes` 只统计这些选中行；否则统计全部 `available = true` 行（例如导入场景）。本地扫描的元数据快照（`syncMode = 1`）每次刷新统计前会按本地已发现文件重算 `selected`，使部分缓存快照也能达到 `SUCCESS`；范围内 `failed_files > 0` 时 `status = 4`（FAILED），否则为 `3`（SUCCESS）；失败文件全部重试完成后状态恢复 `SUCCESS`。未选中的旧失败行不会阻断按范围提升 channel；channel 指针仍只由显式 `promote` 请求或本地扫描恢复滚动通道时变更。
- 包文件 `GET /api/rustup/snapshots/{snapshotId}/files?keyword=&selected=&available=&status=&packageName=&componentKind=&hostTriple=&targetTriple=&cacheState=&page=1&size=50`：按 `package_name, host_triple, target_triple` 升序；`keyword` 匹配 `package_name`、`host_triple`、`target_triple`、`file_name`、`sha256`；其余过滤为精确匹配（`selected` / `available` 为布尔，`status` 为包文件状态码，`cacheState` 为缓存状态码）；`size` 上限 `200`（`RUSTUP_DETAIL_MAX_SIZE`）。
- 包文件响应为 `RustupSnapshotFilesPageView`：`{page: {items, page, size, total, hasNext}, summary: {totalFiles, selectedFiles, cachedFiles, missingFiles, mismatchedFiles, failedFiles, selectedBytes, cachedBytes}}`。`summary` 统计筛选前的全部快照文件；`missingFiles` 只统计 `selected = true` 且 `cacheState = 2` 的缺失行，未选中且未缓存的 `PENDING` 行不计入缺失，文件列表中这类行显示为「未选中」而非「缺失」；`items` 每项在既有字段之外新增 `selected`（是否当前范围）、`cacheState`（`0` 未知、`1` 已缓存且大小一致、`2` 缺失、`3` 大小不一致、`4` 下载失败）、`cacheSource`（`0` 无、`1` dist-cache、`2` proxy-cache、`3` 仅元数据）、`storageSizeBytes`、`cacheEntryId` 与 `cacheCheckedAt`。缓存状态在 `spawn_blocking` 中检查磁盘存在与大小，不重算 SHA-256，并回查匹配的 `proxy_cache_entry` 以回填来源条目：优先使用 `rustup_package_file.storage_path`，该字段为空（客户端通过 dist 通道直接拉取缓存、未经过同步任务写回）时按 `upstream_url` 推导 `rustup/dist-cache/{dist_cache_path}`，因此客户端缓存会计入 `cacheState = 1` 且 `cacheSource = 2` 并返回对应 `cacheEntryId`。
- `sizeBytes <= 0` 时先按 `storage_path` 读取磁盘大小，再回退 `artifact` 表（`kind = 2`，RUSTUP_FILE）按 `sha256` 匹配 `size_bytes > 0` 的第一条。
- 矩阵 `GET /api/rustup/snapshots/{snapshotId}/matrix?keyword=&page=1&size=50`：`entries` 只含 `available = true` 且命中 `keyword` 的项，按 `host_triple, target_triple, component_name` 升序；`hosts`、`targets`、`components` 是该快照的**全量**去重轴（不受 `available` 与 `keyword` 过滤），`size` 上限 `200`。
- 选择项 `GET /api/rustup/snapshots/{snapshotId}/options`：返回全量去重且升序的 `hosts`、`targets`、`components`，以及该快照全部包文件的去重 `packages`；所有取值 `trim` 后去空。
- 删除 `DELETE /api/rustup/snapshots/{snapshotId}?force=false`：单事务内依次删除 `rustup_sync_task_file`、`rustup_sync_task`、`rustup_snapshot_scope`、`rustup_package_file`、`rustup_snapshot`，`force = true` 时一并删除引用它的 `rustup_channel_pointer`；事务提交后才在 `spawn_blocking` 中删除磁盘文件与这些同步任务遗留的 `tmp/rustup-download/{taskId}` 临时目录（临时目录不计入 `deletedFiles/deletedBytes`），返回 `{snapshotId, version, deletedFiles, deletedBytes, deletedTasks, deletedTaskFiles}`。

### 快照补拉与缓存补齐

- **补拉预检** `POST /api/rustup/snapshots/{snapshotId}/supplement/preview`：请求体可省略或复用创建同步任务的 `{channel, target, version, mode, includeRustup, hostTriples, targetTriples, components, proxySelectionMode, proxyRepositoryIds}`（`CreateRustupSyncTaskRequest`）。只接受 `status = 3`（SUCCESS）或 `status = 4`（FAILED）的快照（失败态快照可补拉修复），其他状态返回 `40901`（409，`只有已完成或失败的快照可以补拉`）；不存在返回 `40402`（404）。请求中的 `version` / `channel` 归一化后必须等于快照版本，否则 `40003`（400）。预检将请求范围与快照当前 `rustup_snapshot_scope` 合并（FULL 保持 FULL，非 FULL 可扩展为 FULL），并基于快照可用文件得到的平台目录校验合并后的主机平台、目标平台与组件：版本不支持的主机平台、目标平台或不包含的组件返回 `40003`（400）。返回 `RustupSnapshotSupplementPreviewView`：`{mergedMode, mergedHosts, mergedTargets, mergedComponents, includeRustup, existingFileCount, newFileCount, alreadyCachedCount, skippedCount, estimatedDownloadBytes, newFiles, warnings}`。`newFiles` 最多 200 条，每项为 `{id, packageName, componentKind, hostTriple, targetTriple, fileName, sizeBytes, cacheState}`；`estimatedDownloadBytes` 只统计缓存状态不为已命中（存在且大小一致）的文件，`warnings` 提示范围扩展或 FULL 快照限制。
- **追加快照补拉** `POST /api/rustup/snapshots/{snapshotId}/supplement`：校验与预检一致，并经在线 rustup 校验（失败 `40002`，400）。按当前范围与请求范围做并集（`hostTriples`、`targetTriples`、`components` 顺序去重，`includeRustup` 取逻辑或），在同一快照记录上创建新同步任务（标题 `rustup 补拉 {version}`），已命中现有缓存（文件存在且大小一致，不重算 SHA-256）的目标文件置为跳过，只下载未命中范围；冻结合并后的范围到 `rustup_snapshot_scope`。代理选择默认按 AUTO 规则解析；仅当显式指定 `proxySelectionMode = 2`（INCLUDE）且 `proxyRepositoryIds` 为空时，复用快照最近一次任务记录的代理列表。返回新任务的 `RustupSyncTaskView`。
- **并发保护**：补拉与补齐创建任务时在同一事务内检查 `rustup_sync_task` 是否存在该快照的活动任务（非终态），存在则返回 `40901`（409）。追加快拉任务以 `preserveSelected = false` 重新规划合并后的范围；补齐缓存任务携带 `preserveSelected = true` 与 `scopeFileIds`，规划阶段不清空旧 `selected` 标记，只追加本次补齐文件。规划结果仍写入 `rustup_snapshot_scope` 作为快照范围的唯一事实来源。
- **范围校验**：补拉预检、补拉与缓存补齐都按固定快照版本校验范围；合并后的主机平台必须在该版本 `hostPlatforms` 中、目标平台必须在 `targetPlatforms` 中、组件必须至少出现在一个目标平台的可用包中，否则返回 `40003`（400，消息为 `目标版本 {version} 不支持主机平台: {host}`、`目标版本 {version} 不支持目标平台: {target}`、`目标版本 {version} 不包含组件: {component}` 之一）；`*` 在平台维度视为通配符，跳过该维度的平台校验，但组件仍会校验。
- **补齐当前范围缓存** `POST /api/rustup/snapshots/{snapshotId}/pull-missing`：请求体可省略，字段 `{fileIds, packageName, componentKind, hostTriple, targetTriple, proxySelectionMode, proxyRepositoryIds, includeRustup}`（`PullRustupSnapshotMissingRequest`）。不扩大范围，只从快照当前范围文件中选择候选：`fileIds` 非空取交集；`packageName` / `componentKind` / `hostTriple` / `targetTriple` 精确匹配（大小写不敏感）。候选为空返回 `40901`（409，`当前范围内没有匹配的快照文件`）；候选全部已命中现有缓存（文件存在且大小一致）返回 `40901`（409，`当前范围内没有需要补齐的缓存文件`）；快照状态不是 `3`（SUCCESS）或 `4`（FAILED）时返回 `40901`（409，`只有已完成或失败的快照可以补齐缓存`）；版本为空返回 `40003`（400）。`includeRustup` 为当前范围值与请求值的逻辑或。创建标题为 `rustup 补齐缓存 {version}` 的同步任务，`preserveSelected = true`，仅规划 `scopeFileIds` 中未命中现有缓存（文件存在且大小一致）的文件；返回 `RustupSyncTaskView`。
- **按快照服务端拉取缓存** `POST /api/rustup/cache/pull`：请求体 `PullRustupCacheRequest` = `{snapshotId, fileIds, packageName, componentKind, hostTriple, targetTriple, proxySelectionMode, proxyRepositoryIds, includeRustup}`，`snapshotId` 必填。语义与 `pull-missing` 相同（内部转为 `PullRustupSnapshotMissingRequest`），返回 `RustupSyncTaskView`；同样受在线 rustup 校验与快照活动任务互斥约束。

错误码：

- `40402`（404）：快照不存在
- `40402`（404）：删除时快照不存在
- `40901`（409）：快照仍被 channel 指针引用且未指定 `force=true`
- `40901`（409）：快照状态不允许补拉或补齐、当前范围无匹配文件或无需补齐缓存
- `40901`（409）：同一快照已有活动同步任务
- `40003`（400）：补拉请求版本与快照版本不一致，或快照版本为空
- `40002`（400）：部署模式禁止在线 rustup

## RustupSyncTaskController

基址：`/api/rustup/sync-tasks`

### 同步任务实现约定

- **创建** `POST /api/rustup/sync-tasks`：先经 `EnvironmentService::require_online_rustup_allowed` 校验（失败 `40002`，400）。请求体 `{channel, target, version, mode, includeRustup, hostTriples, targetTriples, components, proxySelectionMode, proxyRepositoryIds}`；版本取 `version` 与 `channel` 中第一个非空值（都空则 `40003`，400）。版本口径唯一实现在 `crates/cratestack-rustup/src/version.rs`：只接受滚动 channel（`stable`、`beta`、`nightly`）、日期化 channel（`stable-2024-01-01`）与精确版本（`1.99.0`、`1.99.0-nightly`，必须落在 `MAJOR.MINOR.PATCH` 形态）三类，允许字符集为 `[0-9A-Za-z._+-]`，大小写不敏感并统一小写化；manifest 正文里的 `pkg.rust.version`（形如 `1.99.0-nightly (abcdef 2024-06-13)`）也由同一模块的 `extract_version` 提取，不再各自维护正则。平台过滤以 `targetTriples`（可多值）为准，仅当它为空时才回退使用单值 `target`；两者都空表示不限平台。`mode = 2`（SELECTED）创建任务时先按目标版本调用版本化平台目录校验请求范围：`hostTriples`、`targetTriples`、`components` 三者全空返回 `40003`（400，`同步范围不能为空：请至少选择一个主机平台、目标平台或组件`）；主机平台、目标平台不在目标版本可用列表或组件不被该版本包含同样返回 `40003`（400）。`mode = 3`（FULL）与 `mode = 1`（METADATA）不校验平台范围。`POST /api/jobs/rustup-sync` 复用同一请求体与同一套归一逻辑。`mode` 缺省 `1`（METADATA），`proxySelectionMode` 缺省 `1`（AUTO）。创建时写入 `job`（`type = 1` RUSTUP_SYNC，标题 `rustup 同步 {version}`）、任务行（`status = 1`、`phase = 1`、计数全 0）与代理快照，随后在后台启动编排。
- **代理快照**：AUTO 取 `rustup` 仓库的 `RUSTUP_DIST` 有效端点（`priority = binding_priority`）；INCLUDE 按 `proxyRepositoryIds` 顺序去重，优先级从 `10` 起每项 `+10`，代理不存在或未启用返回 `40003`（400），列表为空返回 `40006`（400），最终无可用代理返回 `40004`（400）。
- **代理顺序即时生效**：`ProxyService::effective_endpoints` 每次调用都直接查 `repository_proxy_binding`（`enabled = true`，按 `priority ASC, id ASC`），**没有进程级缓存**，因此在「仓库配置」里拖动调整成员顺序后，下一个新建任务（以及 `metadata-check` 预检）立即按新顺序拉取。已创建的任务把顺序快照进 `rustup_sync_task_proxy`，改序不会回溯修改运行中或历史任务。
- **重试语义**：文件下载按轮次遍历 `rustup_sync_task_proxy` 候选（按 `[proxy.health]` 健康顺序，综合 EWMA 延迟、实测吞吐与慢源失败惩罚）。同一轮内每个代理只尝试一次，任何失败都立即切换到下一个代理，不在坏源上连续等待；一轮内所有可用代理都失败后进入下一轮，最多执行 `max(retryCount + 1)` 轮（`retryCount` 默认 `1`，即每个代理最多尝试 2 次），轮间按剩余代理的最短退避时间等待。某代理返回 404（`ArtifactFileNotFound`）后，本次文件下载的后续轮次不再请求该代理；该 404 还会写入进程内负缓存（`[proxy.health].not_found_ttl_ms`，默认 `300000` 毫秒），后续任务在有效期内跳过同端点同路径，成功响应或过期后恢复回源；手动 `retry-failed` 会清除所有待重跑文件（失败及遗留的排队/运行/暂停/待处理文件）对应路径在所有端点上的负缓存以重新试探。
- **编排阶段**：`METADATA(1) → PLANNING(2) → [UPDATE_ROOT(6)] → DOWNLOADING(3) → COMPLETED(5)`。METADATA 阶段按任务代理快照拉取 `channel-rust-*.toml`，写入快照、包文件与目标矩阵，并立即回填任务的快照、版本与总文件数统计；`mode = 1` 时该阶段（含 `includeRustup = true` 的 update-root 预缓存）结束后置 `SUCCESS(6)`。完整模式下 `includeRustup = true` 时进入 `UPDATE_ROOT(6)`：先入队并启动 dist 文件下载，同时并发执行 update-root 预缓存，预缓存完成后转回 `DOWNLOADING(3)`；只要处于 `UPDATE_ROOT(6)`，即使 dist 文件已全部完成也不会提前置任务终态，等待预缓存结束后再统一结算为 `SUCCESS(6)` 或 `PARTIAL_FAILED(7)`。`includeRustup = false` 时不进入 `UPDATE_ROOT(6)`。
- **快照合并语义**（`crates/cratestack-rustup/src/snapshot_sync.rs`）：包文件按 `upstream_url`、目标矩阵按 `(host_triple, target_triple, component_name)` 各建一次哈希索引做 O(n + m) 合并——manifest 内重复条目按 `upstream_url` 去重；同一 URL 被多个条目共享时优先保留 `is_canonical_package_file(file)` 为真的条目（`target_triple` 去空白后非空且不为 `*`，且 `file_name` 包含该 `target_triple`），例如 `rust-docs` 共享 URL 时保留 `x86_64-unknown-linux-gnu` 条目而非别名 target 条目，其余共享别名丢弃；没有 canonical 条目时按首次出现保留（`Vec` + `HashSet` 保序去重，写入顺序与 manifest 顺序一致）。未出现在本次 manifest 中且原本 `available = true` 的既有行标记为下线（`available = false`），已下线行不重复下线；矩阵条目内容（`available` 与 `component_kind`）未变时不产生 UPDATE。新增行按 `SNAPSHOT_ROW_CHUNK`（`500`）分块 `insert_many`，下线行同样合并成一条 `UPDATE`；元数据变化的既有包文件按内容是否变化分组，每组最多 200 行以 `CASE` 批量 `UPDATE` 一次，内容变化（SHA-256 或已知大小改变）的行同时清空 `storage_path`、`error_message` 并重置 `status = 1`（`PENDING`）与 `retry_count = 0`，仅元数据变化的行保留现有下载状态与 `selected` 标记。快照行本身并发插入撞唯一索引时，冲突判定走 `cratestack_infra::db::error::is_unique_violation`（判 SQLSTATE `23505`），命中后按 `version_key` 回查既有快照行并改写，不再比对错误文案里的 `duplicate key`。
- **update-root 预缓存**（`includeRustup = true` 时执行，位于 METADATA 阶段写库之后）：先解析 `update` 端点（取 `rustup` 仓库的 `RUSTUP_UPDATE` 有效端点，若任务已选定 dist 代理快照则按 `proxyRepositoryId` 交集过滤并保持端点原序，交集为空返回 `40004`，400），再拉取 `release-stable.toml` 并解析 `version`（缺失或非法字符集返回 `50201`，502）。随后落盘 `rustup/update-cache/release-stable.toml`，并按平台集合预缓存四个文件。平台集合由 `crates/cratestack-rustup/src/platform.rs` 的 `merge_rustup_init_triples` 计算：`hostTriples` 非空时先做去空白、小写与去重保序，再按白名单过滤，非法 `hostTriples` 返回 `40003`（400）；`*` 视为通配符会被忽略，不参与白名单过滤；`hostTriples` 为空（或仅含 `*`）表示不限目标平台，此时取内置白名单 `RUSTUP_INIT_TRIPLES`（41 个平台，与 `platforms[].rustupInit` 同源）与本次 dist manifest 中出现的平台的交集。**只对官方提供 `rustup-init` 的平台发请求**，不具备该文件的平台被直接跳过，不发起必然 404 的跨代理请求；显式选中的平台若不在白名单同样跳过。不同平台之间按有界并发（最多 8 个平台同时执行）处理，每个平台内部仍依次缓存 4 个文件。预缓存的文件为：`archive/{version}/{triple}/rustup-init`（Windows triple 为 `rustup-init.exe`）与其 `.sha256`、`dist/{triple}/rustup-init` 与其 `.sha256`。这些文件同时写代理缓存元数据并登记 artifact（`kind = 2`、`source = 3`），否则会被孤儿回收；上游拉取失败包成 `50005`（500），单文件登记失败只记告警、不中断同步。单个平台返回 `40402`（上游未提供该平台的 `rustup-init`）时**跳过该平台并记告警**，不中断整个同步；其余上游错误仍然失败。
- **文件筛选**：`mode = 3`（FULL）选取快照内全部 `available = true` 的包文件；`mode = 2`（SELECTED）按 `hostTriples`、`targetTriples`、`components` 过滤（`hostTriples` 与 `targetTriples` 取并集，命中任一即保留；`components` 同时匹配 `-preview` 后缀）。请求范围为空返回 `40003`（400，`同步范围不能为空：请至少选择一个主机平台、目标平台或组件`），平台或组件不被目标版本包含返回 `40003`（400），按范围过滤后没有任何可用文件同样返回 `40003`（400，不再使用 `40006`）。`components` 为空数组时**不限制组件**，会命中所选平台的全部组件（含 `rust-docs`、`rust-src`、`clippy-preview`、`rustfmt-preview` 等），因此 Web 同步对话框默认选择「最小工具链」范围，用 `componentGroups` 中 `minimal` 组的 `values` 展开为具体组件后提交，不再默认提交空数组；「全部组件」范围才显式提交空数组，「自定义组件」原样提交用户选择；组件目录或版本平台目录未加载时前端阻止提交，避免把空数组误当成最小闭包。选择模式还会自动补齐最小安装闭包：每个 host 补齐 `rust`、`rustc`、`cargo`、`rust-std`，每个 target 补齐 `rust-std`；`target = "*"` 的通配包（如 `rust-src`）在该模式下始终纳入（含显式选择组件与「全部组件」空数组两种情况）。任务规划会把命中的 `rustup_package_file.selected` 标记为 `true`（同一快照重新规划前先清空旧标记），该标记冻结为快照的同步范围并供通道指针 `scopeKind = 1` 提升使用。Web 端的「目标平台」使用单一 `PlatformPicker`（`PlatformPicker.vue`）：候选项来自版本化平台目录并带 `hostAvailable` / `targetAvailable` 角色，具备主机角色的 triple 自动同时计入 `hostTriples` 与 `targetTriples`，仅交叉目标角色只计入 `targetTriples`，同一平台不会要求重复选择；`mode = 3`（FULL）时平台选择器禁用，`mode = 1`（METADATA）时不校验平台范围。
- **完成后补拉** `POST /api/rustup/sync-tasks/{taskId}/supplement`：请求体可省略或复用创建任务的 `{channel, target, version, mode, includeRustup, hostTriples, targetTriples, components, proxySelectionMode, proxyRepositoryIds}` 字段。源任务必须存在且处于终态 `STOPPED(5)`、`SUCCESS(6)`、`PARTIAL_FAILED(7)`、`FAILED(8)`、`CANCELED(9)`（活动任务返回 `40901`，409；不存在返回 `40402`，404），在线 rustup 校验失败返回 `40002`（400）。目标版本固定沿用源任务 `resolvedVersion`（未解析出版本返回 `40003`，400）；请求若提供 `version` 或 `channel`，归一化后必须与源解析版本一致，否则 `40003`（400）。`mode`：源任务为 FULL 时保持 FULL；源任务非 FULL 时允许 SELECTED 或 FULL（缺省 SELECTED），METADATA 返回 `40003`（400）。`hostTriples`、`targetTriples`、`components` 与源任务既有范围做顺序并集去重后写入新任务，`includeRustup` 为源值与请求值逻辑或；因此源任务的 SELECTED 范围不会被新任务规划清掉。请求未指定 `proxySelectionMode` 且 `proxyRepositoryIds` 为空时复用源任务的代理快照，否则按创建任务的代理规则解析。该接口新建一条 `job` 与同步任务（标题 `rustup 补拉 {resolvedVersion}`）并立即后台执行，目标版本与源任务相同、复用同一快照、已存在于 dist 缓存且大小与摘要匹配的文件置 `SKIPPED(7)`，只下载新增范围。返回新任务的 `RustupSyncTaskView`。
- **下载**：每个文件任务按代理优先级遍历上游，落盘 `rustup/dist-cache/{cachePath}`，临时文件 `tmp/rustup-download/{taskId}/{runToken}/{fileTaskId}.part`（`runToken` 经安全化只保留 ASCII 字母数字、`-`、`_`，最长 64 字符，空值回退 `run`；不同运行令牌互不覆盖；不在单文件成功后删除共享运行令牌目录，任务成功结束后统一清理 `tmp/rustup-download/{taskId}`，避免同任务并发文件丢失临时目录）；支持 `Range` 续传（校验 `Content-Range`，无效返回 `50201`，502）、按 `expectedSizeBytes` 与 `expectedSha256` 校验（`50201`、`50201`，502），校验通过后原子重命名并回写包文件状态。本地缓存已存在且大小与摘要一致时直接置 `SKIPPED(7)`。并发上限取 `[rustup_download] max_concurrent_downloads`（默认 12，非正值回退 4）。任务入队后只把文件标记为 `QUEUED`，由调度器按当前全局并发许可领取：每次用 `try_acquire_owned` 获取许可后，按 `updated_at DESC, id ASC` 取候选并条件更新 `QUEUED → RUNNING`，只有拿到许可的文件才进入下载，不再为全部文件预先 `spawn` 后排队等待信号量。没有可用许可时注册等待者，文件完成或取消释放许可后立即唤醒并派发下一个，不再固定 500 毫秒轮询；调度或领取遇到数据库错误时 2 秒后重派。
- **控制动作**（全部条件更新，冲突返回 409）：`pause`（`1,2,3,4 → 3`，失败 `40901`）、`resume`（`3,5 → 1` 并换发 `runToken`，SUCCESS 返回 `40901`、其他状态返回 `40901`）、`stop`（`1,2,3,4 → 4`）、`cancel`（`1,2,3,4 → 10`）、`retry-failed`（`PENDING/RUNNING` 且存在当前 `runToken` 的失败文件时，仅把失败文件重排为 `PENDING` 并立即入队，不更换 `runToken`、不改变任务状态；无失败文件返回 `40901`；`7,8 → 1` 时换发 `runToken`，并把该任务所有未完成文件（`PENDING`/`QUEUED`/`RUNNING`/`PAUSED`/`FAILED`）重置为 `PENDING` 归属新 `runToken`，避免旧运行标识遗留的排队文件永久无人领取；其他状态 `40901`）。手动重试会先清除待重跑文件路径的 404 负缓存，确保重新探测代理；运行中重排会刷新失败文件的 `updated_at`，因此在并发受限时优先于尚未领取的原队列文件进入下载。`resume`、`retry-failed` 需通过在线 rustup 校验。
- **删除** `DELETE /api/rustup/sync-tasks/{taskId}?force=false`：非 `force` 时仅允许删除 `5,6,7,8,9` 状态，否则 `40901`（409）；事务内依次删除文件任务、代理快照、任务行与关联 `job`。
- **列表与文件**：`GET` 列表按 `created_at DESC, id DESC`，`page` 从 1、`size` 默认 20 上限 100，`status` 可选；`GET /{taskId}/files` 按 `id ASC`，`size` 默认 50，`status` 可选。
- **实时视图** `GET /{taskId}/live?filePage=1&fileSize=100&fileStatus=`：返回 `{task, hostTriples, targetTriples, components, proxyRepositoryIds, availableActions, fileCounts, files, progressPercent, serverTime}`。`fileCounts.running` 为 `QUEUED + RUNNING` 数量；`progressPercent` 在 `SUCCESS` 时为 `100`，总数为 0 时 METADATA 阶段为 `10` 否则 `0`，其余按字节进度 `downloadedBytes / totalBytes` 取整并截断到 `99`（跳过文件按其期望大小计入 `downloadedBytes`）；总字节数为 0 时回退按 `(downloaded + skipped) / total` 计算，失败文件不计入完成。
- **可用动作**：`PENDING/RUNNING → [1,3,4,6]`（存在失败文件时追加 `5`）、`PAUSED → [2,3,4,6]`、`STOPPING → [4,6]`、`STOPPED → [2,6]`、`SUCCESS/CANCELED → [6]`、`PARTIAL_FAILED/FAILED → [5,6]`、`CANCELING → [6]`。列表、创建、补拉、控制与实时视图返回的 `RustupSyncTaskView` 都带 `availableActions`，实时视图顶层也保留同名字段；Web 列表页按 `availableActions` 决定暂停、恢复、停止与删除按钮，补拉仍结合已解析版本判断。
- **统计刷新节奏**：单个文件任务结束（成功、跳过或失败）后只写入当前应用实例的脏标记集合，由同一实例的后台循环按 `[rustup_sync] counter_refresh_delay_ms`（默认 2000 ms）批量调用计数刷新；任务统计或关联快照统计刷新失败时重新入队等待下一周期，脏标记集合总量上限 10000。集合由 `AppState` 持有并注入 `RustupSyncTaskService`，不同应用实例（含同一进程连接不同数据库的集成测试）互不共享标记。停止、取消、暂停与规划完成后仍同步刷新一次；取消或暂停作用到运行中文件时，文件中止路径也会写入脏标记（`self.dirty.mark(task_id)`），确保计数刷新能把任务推进到 `CANCELED`/`STOPPED`/`PAUSED` 终态，避免任务停留在 `CANCELING`/`STOPPING`。该节奏避免每下载一个文件就整表统计一次。
- **任务状态联动**：每次计数刷新后，`stop_requested` 且无运行中文件时置 `STOPPED(5)`（原为 `CANCELING` 则 `CANCELED(9)`），`pause_requested` 且无运行中文件时置 `PAUSED(3)`，全部文件结束且失败数为 0 置 `SUCCESS(6)`、否则 `PARTIAL_FAILED(7)`（错误摘要「存在下载失败文件，请查看文件任务明细」）；关联 `job` 同步为 `Pending(1)/Running(2)/Success(3)/Failed(4)/Canceled(5)`。陈旧 `RUNNING` 文件按任务状态批量回收：仍在执行的 `RUNNING` 任务中无暂停/停止请求的文件退回 `QUEUED` 并重新派发，已请求暂停或已停止/取消的任务中陈旧文件收敛为 `PAUSED`（不重投）。终态推进的更新都携带当前 `runToken` 作为条件，旧运行的延迟写回不会覆盖新令牌下的状态与计数。启动恢复在 lookback 窗口内扫描遗留的 `STOPPING(4)`/`CANCELING(10)` 任务，调用 `reset_active_files` 后刷新计数，按上述规则推进到 `STOPPED(5)`/`CANCELED(9)`，不把这类已请求停止/取消的任务重新投递队列（`crates/cratestack-rustup/src/sync_task/interrupt.rs`）。

错误码：

- `40003`（400）：版本为空、字符集不在 `[0-9A-Za-z._+-]` 内，或形态不属于滚动 channel / 日期化 channel / 精确版本（规则唯一实现在 `crates/cratestack-rustup/src/version.rs`）
- `40402`（404）：任务不存在
- `40901`（409）/ `40901`（409）/ `40901`（409）/ `40901`（409）/ `40901`（409）
- `40006`（400）/ `40003`（400）/ `40004`（400）/ `40006`（400）/ `40006`（400）
- `40402`（404）/ `50203`（502）/ `50201`（502）/ `50201`（502）/ `50201`（502）

### 元数据预检

`POST /api/rustup/metadata-check`（实现：`crates/cratestack-rustup/src/metadata_check.rs`）在真正建任务前并发探测所有候选代理并逐条返回 manifest 可用性，只读上游、不写缓存、不改快照。请求体与创建任务的前四个字段同构：`{channel, version, proxySelectionMode, proxyRepositoryIds}`；`version` 与 `channel` 取第一个非空值（都空返回 `40003`，400），随后按 `normalize_version` 归一、`parse_identity` 解析，再 `manifest_path_for` 得到相对路径。

代理集合与创建任务完全一致（AUTO 取 `rustup` 仓库的 `RUSTUP_DIST` 有效端点，INCLUDE 按提交顺序去重并逐条校验存在、启用、含 rustup 协议、有 dist 地址），因此预检结果的顺序就是实际拉取顺序。

响应 `RustupMetadataCheckView`：`requestedVersion, manifestPath, proxySelectionMode, anySuccess, items, serverTime`。`items` 每项为 `RustupMetadataCheckItemView`：`proxyRepositoryId, proxyCode, upstreamRoot, manifestUrl, success, statusCode, elapsedMillis, version, releaseDate, fileCount, matrixEntryCount, message`。

- 单个代理失败不影响其余代理，`success = false` 并填 `statusCode`（上游 HTTP 状态码，类型为无符号整数，直接取自 `reqwest::StatusCode::as_u16()`，未拿到响应时为 `null`）与 `message`（`{稳定错误码}: {文案}`）。预检不复用 `ProxyFetcher`（它把非 2xx 统一折成文案），而是自己构造 `reqwest::Client` 读取结构化状态码：`404` 映射 `40402`，其余非 2xx 映射 `50203`；连接失败、超时等拿不到响应的情况 `statusCode = null`，错误码与文案仍按同样格式返回。
- 各候选代理并发探测，`items` 仍按代理集合顺序返回（AUTO 取有效端点顺序、INCLUDE 取提交顺序）。单个探测的总时长由端点 `response_timeout_ms` 与 `read_timeout_ms` 的较小值约束（默认 30000 毫秒），该端点不叠加 `server.request_timeout_ms`，避免候选代理较多时串行超时累加导致整次预检返回 `408` + `40801`。
- `anySuccess` 表示是否至少有一个代理可用；全部失败时仍返回 200，由调用方决定是否继续。
- 需要在线 rustup 能力（`40002`，400），与创建任务一致。

错误码：

- `40003`（400）：版本为空、字符集不在 `[0-9A-Za-z._+-]` 内，或形态不属于滚动 channel / 日期化 channel / 精确版本（规则唯一实现在 `crates/cratestack-rustup/src/version.rs`）
- `40006`（400）/ `40003`（400）/ `40004`（400）
- `40002`（400）：部署模式禁止在线 rustup

## RustupCacheController

基址：`/api/rustup/cache`

管理 rustup 缓存统一视图：合并 `proxy_cache_entry`（命名空间 `4` dist、`5` update、`6` manifest）、已下载的快照包文件（`rustup_package_file.status = 3`）与本地 `rustup/dist-cache/dist` 下的 manifest 文件，按规范化 `storage_path` 去重（优先级：快照包文件 > 代理缓存 > 本地 manifest）。实现见 `crates/cratestack-rustup/src/cache_service.rs` 与 `crates/cratestack-rustup/src/cache_discovery.rs`。

### 列表

`GET /api/rustup/cache?snapshotId=&keyword=&namespace=&proxyRepositoryId=&source=&version=&platform=&component=&fileType=&page=1&size=20`

- `namespace` 只接受 rustup 三个命名空间，其他值返回 `40003`（400）；`source` 取 `1` 代理缓存、`2` 快照包文件、`3` 本地 manifest，其他值返回 `40008`（400）；`fileType` 取 `1` manifest、`2` checksum、`3` archive、`4` executable、`5` other，其他值返回 `40008`（400）。
- `keyword` 匹配 `cache_key`、`storage_path`、摘要、文件名、包名、版本、组件类型、宿主/目标 triple 与来源代理字段（子串，大小写不敏感）。
- `version` 匹配包版本或文件名子串；`platform` 精确匹配 `hostTriple` 或 `targetTriple`；`component` 匹配包名子串或组件类型精确值。
- `snapshotId` 指定时只保留属于该快照的缓存条目（通过快照的 `rustup_package_file` 的 `storage_path` 与缓存条目关联；`storage_path` 为空时按 `upstream_url` 推导客户端缓存路径 `rustup/dist-cache/{dist_cache_path}`），用于从快照维度查看包括客户端直拉在内的已缓存文件。
- 按 `last_access_at DESC, id DESC, source DESC, storage_path ASC` 排序；`size` 默认 20、上限 200。
- 响应 `RustupCachePageView`：`{page: {items, page, size, total, hasNext}, summary: {totalEntries, totalBytes}}`，`summary` 统计的是**合并去重后的全部** rustup 缓存条目（不受关键字/语义筛选影响；指定 `snapshotId` 时统计该快照关联的条目）。
- 条目视图 `RustupCacheEntryView`：`id, source, sourceLabel, namespace, namespaceLabel, cacheKey, storagePath, sizeBytes, sha256, contentType, state, stateLabel, sourceProxyRepositoryId, sourceProxyCode, sourceUpstreamRoot, packageName, packageVersion, componentKind, hostTriple, targetTriple, fileName, fileType, fileTypeLabel, downloadUrl, pullUrl, lastAccessAt, expiresAt, fetchedAt`。`sourceLabel` 取 `proxy_cache` / `snapshot_file` / `local_manifest`；`stateLabel` 取 `ready` / `stale` / `revalidating` / `invalid`。本地 manifest 条目 `id = 0`、`namespace = 6`；快照包文件条目 `source = 2`、`namespace = 4`，`packageVersion` 取所属快照版本。

### 下载

- `GET /api/rustup/cache/entries/{source}/{id}/download`：`source = 1` 按 `proxy_cache_entry.id` 下载 rustup 命名空间条目；`source = 2` 按已下载的 `rustup_package_file.id` 下载。直接返回二进制流，支持 `Content-Length` / `ETag` / `Last-Modified` 与 `Range` 续传；条目不存在、尚未下载完成或文件缺失返回 `40402`（404），不支持的来源返回 `40008`（400）。
- `GET /api/rustup/cache/manifests/download?path={dist 相对路径}`：下载本地 `dist` 目录下的 `.toml` manifest（例如 `path=channel-rust-stable.toml`），校验路径无 `..`、空段、反斜杠且扩展名为 `.toml` 后读取，ETag 由文件 SHA-256 计算；文件缺失或路径非法返回 `40402`（404）。

### 发现与拉取

`GET /api/rustup/cache/discovery?snapshotId=&keyword=&version=&platform=&component=&fileType=&cached=&page=1&size=20`

- 解析本地已缓存 manifest（扫描 `rustup/dist-cache/dist`，排除 `client-manifests` 目录），返回清单声明的全部文件条目；无需先创建同步任务即可检索并拉取。未缓存任何 manifest 时返回空列表。同一缓存文件被多个 manifest 声明时，按精确版本 > 滚动 channel > 日期化 channel 的优先级选择来源（与快照列表扫描共用 `crates/cratestack-rustup/src/path.rs` 的 `manifest_identity_priority`）。
- `snapshotId` 指定时改为以该快照的 `rustup_package_file` 作为发现数据源（不依赖本地 manifest 扫描），返回该快照声明的文件与缓存命中信息；缓存命中同时识别 `storage_path` 记录与按 `upstream_url` 推导的客户端缓存路径，命中 `proxy_cache_entry` 时 `cacheSource = 2` 并返回对应 `cacheEntryId`。同时给出 `snapshotId` 与 `keyword` 等筛选时先按快照数据源再应用筛选。
- 响应 `RustupCacheDiscoveryPageView`：`{page: {items, page, size, total, hasNext}, summary: {totalEntries, cachedEntries, cachedBytes}}`，`summary` 统计筛选前的全部数据源文件（指定 `snapshotId` 时为该快照的全部快照包文件）。
- 条目视图 `RustupCacheDiscoveryEntryView`：`manifestStoragePath, manifestVersion, releaseDate, packageName, componentKind, hostTriple, targetTriple, fileName, upstreamUrl, sha256, sizeBytes, available, fileType, fileTypeLabel, cached, cachedSizeBytes, storagePath, cacheSource, cacheEntryId, downloadUrl, pullUrl`。
- `cached = true` 表示本地目标文件已存在；命中缓存条目时 `cacheSource` / `cacheEntryId` 回填并令 `downloadUrl` 指向缓存下载端点，否则 `downloadUrl` 与 `pullUrl` 相同，均为原始协议拉取路径 `/api/rustup/dist/{相对路径}`。
- 筛选：`version` 匹配 `manifestVersion` 子串；`platform` 精确匹配 `hostTriple` 或 `targetTriple`；`component` 匹配包名子串或组件类型；`cached` 布尔筛选是否命中本地。
- 服务端拉取：`POST /api/rustup/cache/pull`，请求体 `PullRustupCacheRequest` 见「快照补拉与缓存补齐」，按 `snapshotId` 当前范围或 `fileIds` / 语义筛选补齐缺失缓存，返回新建的 `RustupSyncTaskView`。该端点不直接复制文件，而是创建 rustup 同步任务执行下载与校验；已校验缓存不会重复下载。

### 裁剪

`POST /api/rustup/cache/trim`（用 POST 而非带 body 的 DELETE，因为 axum 的 `delete` 不解析请求体）

请求体 `TrimRustupCacheRequest`：`{entryIds, proxyRepositoryId, namespace, before, dryRun}`。

- 裁剪只作用于 `proxy_cache_entry`（统一视图中的 `source = 1` 条目），快照包文件与本地 manifest 不参与裁剪；前端对非代理来源条目禁用勾选。
- 传 `entryIds` 时按 `proxy_cache_entry.id` 精确删除（同样限定 rustup 三个命名空间），单次上限 500 条。
- 不传 `entryIds` 时要求 `proxyRepositoryId`、`namespace`、`before` 至少一个，否则 `40008`（400）；`before` 按 `fetched_at` 过滤；命中超过 500 条返回 `40008`（400）并提示缩小范围。
- `dryRun = true` 不删除任何文件，但返回**真实计划统计**：按扫描结果逐条套用下面的安全判据，`matchedEntries` 为命中总数、`deletedEntries` 为将删除条数、`retainedEntries` 为将保留条数、`bytesFreed` 为将释放的字节数；`deletedEntries` 在 `dryRun` 下不代表已删除。判定逻辑由 `crates/cratestack-rustup/src/cache_service.rs` 的 `classify_trim_entries` 统一提供，`dryRun` 与真删走同一份判据，因此计划值与实际执行值一致。
- 删除复用 `ProxyCacheCleanupService::trim_entries` 的安全判据：正在下载的路径（`active_paths`）、rustup 引导目录 `rustup/update-cache/dist`、仍被快照引用的文件都不删，只计入 `retainedEntries`。

响应 `TrimRustupCacheView`：`{matchedEntries, deletedEntries, retainedEntries, bytesFreed, dryRun}`。

错误码：

- `40008`（400）：未指定任何筛选条件、命中数超过单次上限、来源或文件类型非法
- `40003`（400）：命名空间不属于 rustup
- `40402`（404）：缓存条目或文件不存在、快照文件尚未下载完成
- `40901`（409）：快照未完成或当前范围没有需要补齐的文件
- `40901`（409）：同一快照已有活动同步任务
- `50001`（500）：数据库不可用或查询失败

## OpenAPI 文档与 Swagger UI

### 端点

| 方法 | 路径 | 鉴权 | 说明 |
| --- | --- | --- | --- |
| GET | `/api/openapi.json` | 只读（需登录） | OpenAPI 3.1 文档（JSON） |
| GET | `/swagger-ui` | 匿名 | Swagger UI 首页 |
| GET | `/swagger-ui/` | 匿名 | 同上（带尾斜杠） |
| GET | `/swagger-ui/{*path}` | 匿名 | Swagger UI 静态资源（JS、CSS、字体） |

`/swagger-ui*` 属于界面资源，由 `crates/cratestack-api/src/auth.rs` 的 `is_web_ui` 判定为非 `/api` 路径，
因此与前端静态资源一样匿名可访问；`/api/openapi.json` 仍在 `/api` 前缀下，按四级访问级别校验，
未登录时返回 `401`，登录后任意级别都可读（GET 只需 `VIEWER`）。文档本身不含敏感数据；
「Try it out」时由使用者自行在请求头填入管理端会话 Cookie 或 Cargo 发布令牌。

Swagger UI 首页用**相对路径**引用 `swagger-ui.css`、`swagger-ui-bundle.js` 等资源，必须带尾斜杠
访问 `/swagger-ui/`；访问无斜杠的 `/swagger-ui` 时资源会解析到站点根目录并全部 404，表现为白屏。

### Web 管理端入口

Web 管理端的「系统 → 接口文档」（路由 `/system/api-docs`，`meta.level = 1`）提供两个标签页，
数据全部来自本机后端，不依赖任何外网 CDN，因此在纯内网环境同样可用：

| 标签页 | 数据来源 | 说明 |
| --- | --- | --- |
| 端点列表 | `GET /api/openapi.json` | 原生渲染 133 条路径（163 个操作）、22 个分组与 130 个组件 schema，支持按分组与关键字过滤；点击行打开抽屉查看参数、请求体与响应字段 |
| Swagger UI | `GET /swagger-ui/` | 以同源 `iframe` 内嵌后端自带的 Swagger UI 5.32.6（资源随二进制内嵌），可直接「Try it out」 |

页面顶部另提供「打开 Swagger UI」「打开 JSON」与「复制文档地址」三个入口，便于把
`/api/openapi.json` 直接贴进 Postman、Apifox 等工具导入。

### 管理界面随二进制分发

Web 管理端的构建产物在**编译期**打进 `cratestack-server`（`crates/cratestack-api/build.rs` 遍历 `web/dist`
生成 `include_bytes!` 资源表，`crates/cratestack-api/src/web_assets.rs` 负责路由与缓存头），
因此一个可执行文件即可同时提供管理界面、Swagger UI 与全部接口，不需要额外的静态服务器：

| 请求 | 响应 |
| --- | --- |
| `GET /` | `index.html`，`Content-Type: text/html; charset=utf-8`，`Cache-Control: no-cache` |
| `GET /assets/**` | 带内容哈希的前端资源，`Cache-Control: public, max-age=31536000, immutable` |
| `GET /{前端路由}` | 单页应用回退到 `index.html`（如 `/system/api-docs`） |
| `GET /api/**` 未命中 | 不回退，仍返回统一 JSON 404（`40403`） |
| `GET /swagger-ui/**` 未命中 | 不回退，返回 404 |

静态资源带强 `ETag`（内容 SHA-256），`If-None-Match` 命中时返回 `304`。回退规则见
`web_assets::fallback_allowed`：首段为 `api` 或 `swagger-ui`、或最后一段带扩展名（如失效的
`/assets/x.js`）时不回退，避免浏览器把 HTML 当脚本解析、或把接口 404 变成 HTML。

`web/dist` 不随仓库提交（`.gitignore` 已忽略）。**构建二进制前必须先构建前端**：
`npm run build --prefix web`，否则 `build.rs` 只打一条 `cargo:warning` 并生成空资源表，
二进制不含管理界面（接口与测试不受影响）。关闭内嵌用 `[server] embed_web = false`
（环境变量 `CRATESTACK_SERVER__EMBED_WEB=false`），此时不注册静态路由，根路径回到统一 JSON 404。

前端 `web/.env.production` 的 `VITE_APP_BASE_API` 是 `/api`，与后端同源同前缀，无需前缀改写。

访问链路要求：

- 开发态：`web/vite.config.ts` 的 `server.proxy` 除 `VITE_APP_BASE_API` 外还直通 `/swagger-ui` 与
  `/api`，三者都转发到 `VITE_APP_PROXY_TARGET`。缺少 `/swagger-ui` 时 Vite 的 SPA 回退会把它返回成
  `index.html`，页面表现为「Swagger UI 打不开」；缺少 `/api` 时 Swagger UI 虽然加载出来，但
  `swagger-initializer.js` 里写死的 `/api/openapi.json` 会拿到 `index.html`，界面提示文档加载失败。
- 生产态：反向代理把全部请求转发到后端即可，配置见
  [反向代理配置](../operations/reverse-proxy.md)。

前端静态资源一律**匿名可访问**（`crates/cratestack-api/src/auth.rs` 的 `is_web_ui` 把非 `/api` 路径视为
界面资源），否则认证开启后登录页本身会返回 401；`/api/**` 仍按四级访问级别校验。

### 文档来源

路径元数据与 axum 路由**同源声明**：每个 handler 用 `#[utoipa::path(...)]` 声明路径、方法、
`operationId`、参数、请求体与响应；路由模块在自己的 `routes()` 里用
`DocumentedRoutes::utoipa(routes!(...))` 把同一组 handler 同时注册到 axum 路由器与 OpenAPI
`Paths`，不存在第二份路径清单。`utoipa_axum::routes!` 生成的同路径多方法路由会合并为一个
`PathItem`。组件 schema 均由结构体派生（见下文「组件 schema」），代码是文档的唯一事实来源。

| 位置 | 职责 |
| --- | --- |
| `crates/cratestack-api/src/openapi/documented.rs` | `DocumentedRoutes` 桥接器：`utoipa(UtoipaMethodRouter)` 同时注册 axum 路由并收集 `(路径, PathItem)` 条目，`paths_from` 合并同路径条目 |
| `crates/cratestack-api/src/routes/*.rs` | 23 个路由模块的 handler 用 `#[utoipa::path]` 声明文档，`routes()` 用 `.utoipa(routes!(...))` 注册（共 133 条路径、163 个操作，含 `/api/health` 与 `/api/health/ready`） |
| `crates/cratestack-api/src/openapi/document.rs` | `document(paths)`：装配 `Info`、`Server`、`Tags`、两个安全方案与传入的路径 |
| `crates/cratestack-api/src/openapi/schema/mod.rs` | 组件注册：`components()` 对所有视图与请求 DTO 调用 `register::<T>()`（内部 `schema_from::<T>()` + `T::schemas()` 递归收集嵌套类型） |
| `crates/cratestack-api/src/openapi/responses.rs` | 类型化响应 marker：`ApiOk<T>`、`ApiPage<T>`、`ApiArray<T>`、`ApiNoData`、`ApiString`、`ApiListOrPage<T>`、`ApiJobResult<T>`、`Api*Binary`、`Cargo*`、`ApiHealth`、`ApiReadiness`，均实现 `IntoResponses` |
| `crates/cratestack-api/src/openapi/params.rs` | `Int32NoFormat`：保持旧文档中不带 `format` 的 32 位整数参数 schema |
| `crates/cratestack-api/src/openapi/multipart.rs` | multipart 与二进制请求体 schema：`MultipartFileBody`、`MultipartFilesBody`、`MultipartManifestBody`、`BinaryBody` |
| `crates/cratestack-api/src/openapi/support.rs` | 底层 schema、响应与参数构造 helper（如 `reference`、`obj`、`envelope`、`ok_page_of`、`file`、`cargo_json`），供 `responses.rs`、`params.rs`、`multipart.rs` 复用，路由 handler 不再直接调用 |
| `crates/cratestack-api/src/openapi/routes.rs` | `GET /api/openapi.json` 与 Swagger UI 静态资源 |

依赖 `utoipa`（启用 `macros` 与 `chrono` feature）的是 `cratestack-common`、`cratestack-infra`、`cratestack-cargo`、
`cratestack-rustup`、`cratestack-platform` 与 `crates/cratestack-api`：这些 crate 的对外视图与请求 DTO 在结构体上标
`#[derive(ToSchema)]`，改字段即改文档。`cratestack-platform` 的 21 个领域视图（`JobView`、
`RepositoryView`、`ProxyRepositoryView`、`AdminRoleView`、`ArtifactView`、`StorageUsageView`、
`WebhookDeliveryView` 等）同样由派生维护，不再存在手写构造器；只有没有对应 Rust 结构的
健康检查响应在 `openapi/responses.rs` 的 `ApiHealth` 与 `ApiReadiness` 内联手写。
`crates/cratestack-api` 还依赖 `utoipa-axum` 0.3，用 `routes!` 把 handler 注册转为 axum 路由与 `Paths`。

因此新增视图或请求 DTO 时，在定义处派生 `ToSchema` 并在 `components()` 里 `register::<T>()`；
路由请求体在 handler 的 `#[utoipa::path]` 里声明：必填 JSON 请求体写 `request_body = DTO 类型`，
可选 JSON 请求体写 `request_body(content = ref("#/components/schemas/DTO 类型"))`，multipart 或
二进制请求体写 `request_body(content = inline(...), description = "...", content_type = "...")`。
已验证的默认规则是 inline 默认 `required = true`、ref 默认 `required = false`。集成测试的 `$ref`
可解析性与可达性断言会兜底。取舍与替代方案见
[ADR 0008](../decisions/0008-task-openapi-and-test-scope.md) 与
[ADR 0011](../decisions/0011-openapi-utoipa-route-migration.md)。

文档对象在 `build_routes` 装配路由时由各模块 `into_parts()` 产生的条目经 `paths_from(entries)` 一次性构建，并以 `Arc` 随
`/api/openapi.json` 路由捕获持有，后续请求直接复用；由于没有进程级静态缓存，同一进程内
多次装配路由（例如集成测试各自建 `TestServer`）也不会互相污染。

### 分组（tags）

`document.rs` 中 `TAGS` 常量的顺序即 Swagger UI 的分组顺序，共 22 个：

`管理端`、`管理端角色`、`管理端用户`、`仓库`、`代理仓库`、`制品`、`任务`、`Cargo`、
`Cargo 代理`、`Cargo 用户`、`Cargo 仓库包`、`分片上传`、`本地扫描`、`rustup 代理`、
`rustup 通道`、`rustup 快照`、`rustup 同步`、`rustup 发布`、`rustup 仓库包`、`rustup 导出`、
`系统`、`Webhook`。

新增或修改路由时，`#[utoipa::path]` 的 `tag = "..."` 必须取上表之一；确实需要新分组时同步修改 `TAGS` 常量，
否则 Swagger UI 会多出一个无描述的默认分组。

### 安全方案

| 名称 | 类型 | 说明 |
| --- | --- | --- |
| `adminCookie` | API Key（cookie） | 管理端凭据：`POST /api/admin/session` 下发的会话 Cookie，名称默认 `cratestack_admin`（配置键 `admin.auth.cookie_name`） |
| `cargoToken` | API Key（header） | Cargo 发布令牌，请求头 `Authorization: <token>`，**不带** `Bearer` 前缀 |

两个方案只登记在 `components.securitySchemes`，不设全局 `security`：各端点所需的访问级别由
`crates/cratestack-api/src/auth.rs` 的 `required_level`（匿名 / 只读 / 运维 / 超级用户四级，见
[auth.md](auth.md)）与 `crates/cratestack-api/src/cargo_auth.rs` 的 `PUBLIC_PATTERNS` 决定，
文档不重复声明，避免与实现不一致。

### 响应描述约定

| 端点类别 | 文档中的响应 |
| --- | --- |
| 管理端 REST | `ApiOk<T>`、`ApiPage<T>`、`ApiArray<T>`、`ApiNoData`、`ApiString`、`ApiListOrPage<T>`、`ApiJobResult<T>`，即 `{code, message, requestId, timestamp, data}`；分页响应的 `items` 元素类型由泛型参数显式声明，元素视图因此可达 |
| 管理端错误 | `responses.rs` 的 marker 通过 `support::with_ok` 追加统一错误响应（同一外壳但 `data` 省略） |
| Cargo 协议 | `CargoRegistryConfig`、`CargoPublishResult`、`CargoSearchResult` 等 `Cargo*` marker，不套外壳 |
| Cargo 协议错误 | 同一 `Cargo*` marker 在 200 之外追加 `default` 响应，内容为 `{errors:[{detail}]}` |
| 文件下载 | `ApiCrateBinary`、`ApiArtifactBinary`、`ApiBuildArtifactBinary`、`ApiTaskArtifactBinary`、`ApiSingleVolumeTar`、`ApiCacheFileBinary`、`ApiOfflineBundleBinary`、`ApiOfflineZipBinary`、`ApiDistFileBinary`、`ApiManifestBinary`、`ApiUpdateFileBinary`、`ApiHintText`，`application/octet-stream` 二进制流或文本 |
| 文件上传 | `MultipartFileBody`、`MultipartFilesBody`、`MultipartManifestBody`（`multipart/form-data`）与 `BinaryBody`（`application/octet-stream`） |

`Api*` / `Cargo*` marker 均实现 `utoipa::IntoResponses`，内部复用 `support.rs` 的旧构造 helper，
确保响应体与迁移前的 OpenAPI JSON 逐字段一致。Cargo 协议 JSON 端点声明 200 + `default` 两条响应，
错误体只声明一次而不逐条重复；Cargo 协议的二进制下载端点只声明 200，它们不返回 JSON 错误体。

### 组件 schema

组件共 **130 个**，命名即 Rust 类型名（如 `RustupSyncTaskView`）。全部由结构体标
`#[derive(ToSchema)]` 派生，按名称去重后在 `components()` 里用 `register::<T>()` 注册；嵌套结构
（如 `CargoErrorDetail`、`CargoImportCompletenessReport`、`RustupMatrixEntryView`、`HostInfo`、
`LogFileEntry`）由 `T::schemas()` 递归收集，不需要单独登记。

来源覆盖 `cratestack-platform` 的 21 个领域视图（任务 `JobView`、仓库与代理、Admin、制品、仪表盘与
网络环境、存储用量、Webhook）、各域请求 DTO（Admin、Webhook、仓库与代理、Cargo 用户与导出、
分片上传、本地扫描、rustup 同步/导出/缓存/通道/仓库包），以及错误体、任务结果外壳、Cargo 版本、
rustup 快照/同步/导出/缓存、系统指标、存储用量与 Webhook。唯一保留的手写 schema 是没有对应 Rust
结构的 `/api/health` 与 `/api/health/ready` 响应体，它们内联在 `openapi/responses.rs` 的
`ApiHealth` 与 `ApiReadiness` 里，
不注册为组件。

需要内联展开的字段用 `#[schema(inline)]` 标记：泛型外壳 `PageResult<T>` 只能内联
（否则会生成 `PageResult_RustupSyncTaskFileView` 这类带类型参数的组件名），
`RustupSyncTaskLiveView.files` 即为此例。其余分页端点用 `ApiPage<T>`，由 `support::ok_page_of`
内联声明 `items` 的元素类型，保留统一的 `{items, page, size, total, hasNext}` 形状。

内部中间结构（如 `CargoRepositoryExportBundleResult`、`CargoRepositoryExportSelection`）不派生
`ToSchema`，也不注册为组件，避免出现无人引用的孤儿 schema。

引用不存在的 schema 会让 Swagger UI 显示断链。集成测试 `openapi_references_are_resolvable`
递归扫描全部 `$ref`，任何未注册的组件名都会让测试失败——新增引用前必须先注册 schema。
反向的约束由 `openapi_schemas_are_reachable_from_paths` 保证：从 `paths` 出发沿 `$ref`
做传递闭包，未被任何操作触达的组件同样会让测试失败。

### 测试覆盖

`crates/cratestack-api/tests/openapi.rs` 共 7 个用例，不依赖数据库：

| 用例 | 断言 |
| --- | --- |
| `openapi_document_exposes_all_paths` | `openapi = 3.1.0`、标题正确、路径数 = 133、操作数 = 163、schema 数 = 130、关键路径齐全、组件与安全方案存在 |
| `openapi_references_are_resolvable` | 全部 `$ref` 指向已注册 schema |
| `openapi_schemas_are_reachable_from_paths` | 全部已注册 schema 都能从 `paths` 沿 `$ref` 到达，不存在孤儿组件 |
| `openapi_document_has_tags_and_servers` | 标签数 = 22、`servers[0].url = /` |
| `swagger_ui_index_is_served` | `/swagger-ui` 返回 `text/html` 且含 `swagger-ui` |
| `swagger_ui_asset_is_served` | `/swagger-ui/swagger-initializer.js` 含 `/api/openapi.json` |
| `swagger_ui_unknown_asset_returns_404` | 未命中资源返回 404 |

### 依赖

| crate | 版本 | features | 说明 |
| --- | --- | --- | --- |
| `utoipa` | 6 | `default-features = false`, `macros` | OpenAPI 数据模型与构造器 |
| `utoipa-axum` | 0.3 | 默认 | `routes!` 生成 handler 路由与 `Paths`，供 `DocumentedRoutes::utoipa` 桥接 |
| `utoipa-swagger-ui` | 10.0.2 | `default-features = false`, `vendored` | Swagger UI 静态资源 |

`vendored` 必需：不启用时 build 脚本会在编译期联网下载 Swagger UI 发行包，离线构建会失败。
不能启用 `cache` feature（依赖 `dirs 7`，未进入离线 registry）。

`utoipa-swagger-ui` 10.0.2 **没有** `axum` feature，因此不能用 `From<SwaggerUi> for Router`，
必须在 `openapi/routes.rs` 里自行调用 `utoipa_swagger_ui::serve(path, Arc<Config>)` 并构造响应；
返回的 `SwaggerFile` 字段名是 `gzpipped`（三个 p），`gzpipped = true` 时必须补 `Content-Encoding: gzip`。

### 新增端点时必须做的事

1. 在 `crates/cratestack-api/src/routes/` 实现 handler，并在 handler 上写 `#[utoipa::path(...)]` 声明
   方法、`path`、`operationId`、`tag`、`summary`、`description`、参数、请求体与响应。路径参数与
   通配符照 axum 语法书写（如 `{registry_code}`、`{*index_path}`）。始终显式给出 `operationId`
   与中文描述，`utoipa` 不会自动推导业务语义。
2. 在该模块 `routes()` 里用 `.utoipa(routes!(handler...))` 同时注册路由与文档；同一路径的多个
   方法放进一次 `routes!` 调用，不同路径分别调用 `.utoipa(...)`。
3. 若响应或请求体引用了新的视图类型或 DTO：在定义处加 `#[derive(ToSchema)]`（嵌套类型同样派生，
   会被 `T::schemas()` 递归收集），再在 `openapi/schema/mod.rs` 的 `components()` 里用
   `register::<T>(builder, &mut nested)` 注册。响应从 `openapi/responses.rs` 选择或新增实现
   `IntoResponses` 的 marker，内部复用 `support.rs` 的构造 helper；只有确实没有对应 Rust 结构的
   响应（如健康检查）才允许内联手写 schema。

   请求体按上述规则声明：必填 JSON 用 `request_body = DTO 类型`，可选 JSON 用
   `request_body(content = ref("#/components/schemas/DTO 类型"))`，文件用 `multipart` 模块的类型。
   参数沿用旧契约：查询参数在路由文档里统一为 `Option<T>`（`required = false`），路径 id 为
   `i64`（`format: int64`），不带 `format` 的 32 位整数用 `inline(Option<Int32NoFormat>)`。

   分页响应用 `ApiPage<T>` 声明元素类型，任务查询用 `ApiJobResult<T>`。
4. 运行 `cargo test -p cratestack-api --offline --test openapi` 与
   `cargo clippy -p cratestack-api --all-targets --offline -- -D warnings`。
5. 有非显然实现约定时，在本文档对应域的小节补一段说明（端点表格不再维护）。

### 排障

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| Swagger UI 空白页 | 访问了无尾斜杠的 `/swagger-ui`，相对路径资源解析到站点根目录 | 改用 `/swagger-ui/`；生产反代同时转发 `/swagger-ui` |
| Swagger UI 空白页 | `/api/openapi.json` 返回非 200 或 JSON 解析失败 | `curl -s /api/openapi.json | head` 查看 |
| 页面出现 `Could not resolve reference` | 引用了未注册的 schema | 运行 `openapi_references_are_resolvable` 用例定位 |
| 静态资源 404 | 未启用 `vendored`，资源未内嵌 | 检查 `crates/cratestack-api/Cargo.toml` 的 features |
| 中文乱码 | 响应缺少 `Content-Type` 的 charset | 由 `serve` 返回的 `content_type` 决定，不要手写死 `application/json` |
## WebhookController

基址：`/api/webhooks`

六个端点均为管理端接口，`/api/webhooks/**` 属超级用户前缀，读写都要求 `SUPER_ADMIN`。

订阅对象字段：`id`、`name`、`url`、`secret`（响应中固定为 `********`）、`events`（int code 数组）、`enabled`、`description`、`createdAt`、`updatedAt`。
创建时 `secret` 长度必须为 16–256，`url` 必须是 http/https 绝对地址且全局唯一（重复返回 409 `40901`），`events` 非空且每项必须是已登记的事件类型 code（未知返回 400 `40003`）。

### 事件订阅与投递实现约定

实现位置：`crates/cratestack-platform/src/webhook/`（`model.rs` 枚举与 DTO、`sign.rs` 签名、`cache.rs` 启用订阅列表缓存、`service.rs` 入队与投递），管理端路由在 `crates/cratestack-api/src/routes/webhook.rs`，投递循环为 `crates/cratestack-api/src/background.rs` 的 `spawn_webhook_dispatch`（由 `BackgroundTasks` 统一管辖）。

- 事件只在业务成功后被写入 `webhook_delivery`：`PUT /api/cargo/{registry}/api/v1/crates/new` 成功发布、`yank`/`unyank`、owner 增删各产生一条记录；发布失败、认证失败、许可证被拒等失败路径不产生事件。
- 入队按订阅的 `events` 数组过滤，只对 `enabled = true` 的订阅写记录；启用订阅列表在进程内缓存（`WebhookSubscriptionCache`），订阅新增、修改、删除时立即失效，另设 30 秒兜底 TTL 覆盖多实例下其他实例的变更，命中缓存后不再全表查询。单条记录 `payload_json` 上限 65536 字节，超出则该事件构造失败并记 `warn`，不影响业务请求返回。
- 命中缓存的多个订阅一次性 `insert_many` 批量写入 `webhook_delivery`，不再逐条往返；批量写入失败只记 `warn` 并放弃该次入队，业务响应不受影响。启用订阅超过 500 条时按 `id` 升序截断，超出部分不接收事件并记 `warn`。
- 投递循环每 `[webhook] dispatch_delay_ms` 扫描一次，单轮至多抢占 32 条：以一条原子 `UPDATE ... RETURNING` 把 `status = PENDING` 且 `next_retry_at <= now`，或 `status = DELIVERING` 且租约为空或 `lease_expires_at < now` 的记录置为 `DELIVERING` 并写入租约 `lease_expires_at = now + timeout_ms + 30000ms`（PostgreSQL 子查询带 `FOR UPDATE SKIP LOCKED`，SQLite 用 `UPDATE ... WHERE id IN (SELECT ... LIMIT n)`）；同一轮内并发投递，并发上限 8，订阅端点一次 `is_in` 批量预取，不再逐条查表。单个请求结束用 `WHERE id = ? AND status = DELIVERING` 的条件更新落地，租约已失效的更新不生效并记 `warn`：成功置 `SUCCEEDED`；非 2xx 或请求异常时 `attempts + 1 >= max_attempts` 置 `FAILED`，否则回到 `PENDING` 且 `next_retry_at = now + min(retry_backoff_ms × 2^(attempts-1), 86400000)` 毫秒（指数退避，上限 24 小时）。
- 每次投递的请求头：`Content-Type: application/json`、`X-CrateStack-Event`（协议名，如 `crate.published`）、`X-CrateStack-Delivery`（记录 id）、`X-CrateStack-Timestamp`（Unix 秒）、`X-CrateStack-Signature: sha256=<hex>`，签名为 `HMAC-SHA256(secret, timestamp + "." + body)`，与 kellnr / GitHub 风格一致，接收端应按同样方式重算并做常量时间比较。
- 订阅被删除时在同一事务中删除其全部投递记录；订阅被停用时记录保留但置 `FAILED`（原因“订阅已停用”），恢复启用时这些记录在同一事务中恢复为 `PENDING`、`attempts` 清零并重新投递，其它永久失败记录不受影响。
- `[webhook] enabled = false` 只关闭投递循环，管理端接口与事件入队照常工作。

## SystemEnvironmentController
基址：`/api/system`
