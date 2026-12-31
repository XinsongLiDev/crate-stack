# 存储布局

## 本文档回答什么

存储根下的目录结构、每类文件的归属与生命周期，以及本仓库统一的路径语义。

## 根与解析

- 根目录由配置 `storage.root` 指定，默认 `./data`。`LocalStorage::new` 在构造时把相对根按当前工作目录转成绝对路径，并调用 `path-clean 1.0.1` 的 `path_clean::clean()` 做纯词法归一（不访问文件系统）；Windows 下比较时先用 `dunce::simplified` 在路径可安全表达且不超过 260 字符时去掉 verbatim 前缀，`\\?\UNC\` 由 `simplify_platform_path` 策略归一为 `\\`，且大小写不敏感，避免同一目录的多种写法被误判为根目录外。
- 所有相对路径均相对于存储根解析：先由 `StorageRelativePath::from_path` 校验并归一为 `/` 分隔相对路径，再调用 `to_path(&root)` 按当前平台分隔符拼接并做词法归一。
- Windows 上相对路径的普通路径段在构造 `StorageRelativePath` 时统一转为小写（`normalize_platform_relative_path` / `normalize_platform_slash_path`），避免大小写不敏感文件系统出现同一文件多个缓存键/存储别名；非 Windows 保留原始大小写。代理缓存请求的 `cache_path` 与 `cache_key()` 在 Windows 上同样小写，但 `upstream_path` 与重写后的客户端 URL 始终保留上游原始大小写（rustup dist 用 `dist_relative_path` 生成 URL、`dist_cache_path` 生成缓存键）。
- Windows 实际文件系统访问统一经 `io_path`：简化后的绝对路径长度超过 `240` 时，盘符路径转为 `\\?\<盘符与路径>`，UNC 路径转为 `\\?\UNC\<服务器与共享>`；符号链接逃逸检查对 `io_path` 结果调用 `dunce::canonicalize`，再按平台大小写不敏感的分量比较（`path_is_within`）确认仍在根目录内。
- 数据库只保存归一后的 `/` 相对路径；在 Windows 上新增写入的缓存/存储路径即为小写，Linux 写入的历史记录按原大小写保留。
- 解析前先做跨平台路径段校验，再确认解析结果落在根目录内；出现绝对路径、`..` 段、符号链接逃逸或不合法的路径段时返回 `40003`（400）。
- 临时目录固定为 `<root>/tmp`，跨设备移动时先写 tmp 再原子重命名：rename 返回 `CrossesDevices` 时改为在目标目录内建唯一暂存名（`upload-staging-<pid>-<nanos>[-<序号>].tmp`）复制内容并 `sync_all`，再 rename 到目标并删除源临时文件，目标路径不会出现半成品。临时文件一律用 `create_new(true)` 创建（重名时追加序号重试，最多 32 次），绝不截断已有文件。
- 大小不一致返回 `50201`（502），SHA-256 不一致返回 `50201`（502），
  源文件不是普通文件返回 `40003`（400）。

## 目录结构

~~~text
data/
  cargo/
    hosted/{registry}/{crate}/{file}.crate    # 私有发布的 crate
    hosted/imports/                            # 从导入包落地的 crate
    index/{registry}/{index-path}              # sparse index 文件
    proxy-cache/{registry}/index/{index-path}  # 上游索引缓存
    proxy-cache/{registry}/crates/...          # 上游 crate 缓存
    {registry}/uploads/                        # 上传暂存
    {registry}/imports/                        # 导入落地
    {registry}/imports/staging/                # 导入暂存
    mirror/{registry}/                         # 全量镜像
  rustup/
    dist-cache/{dist-path}                     # dist 通道缓存
    update-cache/{update-path}                 # update 通道缓存
    uploads/                                   # 上传暂存
    imports/staging/                           # 快照导入暂存
  imports/{uuid}-{filename}                    # 通用导入暂存
  exports/{filename}                           # 导出产物（Cargo 多卷为 {prefix}-volume-{i}.zip，rustup 多卷为 {prefix}-volume-{i}.tar，均另配 {prefix}-manifest.json）
  import-inbox/                                # 本地扫描收件箱（可由 local_scan.import_inbox_root 覆盖）
    cargo-crates/                              # 待导入 .crate
    cargo-bundles/                             # 待导入 Cargo v2 离线包
    rustup-files/                              # 待导入 rustup 单文件
    rustup-snapshots/                          # 待导入 rustup 离线包（单卷 *.tar，或多卷的 *-manifest.json 加同前缀 *-volume-{i}.tar）
    processed/{yyyyMMdd}/                      # 导入成功归档
    failed/{yyyyMMdd}/                         # 导入失败归档
  tmp/                                         # 临时文件
    cargo-import/{uuid}/bundle.zip             # Cargo 单卷导入暂存（导入后删除）
    cargo-import/{uuid}/manifest.json          # Cargo 多卷导入清单（导入后删除）
    cargo-import/{uuid}/volume-{i}.zip         # Cargo 多卷导入分卷（导入后删除）
    cargo-pack-{uuid}/                         # Cargo 打包暂存（结束即删除）
    chunk-upload/{uploadId}/manifest.json      # 分片上传会话清单（format=cratestack-chunk-upload-session-v1、version=1、含 uploadedChunks 进度）
    chunk-upload/{uploadId}/chunks/{i}.part    # 分片文件（上传中为 {i}.part.tmp-{uuid}）
    chunk-upload/{uploadId}/bundle.zip         # 4 路并发合并后的离线包（导入后删除）
    rustup-multivolume-upload/{uploadId}/manifest.json   # rustup 多卷会话清单
    rustup-multivolume-upload/{uploadId}/selection.json  # rustup 多卷导入筛选条件（可选）
    rustup-multivolume-upload/{uploadId}/volumes/{i}.tar # rustup 多卷分卷（导入后删除）
    rustup-multivolume-upload/{uploadId}/volumes/{i}.tar.part        # 卷内分片（合并后删除）
    rustup-multivolume-upload/{uploadId}/volumes/{i}.tar.part.tmp-{uuid}  # 整卷或分片上传中的暂存名
~~~

## 路径规则

### Cargo sparse index 路径

由 crate 名称推导，规则固定：

| crate 名长度 | 路径 |
| --- | --- |
| 1 | `1/{name}` |
| 2 | `2/{name}` |
| 3 | `3/{首字符}/{name}` |
| ≥4 | `{name[0..2]}/{name[2..4]}/{name}` |

- 名称先 `trim` 再转小写；长度上限 64，字符集 `[A-Za-z0-9_-]`。
- 名称还必须通过统一的跨平台路径段校验：拒绝 Windows 保留设备名（`CON`、`NUL`、`COM1` 等，忽略大小写与扩展名）以及尾点/尾空格。
- 反向解析时路径必须与推导结果**完全一致**，否则返回 `40401`。
- 拒绝以 `..` 开头、包含 `/../` 或 `//` 的路径。

### 跨平台路径校验与文件名清洗

统一实现在 `crates/cratestack-common/src/path.rs`，Linux 与 Windows 使用同一套更严格的规则，保证 Linux 上生成的产物在 Windows 上仍可用：

| 函数 | 规则 |
| --- | --- |
| `validate_path_segment` | 拒绝空段、`.`、`..`、控制字符、Windows 非法字符（`<`、`>`、`:`、`"`、`/`、`\\`、竖线、`?`、`*`）、以点或空格结尾、Windows 保留设备名（`CON`/`PRN`/`AUX`/`NUL`/`CONIN$`/`CONOUT$`/`COM1`-`COM9`/`LPT1`-`LPT9`，大小写不敏感且忽略扩展名） |
| `validate_relative_path(&Path)` | 允许 `.` 段但拒绝绝对路径、`..`、非 UTF-8 与不合法的普通段；空路径视为非法 |
| `validate_relative_slash_path(&str)` | 严格校验 `/` 分隔相对路径，额外拒绝空段（`a//b`、前导或尾随 `/`）、`.`、`..` 与反斜杠 |
| `normalize_relative_slash_path(&str)` | 把反斜杠转 `/`，跳过空段与 `.`，拒绝 `..` 与不合法的路径段，返回 `/` 分隔路径 |
| `sanitize_file_name(raw, fallback)` | 把非法字符与控制字符替换为 `_`，按 UTF-8 字符边界截断到最多 255 字节，去掉结尾点与空格，保留设备名、`.`、`..` 前加 `_`，清洗后为空时回退到同样清洗过的 `fallback`（仍为空用 `file`） |
| `StorageRelativePath` | `relative-path 2.x` 的 `RelativePathBuf` 包装类型；`from_path(&Path)` 经 `validate_relative_path` 后用库规范化，`from_slash(&str)` 经 `normalize_relative_slash_path`；内部恒为 `/` 分隔相对路径，`to_path(root)` 按当前平台分隔符拼接，`as_str`/`into_string` 返回 `/` 路径 |

`sanitize_file_name` 的非法字符/控制字符替换、Windows 保留名识别与 255 字节截断由 `sanitize-filename 0.6.0`（`Options { windows: true, truncate: true, replacement: "_" }`）完成；本模块在调用前先为 `is_windows_reserved_device_name` 命中的名称（含库未识别的 `CONIN$` / `CONOUT$`）加 `_` 前缀以保留可读性，并在截断后再次去掉可能的尾部点/空格、处理保留名，保证输出满足 `validate_path_segment`。

`StorageRelativePath` 的通用相对路径解析与平台分隔符拼接由 `relative-path 2.x` 提供；绝对路径、`..`、Windows 保留设备名/非法字符等策略仍由本模块先校验，保证 Linux 与 Windows 行为一致。`LocalStorage::resolve` 已使用该类型生成目标路径，数据库与 API 的 `String`/`PathBuf` 字段签名保持不变。

各业务入口在解析/持久化前调用上述函数：Cargo 索引与 crate 名称、Cargo 离线包 zip 条目与文件名、rustup 代理路径与 bundle 条目、代理缓存请求与缓存键路径、local_scan 收件箱与存储对账、`LocalStorage::resolve`。错误码由调用方映射为既有稳定错误码（如 `40003`），不新增错误码。

### rustup dist 路径

保持上游 dist 的原始相对路径结构（`dist/{yyyy-mm-dd}/{component}-{version}-{host}.tar.xz` 等），
缓存目录前缀为 `rustup/dist-cache`；update 通道前缀为 `rustup/update-cache`。

- 上游 channel manifest 落在 `rustup/dist-cache/dist/channel-rust-{channel}.toml` 与 `rustup/dist-cache/dist/{yyyy-mm-dd}/channel-rust-{channel}.toml`。
- 代理的 dist 缓存键恒为 `dist/{rel}`，因此**只有 `rustup/dist-cache/dist/` 下的 manifest 才能被读取**。存储对账（`POST /api/local-scans/storage-reconcile`）只从该目录重建快照；放在 `rustup/dist-cache/` 其他层级（例如漏掉 `dist/` 的 `rustup/dist-cache/{yyyy-mm-dd}/channel-rust-{channel}.toml`）会被记为失败并提示规范路径，不会静默建出无法下载的快照。
- 重写后的客户端 manifest 落在同目录的 `client-manifests/` 下，校验文件为 `{fileName}.sha256`，内容格式 `{sha256}  {fileName}\n`。重写只改 `url` / `xz_url` / `zst_url` 三个键引号内的地址，且仅当该地址的 `path` 含 `dist` 路径段（以 `/dist/` 开头或中间含 `/dist/` 段）时才替换为 `{distServer}/dist/{cachePath}`；缩进、引号风格与行尾注释逐字节保留，其余地址与非地址字段（例如 `hash`）原样输出。实现见 `crates/cratestack-rustup/src/client_manifest.rs`。
- update 通道文件落在 `rustup/update-cache/{path}`，与上游相对路径一致。
- 同步任务开启 `includeRustup` 时，预缓存 update-root 目录结构：`rustup/update-cache/release-stable.toml`、`rustup/update-cache/archive/{rustup-version}/{triple}/rustup-init[.exe]` 与其 `.sha256`、`rustup/update-cache/dist/{triple}/rustup-init[.exe]` 与其 `.sha256`。这四类文件同时登记 artifact（`kind = 2`、`source = 3`），避免被孤儿回收。

## 生命周期

| 目录 | 清理策略 |
| --- | --- |
| `tmp/` | 保留 24 小时，定时清理 |
| `tmp/chunk-upload/` | 会话清单超过 `chunk_upload.session_ttl_ms`（默认 24 小时）未活动即整体删除 |
| `tmp/rustup-multivolume-upload/` | 同上，会话清单超过 `chunk_upload.session_ttl_ms` 未活动即整体删除；导入成功后立即删除 |
| `exports/` | 按 `export_retention.ttl_ms`（默认 7 天）整组清理，多卷 tar/zip 与其 `-manifest.json` 同删（分组锚点为文件名后缀 `-manifest.json`，被引用的 `fileName` 一并删除）；`max_total_bytes > 0` 时再按组从旧到新删除直到不超限，`.` 开头的临时文件不参与容量清理；写入前受 `export_capacity` 容量保护 |
| `imports/`、`rustup/imports/staging/`、`cargo/*/imports/staging/` | 按 `import_staging.ttl_ms`（默认 24 小时）清理超期普通文件 |
| `import-inbox/processed/`、`import-inbox/failed/` | 不自动清理，按需人工归档 |
| `cargo/*/uploads`、`rustup/uploads` | 分片会话过期后清理（默认 24 小时） |
| `rustup/dist-cache`、`rustup/update-cache` | dist 不可变缓存长期保留；manifest 与 update 按 TTL 与 SWR 淘汰，见 [../protocols/config.md](../protocols/config.md) |
| `cargo/proxy-cache` | 按 TTL 与容量淘汰，见 [../protocols/config.md](../protocols/config.md) |
| 制品本体 | 由元数据引用，删除时先删元数据再删文件，孤儿文件由存储对账任务回收 |

## 约束

- 文件写入必须先写 `tmp/`，校验 SHA-256 后再原子移动到目标位置。
- 路径一律使用 `/` 分隔（相对路径字符串），禁止写入 Windows 反斜杠；新代码在存储边界优先使用 `StorageRelativePath` 表达相对路径。
- 数据库只保存相对路径，禁止保存绝对路径。
- SHA-256 mtime 缓存同样以相对存储根的 `/` 路径作为持久化键；内存键附带存储根前缀，隔离同一进程内的多个存储实例。
- SHA-256 mtime 缓存过期清理按每批 500 条循环删除 `last_accessed_at` 早于 30 天截止点的记录，只失效被删除条目的进程内缓存键，不再清空整个内存缓存；命中缓存会按小时节流刷新 `last_accessed_at`，避免仍在使用的文件被当作过期记录清理。
- 删除文件必须先确认没有其他元数据引用同一 `storage_path`。
- 代理缓存清理删除文件前先取得路径独占删除权并等待活跃下载结束，下载端登记活跃路径时若同路径正在清理则等待；元数据删除按 `id/updated_at/last_access_at/state/size_bytes` 条件匹配，陈旧清理快照不会删掉并发刷新后的条目，只有条件删除成功后才移除文件。
- 同一内容按 SHA-256 去重时，只允许在 `artifact` 表登记一次（唯一索引 `uk_artifact_kind_sha256`）。
- 重型导出（Cargo 仓库包、rustup 单卷/多卷包）在写文件前必须取得 `ExportCapacityGuard` 租约：并发许可由 `export_capacity.max_concurrent_jobs` 限制，空间校验要求可用空间不小于 `预计字节数 × safety_factor + min_free_bytes + 已预留字节数`，不满足分别返回 `40902` 与 `40903`。

## Rust 侧落地

`cratestack-infra::storage::LocalStorage` 是唯一的本地文件存储实现，全部方法都是**阻塞 IO**，调用方必须包在 `tokio::task::spawn_blocking` 中。

| 方法 | 行为 |
| --- | --- |
| `LocalStorage::new(root, fsync)` | 构造句柄；`root` 与 `fsync` 来自 `storage.root` / `storage.fsync`；相对根按当前工作目录绝对化并经 `path_clean::clean` 归一 |
| `resolve(&Path)` | 用 `StorageRelativePath::from_path` 校验并归一相对路径，再 `to_path(root)` 拼接；绝对路径、`..` 段、不合法路径段、符号链接逃逸（`dunce::canonicalize`）返回 `40003` |
| `save(&Path, &mut dyn Read)` | 写入 `<root>/tmp` 临时文件后原子重命名，返回 `StoredObject` |
| `save_verified(rel, reader, size, sha256)` | 同上并校验期望大小与 SHA-256 |
| `save_file(rel, source)` | 复制本地普通文件，边拷贝边算摘要；源不是普通文件返回 `40003` |
| `save_file_verified(rel, source, known, sha256)` | 同上并校验期望摘要；`known` 给出已算好的 `FileDigest` 时复用，不再重复读源文件 |
| `exists(&Path)` / `remove(&Path)` | 判断存在、删除；删除不存在视为成功 |

`StoredObject { relative_path, size, sha256 }` 中 `sha256` 为小写十六进制，`relative_path` 为存储根下的相对路径（不保存绝对路径）。
`cratestack_infra::storage::storage_relative_slash_path(path, root)` 把绝对文件路径映射为存储根下的 `/` 相对路径（校验越界、非法段与非 UTF-8，失败返回 `None`）；`paths_equal(left, right)` 按平台语义比较两个路径（绝对化、`path_clean::clean` 后经 `simplify_platform_path` 简化：Windows 下 `dunce::simplified` 安全去 verbatim 前缀、`\\?\UNC\` 归一为 `\\` 并忽略大小写）。需要从 DB 读取 `storage_path` 或从磁盘路径回写数据库的模块都必须先经过这两个 helper 归一，不得直接拼接或保存原始绝对路径。
写入失败会删除临时文件，不留半成品。`fsync = true` 时在重命名前 `sync_all`（包括复用已知摘要的 `save_file_verified` 路径）；跨设备回退路径的暂存文件总在 rename 前 `sync_all`。`collect_files` / `collect_files_with_depth` 遍历失败时不静默丢弃：每个失败条目输出一条 `warn` 日志并跳过，最后再输出一条带 `skipped` 计数的 `warn` 汇总。

### 摘要与缓冲

`cratestack-infra::storage::digest` 是仓库内唯一的「读文件算摘要」实现，其余 crate 的
`file_digest` / `sha256_file` 一律委托到这里，不再各写一份循环：

| 接口 | 行为 |
| --- | --- |
| `digest_file(&Path) -> FileDigest` | 顺序读一遍，同时得到 `size` 与 `sha256` |
| `sha256_file(&Path) -> String` | 只取 `sha256` |
| `HashingWriter<W: Write>` | 包装写入器，边写边统计 `size` 与 `sha256`；`finish()` 交还内层写入器与统计结果，刷盘与 fsync 由调用方决定 |
| `copy_with_digest(reader, writer)` | 按 `DIGEST_BUFFER_SIZE`（1 MiB）搬运并算摘要，返回 `(writer, size, sha256)` |
| `copy_stream(reader, writer)` | 同上但不算摘要，用于「摘要已由调用方算好」的纯搬运 |

缓冲统一 `DIGEST_BUFFER_SIZE = 1 MiB`，`storage/mod.rs` 的写缓冲 `WRITE_BUFFER_SIZE` 取同一量级。
不用 `std::io::copy` 的默认 8 KiB 缓冲：大文件下系统调用次数会放大两个数量级。

`AppState::storage()` 暴露按配置构造的 `LocalStorage`，业务域禁止自行拼接存储路径。

## 占用统计

`GET /api/system/storage` 有两种口径：**文件系统实际使用**（Unix `statvfs` / Windows `GetDiskFreeSpaceExW`）与**数据库登记字节**（聚合 SQL）。默认走低 IO 路径 `mode = "fast"`，只做一次文件系统容量探测加一条聚合 SQL 加七个 `is_dir()` 判断，开销与 `data/` 规模无关，并按 `[storage].usage_cache_ttl_ms` 缓存快照；只有显式 `scan=true` 才递归遍历目录树得到真实字节（`mode = "scan"`）。

`cratestack-infra::storage::usage` 提供按目录树的真实占用统计，`cratestack-infra::storage::capacity::filesystem_space` 提供所在文件系统的容量读数；两者都是**阻塞 IO**，必须在 `spawn_blocking` 中调用。低 IO 模式只用到后者。

| 函数 | 行为 |
| --- | --- |
| `scan_directory(root, UsageLimits)` | 显式栈深度优先遍历，累加普通文件的 `metadata().len()`；不跟随符号链接（只计入 `skipped_count`）；预算为 `UsageLimits { max_entries: 200000, max_depth: 12 }`，超限置 `truncated` 并立即返回；目录不存在返回 `exists = false` 而不是报错 |
| `filesystem_space(dir) -> FilesystemSpace` | Unix 用 `libc::statvfs` 读取 `f_blocks / f_bfree / f_bavail / f_frsize`；Windows 用 `GetDiskFreeSpaceExW` 读取总容量、调用者可用容量与总剩余容量。两者都给出 `total_bytes`、`used_bytes`（总容量 − 空闲区块）与 `available_bytes`（当前进程可写入余量）；其他平台返回全 0 |

`ExportCapacityGuard::acquire` 内部复用 `filesystem_space` 的 `available_bytes` 做空间校验，导出前的容量判断与 `GET /api/system/storage` 的报告口径一致。

数据库侧的 `storage_bytes`（`distinct_storage_bytes`）只是登记值，与磁盘实际占用必然存在差异：未登记的孤儿文件、索引与清单、`tmp/` 暂存、日志目录都不会被统计。低 IO 模式把两者并列给出（且不臆造差额），深度扫描模式才额外给出 `unregisteredBytes = managedBytes − databaseBytes`。聚合 SQL 是 `cratestack-platform` 内的私有常量 `DIRECTORY_STORAGE_SQL`（`crates/cratestack-platform/src/storage_usage/mod.rs`，由同目录 `totals.rs` 使用，不对外导出）：内层沿用仪表盘的去重口径（同一 `storage_path` 取最大 `size_bytes`），外层用 `CASE` 按 `cargo/`、`rustup/`、`exports/`、`imports/`、`import-inbox/`、`tmp/` 前缀归并到一级目录；未匹配的路径只计入总量，不进入目录明细。字段口径见 `docs/protocols/api.md` 的「本地存储占用」一节。

### 路径规范化与结果缓存

`cratestack_platform::storage_usage` 在扫描前对三个入口路径（`storage.root`、收件箱、日志目录）各做一次 `absolutize`：优先 `dunce::canonicalize`，失败（目录未创建、权限不足）退回 `std::path::absolute`，两者都失败时原样保留。随后经 `cratestack_infra::simplify_platform_path` 统一平台形式：`dunce::simplified` 在安全且不超过 260 字符时去掉 `\\?\` 盘符前缀，`\\?\UNC\` 按策略归一为 `\\`。Windows 上以大小写不敏感方式比较路径前缀，避免已创建与未创建目录因路径形式不同被误判为根目录外。规范化后的根目录同时用于 `external` 判断与路径展示，因此响应里的 `storageRoot` 与 `entries[].path` 恒为绝对路径，符号链接配置也不会让根目录内的条目被误判为「根目录外」。

`StorageUsageCache` 是存储占用快照的进程内单条目缓存（内部是泛型 `SnapshotCache<StorageUsageView>`，记录 `Arc<StorageUsageView>` 与写入时刻），有效期来自 `[storage].usage_cache_ttl_ms`（默认 `60000`，`0` 表示禁用）。`AppState` 同时持有深度扫描缓存（`storage_usage_cache()`）与低 IO 缓存（`storage_usage_fast_cache()`），两个实例互不覆盖：低 IO 缓存避免每次轮询重复执行聚合 SQL 与 `statvfs`，深度缓存避免重复遍历磁盘。同一份 `[storage].usage_cache_ttl_ms` 还供仪表盘的 `storageBytes` 聚合使用——该字段对四张登记表 `UNION ALL` 后按 `storage_path` 去重求和，是全表扫描，因此 `AppState` 另外持有一个 `SnapshotCache<i64>`，三个实例互不覆盖。缓存与 `SearchCache` 同样按应用实例隔离，集成测试各自 schema 互不干扰。命中时返回上一次真实统计结果，`duration_ms` 与 `scanned_at` 保留原值（能看出这份数据是什么时候统计的），接口层命中时把 `cached` 置为 `true`、不再访问磁盘或数据库；`refresh=true` 触发重新统计并覆盖当前模式的缓存，`invalidate()` 供后续写入路径主动失效。
