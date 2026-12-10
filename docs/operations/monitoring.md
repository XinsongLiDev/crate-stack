# 运行指标与监控

## 本文档回答什么

- `GET /api/system/metrics` 到底能拿到哪些指标，各项口径与单位是什么。
- 这些数字是怎么采出来的，多久刷新一次，为什么 CPU 使用率刚启动时不准。
- 怎么把它接进 Prometheus / Grafana 这类外部监控系统，以及已知边界。

## 接口

`GET /api/system/metrics`，返回统一响应包装，`data` 为 `SystemMetricsView`：

```bash
curl -s http://127.0.0.1:8080/api/system/metrics
```

字段级定义见 [../protocols/api.md](../protocols/api.md) 的 SystemEnvironmentController 一节，此处只讲口径与运维用法。

该路径与其他管理端路径一样受 `[admin.auth]` 保护：`admin.auth.enabled = true` 时需要 `Authorization: Bearer <token>`。

## 指标口径

### 请求侧（中间件实时累加）

由 `crates/rsp-api/src/metrics.rs` 的 `MetricsLayer` 统计，位于中间件链最外层，因此能覆盖：

- 正常业务响应；
- 未匹配路由的 404、方法不允许的 405；
- 认证拒绝的 401；
- 单请求超时（`server.request_timeout_ms`）产生的 408（错误码 `REQUEST_TIMEOUT`，不是 504）；
- panic 兜底产生的 500。

滚动窗口固定 60 秒（`WINDOW_SECONDS = 60`），按秒分桶，窗口滑动时淘汰过期桶，内存占用与请求量无关。

**本次调用自身不计入统计**：快照在响应发出之前生成，所以读接口返回的 `windowRequests` / `totalRequests` 是「不含本次」的值，只有 `inFlight` 包含本次。写探测脚本时如果想把这次请求也算进去，需要打两轮。

`qps` 在进程运行不足 60 秒时按实际运行秒数折算（`elapsed.clamp(1, 60)`），否则刚启动的服务会一直显示接近 0 的 QPS。

错误率分母是窗口内请求数，不是累计请求数；累计错误率用 `totalErrors / totalRequests`。

### 主机侧（后台周期采样）

由 `crates/rsp-infra/src/metrics.rs` 的 `HostSampler` 采集，用 `sysinfo` 0.40，只启用 `system` 与 `disk` 两个 feature。采样由 `spawn_metrics_sampler` 后台循环驱动，周期取 `[metrics] sample_interval_ms`，默认 5000 毫秒。

几个必须知道的点：

1. **接口不触发实时采集**。请求只读最近一次快照，`sampledAt` 就是那次采样的时间。若 `sampledAt` 长时间不前进，说明后台采样循环已停（进程正在关闭，或 `spawn_blocking` 线程池被长期占满）。
2. **CPU 使用率需要两次采样**。sysinfo 的 `global_cpu_usage()` 是自上次刷新以来的平均值，`MINIMUM_CPU_UPDATE_INTERVAL` 为 200 毫秒，所以配置校验强制 `sample_interval_ms >= 200`。进程启动时会同步采样一次（约 1 毫秒，实测 `new` + 首次 `sample` 合计 1~4 毫秒），这次采样的 CPU 读数是自进程启动以来的平均值，第二个采样周期起才是真实瞬时值。
3. **采样是阻塞调用**。读取 `/proc/meminfo`、枚举挂载点都会阻塞，因此必须放在 `tokio::task::spawn_blocking` 中（AGENTS.md 第 4 节）；周期越短，额外开销越明显。
4. **`memory` 是整机内存，不是进程内存**。进程内存看 `GET /api/system/memory`（RSS、虚拟内存、数据段、峰值）。
5. **`disks` 是按挂载点全量枚举的**。容器里通常能看到宿主机的全部挂载点；某次采样失败时 `disks` 为空数组而不是 null。
6. **`available = false` 表示 sysinfo 初始化失败**（极少数平台或受限容器），此时 `cpu` / `memory` / `host` 各数值为 0，`disks` 为空，请求侧指标仍然可用。

## 接入外部监控

本项目没有 `/metrics` Prometheus 抓取端点，也不引入 Prometheus / OpenTelemetry 依赖。需要长期存储或告警时，用外部采集器定时拉 `GET /api/system/metrics` 再转成自己的时序格式即可，例如：

```bash
# 用 jq 取出关键指标，交给采集器写入时序库
curl -s -H "Authorization: Bearer $RSP_ADMIN_TOKEN" \
  http://rsp.example.com/api/system/metrics \
  | jq '.data | {qps: .requests.qps, errorRate: .requests.windowErrorRatePercent, cpu: .cpu.usagePercent}'
```

采集间隔建议与 `sample_interval_ms` 同量级或更大（默认 5 秒）：主机读数本来就只有 5 秒粒度，更密的拉取只会重复拿到同一个快照。

## 与其他监控手段的分工

| 手段 | 回答什么问题 |
| --- | --- |
| `GET /api/health` | 进程活着吗（存活探针，无鉴权） |
| `GET /api/system/metrics` | 现在忙不忙、错得多不多、机器还有多少余量 |
| `GET /api/system/memory` | 进程自身内存是否异常增长（RSS、峰值、检索缓存条目数） |
| `GET /api/dashboard` | 仓库里有多少制品、占了多少字节（业务统计，不是磁盘用量） |
| 日志（`[logging]`） | 单个请求为什么失败（含 requestId，可关联错误响应） |

## 已知边界

- **没有历史留存**。接口只返回当前窗口与累计值，累计值在进程重启后归零；需要曲线必须自己落库。
- **累计计数是进程级的**，不是集群级的。多副本部署时每副本各算各的，需要按实例区分。
- **没有按路径维度的拆分**。当前只统计全局 QPS 与错误率；要定位「哪个接口慢」需要看访问日志里的 `latency_ms`。
- **磁盘指标只覆盖容量**，不包含 IOPS、吞吐、inode 使用率。
- **没有网络指标**。sysinfo 的 `network` feature 未启用（会显著增大依赖树）。
