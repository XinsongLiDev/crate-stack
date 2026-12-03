<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Runtime"
        title="运行监控"
        description="请求侧指标由中间件实时累加（60 秒滚动窗口），主机指标由后台按 sample_interval_ms 周期采样；快照不含本次请求。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-switch v-model="autoRefresh" active-text="自动刷新" />
      </PanelHeading>

      <el-alert v-if="!metrics.available" type="info" :closable="false" show-icon class="mb">
        主机指标不可用（sysinfo 初始化失败或当前平台受限），请求侧指标仍然有效。
      </el-alert>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">CPU 使用率</div>
          <div class="metric-value">{{ metrics.cpu.usagePercent.toFixed(1) }}%</div>
          <div class="metric-hint">{{ metrics.host.logicalCoreCount }} 逻辑核 / {{ metrics.host.physicalCoreCount ?? '-' }} 物理核</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">整机内存</div>
          <div class="metric-value">{{ formatBytes(metrics.memory.usedBytes) }}</div>
          <div class="metric-hint">共 {{ formatBytes(metrics.memory.totalBytes) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">系统负载（1 分钟）</div>
          <div class="metric-value">{{ metrics.load ? metrics.load.one.toFixed(2) : '-' }}</div>
          <div class="metric-hint">5 分钟 {{ metrics.load ? metrics.load.five.toFixed(2) : '-' }} / 15 分钟 {{ metrics.load ? metrics.load.fifteen.toFixed(2) : '-' }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">QPS</div>
          <div class="metric-value">{{ metrics.requests.qps.toFixed(2) }}</div>
          <div class="metric-hint">窗口 {{ metrics.requests.windowSeconds }} 秒内 {{ metrics.requests.windowRequests }} 次</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">窗口错误率</div>
          <div class="metric-value">{{ metrics.requests.windowErrorRatePercent.toFixed(2) }}%</div>
          <div class="metric-hint">{{ metrics.requests.windowErrors }} 次 4xx/5xx</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">平均耗时</div>
          <div class="metric-value">{{ metrics.requests.avgLatencyMs.toFixed(1) }} ms</div>
          <div class="metric-hint">峰值 {{ metrics.requests.maxLatencyMs.toFixed(1) }} ms</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">并发处理中</div>
          <div class="metric-value">{{ metrics.requests.inFlight }}</div>
          <div class="metric-hint">快照生成时在途请求数</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">进程运行时长</div>
          <div class="metric-value">{{ formatDuration(metrics.uptimeSeconds) }}</div>
          <div class="metric-hint">启动于 {{ formatDateTime(metrics.startedAt) }}</div>
        </div>
      </div>

      <p class="text-muted">最近采样 {{ metrics.sampledAt ? formatDateTime(metrics.sampledAt) : '-' }}；页面刷新于 {{ lastLoadedAt || '-' }}。</p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Requests" title="请求指标" description="窗口指标随 60 秒滑动过期，累计指标自进程启动起累加，重启后归零。" />
      <el-descriptions :column="3" border>
        <el-descriptions-item label="窗口请求数">{{ metrics.requests.windowRequests }}</el-descriptions-item>
        <el-descriptions-item label="窗口失败数">{{ metrics.requests.windowErrors }}</el-descriptions-item>
        <el-descriptions-item label="窗口错误率">{{ metrics.requests.windowErrorRatePercent.toFixed(2) }}%</el-descriptions-item>
        <el-descriptions-item label="累计请求数">{{ metrics.requests.totalRequests }}</el-descriptions-item>
        <el-descriptions-item label="累计失败数">{{ metrics.requests.totalErrors }}</el-descriptions-item>
        <el-descriptions-item label="累计错误率">{{ metrics.requests.totalErrorRatePercent.toFixed(2) }}%</el-descriptions-item>
        <el-descriptions-item label="客户端错误 4xx">{{ metrics.requests.clientErrors }}</el-descriptions-item>
        <el-descriptions-item label="服务端错误 5xx">{{ metrics.requests.serverErrors }}</el-descriptions-item>
        <el-descriptions-item label="最大耗时">{{ metrics.requests.maxLatencyMs.toFixed(1) }} ms</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="CPU" title="各核使用率" description="读数来自最近一次后台采样；sysinfo 的 CPU 使用率是两次采样的差值，进程启动首个周期为平均值。" />
      <p v-if="!metrics.cpu.perCoreUsagePercent.length" class="text-muted">当前没有可用的核心读数。</p>
      <div v-else class="core-grid">
        <div v-for="(usage, index) in metrics.cpu.perCoreUsagePercent" :key="index" class="core-item">
          <span class="core-label">CPU {{ index }}</span>
          <el-progress :percentage="Math.round(usage)" :status="usage >= 90 ? 'exception' : undefined" :stroke-width="12" />
        </div>
      </div>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Storage" title="磁盘容量" description="按挂载点全量枚举，容器内通常包含宿主机的全部挂载点；仅容量，不含 IOPS 与吞吐。" />
      <el-table :data="metrics.disks" stripe>
        <el-table-column prop="mountPoint" label="挂载点" min-width="180" />
        <el-table-column prop="name" label="设备" min-width="140" />
        <el-table-column prop="fileSystem" label="文件系统" min-width="110" />
        <el-table-column prop="kind" label="类型" width="100" />
        <el-table-column label="总容量" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.totalBytes) }}</template>
        </el-table-column>
        <el-table-column label="已用" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.usedBytes) }}</template>
        </el-table-column>
        <el-table-column label="可用" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.availableBytes) }}</template>
        </el-table-column>
        <el-table-column label="使用率" min-width="180">
          <template #default="{ row }">
            <el-progress
              :percentage="Math.round(row.usagePercent)"
              :status="row.usagePercent >= 90 ? 'exception' : row.usagePercent >= 75 ? 'warning' : undefined"
              :stroke-width="12"
            />
          </template>
        </el-table-column>
      </el-table>
      <p v-if="!metrics.disks.length" class="text-muted">未采集到磁盘信息。</p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Host" title="主机信息" description="系统侧静态信息，不随运行状态变化。" />
      <el-descriptions :column="3" border>
        <el-descriptions-item label="主机名">{{ orDash(metrics.host.hostName) }}</el-descriptions-item>
        <el-descriptions-item label="操作系统">{{ orDash(metrics.host.osName) }}</el-descriptions-item>
        <el-descriptions-item label="系统版本">{{ orDash(metrics.host.osVersion) }}</el-descriptions-item>
        <el-descriptions-item label="内核版本">{{ orDash(metrics.host.kernelVersion) }}</el-descriptions-item>
        <el-descriptions-item label="CPU 架构">{{ orDash(metrics.host.cpuArch) }}</el-descriptions-item>
        <el-descriptions-item label="平台标识">{{ orDash(metrics.platform) }}</el-descriptions-item>
        <el-descriptions-item label="整机已运行">{{ metrics.host.uptimeSeconds === null ? '-' : formatDuration(metrics.host.uptimeSeconds) }}</el-descriptions-item>
        <el-descriptions-item label="交换分区总量">{{ formatBytes(metrics.memory.swapTotalBytes) }}</el-descriptions-item>
        <el-descriptions-item label="交换分区已用">{{ formatBytes(metrics.memory.swapUsedBytes) }}</el-descriptions-item>
      </el-descriptions>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchSystemMetrics } from '@/api/system';
import type { SystemMetricsResponse } from '@/api/types';
import { formatBytes, formatDateTime, orDash } from '@/utils/format';

defineOptions({ name: 'SystemMetricsPage' });

const loading = ref(false);
const autoRefresh = ref(true);
const lastLoadedAt = ref('');

/** 空快照，避免渲染时读到 undefined。 */
function emptyMetrics(): SystemMetricsResponse {
  return {
    available: false,
    platform: '',
    sampledAt: null,
    startedAt: '',
    uptimeSeconds: 0,
    host: {
      hostName: null,
      osName: null,
      osVersion: null,
      kernelVersion: null,
      cpuArch: '',
      logicalCoreCount: 0,
      physicalCoreCount: null,
      uptimeSeconds: null
    },
    cpu: { usagePercent: 0, perCoreUsagePercent: [] },
    memory: {
      totalBytes: 0,
      usedBytes: 0,
      availableBytes: 0,
      swapTotalBytes: 0,
      swapUsedBytes: 0
    },
    load: null,
    disks: [],
    requests: {
      windowSeconds: 0,
      windowRequests: 0,
      qps: 0,
      windowErrors: 0,
      windowErrorRatePercent: 0,
      avgLatencyMs: 0,
      maxLatencyMs: 0,
      inFlight: 0,
      totalRequests: 0,
      totalErrors: 0,
      totalErrorRatePercent: 0,
      clientErrors: 0,
      serverErrors: 0
    }
  };
}

const metrics = reactive<SystemMetricsResponse>(emptyMetrics());

let timer: number | undefined;

/** 把秒数格式化为「3 天 4 小时 5 分」这类可读文本。 */
function formatDuration(totalSeconds: number): string {
  if (!Number.isFinite(totalSeconds) || totalSeconds <= 0) {
    return '-';
  }
  const seconds = Math.floor(totalSeconds);
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (days > 0) {
    return `${days} 天 ${hours} 小时`;
  }
  if (hours > 0) {
    return `${hours} 小时 ${minutes} 分`;
  }
  if (minutes > 0) {
    return `${minutes} 分 ${seconds % 60} 秒`;
  }
  return `${seconds} 秒`;
}

/** 拉取运行指标快照。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const data = await fetchSystemMetrics();
    Object.assign(metrics, data);
    lastLoadedAt.value = formatDateTime(new Date().toISOString());
  } finally {
    loading.value = false;
  }
}

/** 同步自动刷新定时器。 */
function syncTimer(): void {
  if (timer) {
    window.clearInterval(timer);
    timer = undefined;
  }
  if (autoRefresh.value) {
    timer = window.setInterval(() => {
      load().catch(() => undefined);
    }, 5000);
  }
}

onMounted(() => {
  load();
  syncTimer();
});

onBeforeUnmount(() => {
  if (timer) {
    window.clearInterval(timer);
    timer = undefined;
  }
});

watch(autoRefresh, syncTimer);
</script>

<style scoped lang="scss">
.mb {
  margin-bottom: 12px;
}

.text-muted {
  color: var(--el-text-color-secondary);
  font-size: 13px;
  margin: 10px 0 0;
}

.core-grid {
  display: grid;
  gap: 10px 18px;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
}

.core-item {
  display: flex;
  align-items: center;
  gap: 10px;
}

.core-label {
  min-width: 56px;
  color: var(--el-text-color-secondary);
  font-size: 13px;
}

.core-item :deep(.el-progress) {
  flex: 1;
}
</style>
