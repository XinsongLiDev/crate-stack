<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.runtime')"
        :title="t('system.metrics.title')"
        :description="t('system.metrics.description')"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        <el-switch v-model="autoRefresh" :active-text="t('system.metrics.autoRefresh')" />
      </PanelHeading>

      <el-alert v-if="!metrics.available" type="info" :closable="false" show-icon class="mb">
        {{ t('system.metrics.hostUnavailable') }}
      </el-alert>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.cpuUsage') }}</div>
          <div class="metric-value">{{ metrics.cpu.usagePercent.toFixed(1) }}%</div>
          <div class="metric-hint">
            {{ t('system.metrics.coreHint', { logical: metrics.host.logicalCoreCount, physical: metrics.host.physicalCoreCount ?? '-' }) }}
          </div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.memory') }}</div>
          <div class="metric-value">{{ formatBytes(metrics.memory.usedBytes) }}</div>
          <div class="metric-hint">{{ t('system.metrics.memoryTotal', { total: formatBytes(metrics.memory.totalBytes) }) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.loadOneMinute') }}</div>
          <div class="metric-value">{{ metrics.load ? metrics.load.one.toFixed(2) : '-' }}</div>
          <div class="metric-hint">
            {{ t('system.metrics.loadHint', { five: metrics.load ? metrics.load.five.toFixed(2) : '-', fifteen: metrics.load ? metrics.load.fifteen.toFixed(2) : '-' }) }}
          </div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.qps') }}</div>
          <div class="metric-value">{{ metrics.requests.qps.toFixed(2) }}</div>
          <div class="metric-hint">
            {{ t('system.metrics.qpsHint', { seconds: metrics.requests.windowSeconds, count: metrics.requests.windowRequests }) }}
          </div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.windowErrorRate') }}</div>
          <div class="metric-value">{{ metrics.requests.windowErrorRatePercent.toFixed(2) }}%</div>
          <div class="metric-hint">{{ t('system.metrics.windowErrorHint', { count: metrics.requests.windowErrors }) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.avgLatency') }}</div>
          <div class="metric-value">{{ metrics.requests.avgLatencyMs.toFixed(1) }} ms</div>
          <div class="metric-hint">{{ t('system.metrics.maxLatencyHint', { value: metrics.requests.maxLatencyMs.toFixed(1) }) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.inFlight') }}</div>
          <div class="metric-value">{{ metrics.requests.inFlight }}</div>
          <div class="metric-hint">{{ t('system.metrics.inFlightHint') }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.metrics.uptime') }}</div>
          <div class="metric-value">{{ formatDuration(metrics.uptimeSeconds) }}</div>
          <div class="metric-hint">{{ t('system.metrics.startedAtHint', { time: formatDateTime(metrics.startedAt) }) }}</div>
        </div>
      </div>

      <p class="text-muted">
        {{ t('system.metrics.footer', { sampled: metrics.sampledAt ? formatDateTime(metrics.sampledAt) : '-', loaded: lastLoadedAt || '-' }) }}
      </p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.requests')"
        :title="t('system.metrics.requestsTitle')"
        :description="t('system.metrics.requestsDescription')"
      />
      <el-descriptions :column="3" border>
        <el-descriptions-item :label="t('system.metrics.windowRequests')">{{ metrics.requests.windowRequests }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.windowErrors')">{{ metrics.requests.windowErrors }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.windowErrorRate')">{{ metrics.requests.windowErrorRatePercent.toFixed(2) }}%</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.totalRequests')">{{ metrics.requests.totalRequests }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.totalErrors')">{{ metrics.requests.totalErrors }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.totalErrorRate')">{{ metrics.requests.totalErrorRatePercent.toFixed(2) }}%</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.clientErrors')">{{ metrics.requests.clientErrors }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.serverErrors')">{{ metrics.requests.serverErrors }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.maxLatency')">{{ metrics.requests.maxLatencyMs.toFixed(1) }} ms</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.cpu')"
        :title="t('system.metrics.perCoreTitle')"
        :description="t('system.metrics.perCoreDescription')"
      />
      <p v-if="!metrics.cpu.perCoreUsagePercent.length" class="text-muted">{{ t('system.metrics.noCoreData') }}</p>
      <div v-else class="core-grid">
        <div v-for="(usage, index) in metrics.cpu.perCoreUsagePercent" :key="index" class="core-item">
          <span class="core-label">CPU {{ index }}</span>
          <el-progress :percentage="Math.round(usage)" :status="usage >= 90 ? 'exception' : undefined" :stroke-width="12" />
        </div>
      </div>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.storage')"
        :title="t('system.metrics.disksTitle')"
        :description="t('system.metrics.disksDescription')"
      />
      <el-table :data="metrics.disks" stripe>
        <el-table-column prop="mountPoint" :label="t('system.metrics.mountPoint')" min-width="180" />
        <el-table-column prop="name" :label="t('system.metrics.device')" min-width="140" />
        <el-table-column prop="fileSystem" :label="t('system.metrics.fileSystem')" min-width="110" />
        <el-table-column prop="kind" :label="t('system.metrics.kind')" width="100" />
        <el-table-column :label="t('system.metrics.totalCapacity')" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.totalBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('system.metrics.used')" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.usedBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('system.metrics.available')" min-width="110">
          <template #default="{ row }">{{ formatBytes(row.availableBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('system.metrics.usagePercent')" min-width="180">
          <template #default="{ row }">
            <el-progress
              :percentage="Math.round(row.usagePercent)"
              :status="row.usagePercent >= 90 ? 'exception' : row.usagePercent >= 75 ? 'warning' : undefined"
              :stroke-width="12"
            />
          </template>
        </el-table-column>
      </el-table>
      <p v-if="!metrics.disks.length" class="text-muted">{{ t('system.metrics.noDisks') }}</p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.host')"
        :title="t('system.metrics.hostTitle')"
        :description="t('system.metrics.hostDescription')"
      />
      <el-descriptions :column="3" border>
        <el-descriptions-item :label="t('system.metrics.hostName')">{{ orDash(metrics.host.hostName) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.osName')">{{ orDash(metrics.host.osName) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.osVersion')">{{ orDash(metrics.host.osVersion) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.kernelVersion')">{{ orDash(metrics.host.kernelVersion) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.cpuArch')">{{ orDash(metrics.host.cpuArch) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.platform')">{{ orDash(metrics.platform) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.hostUptime')">{{ metrics.host.uptimeSeconds === null ? '-' : formatDuration(metrics.host.uptimeSeconds) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.swapTotal')">{{ formatBytes(metrics.memory.swapTotalBytes) }}</el-descriptions-item>
        <el-descriptions-item :label="t('system.metrics.swapUsed')">{{ formatBytes(metrics.memory.swapUsedBytes) }}</el-descriptions-item>
      </el-descriptions>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchSystemMetrics } from '@/api/system';
import type { SystemMetricsResponse } from '@/api/types';
import { formatBytes, formatDateTime, orDash } from '@/utils/format';

defineOptions({ name: 'SystemMetricsPage' });

const { t } = useI18n();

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
    return t('system.metrics.duration.daysHours', { days, hours });
  }
  if (hours > 0) {
    return t('system.metrics.duration.hoursMinutes', { hours, minutes });
  }
  if (minutes > 0) {
    return t('system.metrics.duration.minutesSeconds', { minutes, seconds: seconds % 60 });
  }
  return t('system.metrics.duration.seconds', { seconds });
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
