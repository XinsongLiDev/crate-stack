# 存储布局

## 本文档回答什么

存储根下的目录结构、每类文件的归属与生命周期，以及迁移到 Rust 时必须保持的路径语义。

## 根与解析

- 根目录由配置 `storage.root` 指定，默认 `./data`。
- 所有相对路径均相对于存储根解析：`root.join(rel).normalize()`。
- 解析结果必须落在根目录内；出现 `..` 逃逸时返回 `STORAGE_PATH_INVALID`。
- 临时目录固定为 `<root>/tmp`，跨设备移动时先写 tmp 再原子重命名。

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
  exports/{filename}                           # 导出产物
  tmp/                                         # 临时文件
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
- 反向解析时路径必须与推导结果**完全一致**，否则返回 `CARGO_INDEX_PATH_MISMATCH`。
- 拒绝以 `..` 开头、包含 `/../` 或 `//` 的路径。

### rustup dist 路径

保持上游 dist 的原始相对路径结构（`dist/{yyyy-mm-dd}/{component}-{version}-{host}.tar.xz` 等），
缓存目录前缀为 `rustup/dist-cache`；update 通道前缀为 `rustup/update-cache`。

## 生命周期

| 目录 | 清理策略 |
| --- | --- |
| `tmp/` | 保留 24 小时，定时清理 |
| `exports/` | TTL 7 天，定时清理；受 `export-capacity` 容量保护 |
| `imports/` 与 `*/imports/staging/` | TTL 24 小时 |
| `cargo/*/uploads`、`rustup/uploads` | 分片会话过期后清理（默认 24 小时） |
| `cargo/proxy-cache` | 按 TTL 与容量淘汰，见 [../protocols/config.md](../protocols/config.md) |
| 制品本体 | 由元数据引用，删除时先删元数据再删文件，孤儿文件由存储对账任务回收 |

## 约束

- 文件写入必须先写 `tmp/`，校验 SHA-256 后再原子移动到目标位置。
- 路径一律使用 `/` 分隔（相对路径字符串），禁止写入 Windows 反斜杠。
- 数据库只保存相对路径，禁止保存绝对路径。
- 删除文件必须先确认没有其他元数据引用同一 `storage_path`。
- 同一内容按 SHA-256 去重时，只允许在 `artifact` 表登记一次（唯一索引 `uk_artifact_kind_sha256`）。
