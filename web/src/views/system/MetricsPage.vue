<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.runtime')"
        :title="t('system.metrics.title')"
        :description="t('system.metrics.description')"
      />
      <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('system.metrics.tabSelect')">
        <el-option v-for="tab in tabOptions" :key="tab.name" :label="tab.label" :value="tab.name" />
      </el-select>
      <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
        <el-tab-pane :label="t('system.metrics.tabOverview')" name="overview">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.metrics.overviewTitle') }}</h2>
              <p>{{ t('system.metrics.overviewHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-switch v-model="autoRefresh" :active-text="t('system.metrics.autoRefresh')" />
              <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
            </div>
          </div>
          <div class="result-block">
            <el-alert v-if="!metrics.available" type="info" :closable="false" show-icon class="mb-3">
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
            <p class="text-muted text-[13px] mt-3 mb-0">
              {{ t('system.metrics.footer', { sampled: metrics.sampledAt ? formatDateTime(metrics.sampledAt) : '-', loaded: lastLoadedAt || '-' }) }}
            </p>
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('system.metrics.tabRequests')" name="requests">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.metrics.requestsTitle') }}</h2>
              <p>{{ t('system.metrics.requestsDescription') }}</p>
            </div>
          </div>
          <el-descriptions :column="appStore.mobile ? 1 : 3" border class="result-block">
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
        </el-tab-pane>
        <el-tab-pane :label="t('system.metrics.tabCores')" name="cores">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.metrics.perCoreTitle') }}</h2>
              <p>{{ t('system.metrics.perCoreDescription') }}</p>
            </div>
          </div>
          <el-empty v-if="!metrics.cpu.perCoreUsagePercent.length" :description="t('system.metrics.noCoreData')" class="result-block" />
          <div v-else class="core-grid result-block">
            <div v-for="(usage, index) in metrics.cpu.perCoreUsagePercent" :key="index" class="core-item">
              <span class="core-label">CPU {{ index }}</span>
              <el-progress :percentage="Math.round(usage)" :status="usage >= 90 ? 'exception' : undefined" :stroke-width="12" />
            </div>
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('system.metrics.tabDisks')" name="disks">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.metrics.disksTitle') }}</h2>
              <p>{{ t('system.metrics.disksDescription') }}</p>
            </div>
          </div>
          <el-table v-if="metrics.disks.length" :data="metrics.disks" border stripe class="result-block">
            <el-table-column prop="mountPoint" :label="t('system.metrics.mountPoint')" min-width="160" />
            <el-table-column prop="name" :label="t('system.metrics.device')" min-width="130" />
            <el-table-column prop="fileSystem" :label="t('system.metrics.fileSystem')" min-width="100" />
            <el-table-column prop="kind" :label="t('system.metrics.kind')" width="90" />
            <el-table-column :label="t('system.metrics.totalCapacity')" min-width="100">
              <template #default="{ row }">{{ formatBytes(row.totalBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('system.metrics.used')" min-width="100">
              <template #default="{ row }">{{ formatBytes(row.usedBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('system.metrics.available')" min-width="100">
              <template #default="{ row }">{{ formatBytes(row.availableBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('system.metrics.usagePercent')" min-width="160">
              <template #default="{ row }">
                <el-progress
                  :percentage="Math.round(row.usagePercent)"
                  :status="row.usagePercent >= 90 ? 'exception' : row.usagePercent >= 75 ? 'warning' : undefined"
                  :stroke-width="12"
                />
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('system.metrics.noDisks')" class="result-block" />
        </el-tab-pane>
        <el-tab-pane :label="t('system.metrics.tabHost')" name="host">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.metrics.hostTitle') }}</h2>
              <p>{{ t('system.metrics.hostDescription') }}</p>
            </div>
          </div>
          <el-descriptions :column="appStore.mobile ? 1 : 3" border class="result-block">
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
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchSystemMetrics } from '@/api/system';
import type { SystemMetricsResponse } from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatBytes, formatDateTime, orDash } from '@/utils/format';

defineOptions({ name: 'SystemMetricsPage' });

const { t } = useI18n();
const appStore = useAppStore();

const activeTab = ref('overview');
const loading = ref(false);
const autoRefresh = ref(true);
const lastLoadedAt = ref('');

const tabOptions = computed(() => [
  { name: 'overview', label: t('system.metrics.tabOverview') },
  { name: 'requests', label: t('system.metrics.tabRequests') },
  { name: 'cores', label: t('system.metrics.tabCores') },
  { name: 'disks', label: t('system.metrics.tabDisks') },
  { name: 'host', label: t('system.metrics.tabHost') }
]);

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

/** 自动刷新定时器：作用域销毁时由 useIntervalFn 自动清理。 */
const refreshTimer = useIntervalFn(() => {
  load().catch(() => undefined);
}, 5000, { immediate: false });

onMounted(() => {
  load();
  if (autoRefresh.value) {
    refreshTimer.resume();
  }
});

// autoRefresh 变化时启停定时器。
watch(autoRefresh, (enabled) => {
  if (enabled) {
    refreshTimer.resume();
  } else {
    refreshTimer.pause();
  }
});
</script>
