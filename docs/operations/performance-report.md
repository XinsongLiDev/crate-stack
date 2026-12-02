# 大样本导入导出性能与 RSS 实测报告

## 本文档回答什么

本报告记录在 2026-12-02 对 Cargo 仓库大样本导入、导出、打包链路的实测结果，回答三个问题：批量流式化改造后服务端 RSS 是否会随样本规模失控、单次导入导出耗时是否可接受、短时空闲后 RSS 是否回落。报告同时给出可复现的测试口径与后续压测建议。

## 测试环境

| 项目 | 取值 |
| --- | --- |
| 被测程序 | `target/release/rsp-server`（2026-12-02 20:07 编译，包含导入导出优化批次 1–3） |
| 数据库 | SQLite，独立实例 `target/e2e-test/batch4-run/rsp.db` |
| 监听地址 | `127.0.0.1:18082` |
| 关键配置 | `RSP_SERVER__REQUEST_TIMEOUT_MS=0`、`RSP_DEPLOYMENT__MODE=intranet`、`RSP_LOGGING__FORMAT=json`、`RSP_LOGGING__FILE_ENABLED=false` |
| 分配器 | 系统默认分配器（未启用外置 jemalloc / mimalloc） |
| 宿主机 | 22 核，30 GiB 内存，磁盘可用约 498 GiB |
| RSS 采样 | 每 0.2–0.5 秒调用 `GET /api/system/memory` 读取 `rssBytes` 与 `peakRssBytes`，Linux 下来自 `/proc/self/status` 的 VmRSS / VmHWM |

测试用的 `.crate` 由本地脚本生成：每个包包含 `Cargo.toml` 与伪随机填充的 `src/lib.rs`，按 Cargo v2 格式写入 `manifest.json`、`checksums.sha256` 与 `crates/...` 条目，压缩方式为 Stored，保证传输字节数接近真实不可压缩载荷。客户端用 Python 构造 multipart 请求；RSS 数字只取服务端，不受客户端内存影响。

## 样本规模

| 样本 | crate 数 | 单包载荷 | 包大小 |
| --- | ---: | ---: | ---: |
| S1 | 200 | 512 KiB | 2,603,175 字节 |
| S2 | 1,000 | 256 KiB | 11,117,802 字节 |
| S3 | 5,000 | 64 KiB | 47,891,578 字节 |

另有一次打包实测：把 S1 的 200 个 `.crate` 以 multipart `files` 字段流式上传到 `POST /api/cargo-repositories/bulkpack/bundles/pack`，请求体 2,522,232 字节。

## 实测结果

### Cargo 仓库导入

| 样本 | 耗时 | 导入结果 | RSS 前 → 后 | 峰值 RSS |
| --- | ---: | --- | --- | ---: |
| S1（200） | 0.062 s | imported=200, skipped=0 | 23.5 → 28.1 MiB | 28.3 MiB |
| S2（1000） | 0.314 s | imported=1000, skipped=0 | 30.9 → 38.4 MiB | 38.4 MiB |
| S3（5000） | 1.846 s | imported=5000, skipped=0 | 44.9 → 65.4 MiB | 65.4 MiB |
| S3 重复导入 | 0.989 s | imported=0, skipped=5000 | 78.1 → 80.6 MiB | 80.6 MiB |

### Cargo 仓库导出

| 样本 | 耗时 | 响应字节数 | RSS 前 → 后 | 峰值 RSS |
| --- | ---: | ---: | --- | ---: |
| S1（200） | 0.070 s | 2,550,619 | 28.1 → 29.7 MiB | 29.7 MiB |
| S2（1000） | 0.164 s | 13,393,363 | 38.4 → 41.6 MiB | 41.6 MiB |
| S3（5000） | 0.456 s | 46,520,937 | 65.4 → 78.1 MiB | 78.1 MiB |

### 打包上传

200 个 `.crate` 共 2,522,232 字节流式上传并打包：耗时 0.049 s，RSS 29.6 → 29.7 MiB，采样峰值 33.1 MiB，响应为合法 ZIP（202 条目，首条目 `manifest.json`）。

### 空闲观察

- S1 导出后空闲 5 秒：RSS 31.1 MiB，峰值 31.1 MiB。
- S2 导出后空闲 8 秒：RSS 41.6 MiB，峰值 41.6 MiB。
- S3 重复导入后空闲 10 秒：RSS 80.5 MiB，峰值 80.5 MiB。

三次观察中 RSS 均未明显回落，与系统默认分配器不主动 trim/madvise 的行为一致；这段数据只能证明「短时空闲不回落」，不能替代 24 小时长稳压测。

## 结论

1. **没有观察到与样本规模成正比的无界内存增长。** 5,000 个 crate、约 46 MiB 导出包场景下服务端峰值 RSS 为 78.1 MiB，相对空载约 23 MiB 的增量主要来自元数据集合与索引，不是文件字节缓冲。
2. **流式化改造生效。** multipart 上传、导出下载、bundle 写盘均按固定缓冲（64 KiB 级别）推进；包体从 2.6 MiB 增至 47.9 MiB 时，RSS 增量没有同比增长。
3. **吞吐满足批量操作预期。** 5,000 crate 导入 1.85 s（约 2,700 crate/s），46.5 MiB 导出 0.46 s（约 102 MiB/s），200 文件上传打包 0.05 s。
4. **重复导入走跳过路径，内存稳定。** S3 第二次导入 5,000 个版本全部 skipped，耗时 0.99 s，RSS 仅增加约 2.5 MiB 后稳定。
5. **RSS 回落需要单独治理。** 短时空闲 RSS 基本保持峰值，不等同于泄漏；如需 RSS 回落，应按既有内存方案做 24 小时 soak 并评估分配器参数，而不是在导入导出链路上继续加缓冲。

## 复现方式

1. 生成样本：

   ```bash
   BATCH4_COUNT=5000 BATCH4_PAYLOAD_KB=64 python3 target/e2e-test/batch4_generate_huge.py
   ```

2. 启动独立 SQLite 服务（端口 18082，关闭请求超时，JSON 日志输出到 stdout）：

   ```bash
   bash target/e2e-test/start_batch4.sh
   ```

3. 采集导入 / 导出 / RSS：

   ```bash
   python3 target/e2e-test/batch4_measure_5000.py | tee target/e2e-test/batch4-measure-5000.log
   ```

生成与测量脚本位于 gitignored 的 `target/e2e-test/`，不入库；如需长期保留，可复制到 `tools/` 并补充文档。

## 后续建议

- 用 10,000+ crate 或更大单卷做一次 24 小时 soak，每 1 分钟采集 `/api/system/memory`，观察突发后 30 分钟 RSS 是否回落到峰值 60% 以下。
- 若确认 RSS 回落是部署硬要求，按 `docs/operations/packaging.md` 的平台矩阵评估分配器与系统回收参数；不要在应用层为「看起来回落」增加周期性强制 GC。
- 导出任务仍建议用于超大仓库：`POST /api/cargo-repositories/export-tasks` 与 `POST /api/rustup/export-tasks` 走后台队列，避免长请求受网关超时影响。
