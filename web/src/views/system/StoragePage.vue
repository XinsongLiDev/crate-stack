<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.storage')"
        :title="t('system.storage.title')"
        :description="t('system.storage.description')"
      />
      <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('system.storage.tabSelect')">
        <el-option :label="t('system.storage.tabOverview')" value="overview" />
        <el-option :label="t('system.storage.tabDirs')" value="dirs" />
      </el-select>
      <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
        <el-tab-pane :label="t('system.storage.tabOverview')" name="overview">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.storage.overviewTitle') }}</h2>
              <p>{{ t('system.storage.overviewHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-switch v-model="autoRefresh" :active-text="t('system.storage.autoRefresh')" />
              <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
              <el-button :icon="'Aim'" :loading="loading" @click="deepScan">{{ t('system.storage.deepScan') }}</el-button>
            </div>
          </div>
          <div class="result-block">
            <el-alert v-if="usage.truncated" type="warning" :closable="false" show-icon class="mb-3">
              {{ t('system.storage.truncatedAlert') }}
            </el-alert>
            <div class="metric-grid">
              <div class="metric-card">
                <div class="metric-label">{{ t('system.storage.rootUsage') }}</div>
                <div class="metric-value">
                  {{ scanned ? formatBytes(usage.totalBytes) : t('system.storage.notScanned') }}
                </div>
                <div class="metric-hint">
                  <template v-if="scanned">{{ t('system.storage.managedHint', { bytes: formatBytes(usage.managedBytes) }) }}</template>
                  <template v-else>{{ t('system.storage.managedHintEmpty') }}</template>
                </div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.storage.fsUsed') }}</div>
                <div class="metric-value">{{ formatBytes(usage.filesystem.usedBytes) }}</div>
                <div class="metric-hint">
                  {{ t('system.storage.fsHint', { total: formatBytes(usage.filesystem.totalBytes), available: formatBytes(usage.filesystem.availableBytes) }) }}
                </div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.storage.dbBytes') }}</div>
                <div class="metric-value">{{ formatBytes(usage.databaseBytes) }}</div>
                <div class="metric-hint">{{ t('system.storage.dbBytesHint') }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.storage.unregistered') }}</div>
                <div class="metric-value">
                  {{ usage.unregisteredBytes === undefined ? t('system.storage.notScanned') : formatSignedBytes(usage.unregisteredBytes) }}
                </div>
                <div class="metric-hint">{{ t('system.storage.unregisteredHint') }}</div>
              </div>
            </div>
            <div class="section-bar mt-6">
              <div class="section-text">
                <h2>{{ t('system.storage.fsTitle') }}</h2>
                <p>{{ t('system.storage.fsDescription') }}</p>
              </div>
            </div>
            <el-progress
              :percentage="filesystemPercent"
              :status="filesystemPercent >= 90 ? 'exception' : filesystemPercent >= 75 ? 'warning' : undefined"
              :stroke-width="16"
            />
            <p class="text-muted text-[13px] mt-2.5 mb-0">
              {{ t('system.storage.fsSummary', { used: formatBytes(usage.filesystem.usedBytes), total: formatBytes(usage.filesystem.totalBytes), available: formatBytes(usage.filesystem.availableBytes) }) }}
            </p>
            <p class="text-muted text-[13px] mt-2.5 mb-0">
              <template v-if="usage.mode === 'fast'">
                {{ t('system.storage.modeFast', { duration: usage.durationMs }) }}
              </template>
              <template v-else-if="usage.cached">
                {{ t('system.storage.modeCached', { time: usage.scannedAt ? formatDateTime(usage.scannedAt) : '-', duration: usage.durationMs }) }}
              </template>
              <template v-else>
                {{ t('system.storage.modeScan', { duration: usage.durationMs, time: usage.scannedAt ? formatDateTime(usage.scannedAt) : '-' }) }}
              </template>
              {{ t('system.storage.storageRootPrefix') }}<code>{{ usage.storageRoot || '-' }}</code>{{ t('system.storage.storageRootSuffix') }}
              <template v-if="usage.mode === 'scan'">
                {{ t('system.storage.cacheNotePrefix') }}<code>storage.usage_cache_ttl_ms</code>{{ t('system.storage.cacheNoteSuffix') }}
              </template>
            </p>
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('system.storage.tabDirs')" name="dirs">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.storage.dirTitle') }}</h2>
              <p>
                <template v-if="scanned">{{ t('system.storage.dirDescriptionScanned') }}</template>
                <template v-else>{{ t('system.storage.dirDescriptionFast') }}</template>
              </p>
            </div>
          </div>
          <div class="result-block">
            <el-table v-if="usage.entries.length" :data="usage.entries" v-loading="loading" border>
              <el-table-column prop="key" :label="t('system.storage.colDirectory')" width="140">
                <template #default="{ row }">
                  <span class="mono">{{ row.key }}</span>
                  <el-tag v-if="row.external" size="small" type="info" class="tag-gap">{{ t('system.storage.outsideRoot') }}</el-tag>
                  <el-tag v-if="row.truncated" size="small" type="warning" class="tag-gap">{{ t('system.storage.truncatedTag') }}</el-tag>
                </template>
              </el-table-column>
              <el-table-column prop="path" :label="t('system.storage.colPath')" min-width="260" show-overflow-tooltip />
              <el-table-column :label="t('system.storage.colUsage')" width="120">
                <template #default="{ row }">
                  <template v-if="!row.exists">{{ t('system.storage.missing') }}</template>
                  <template v-else-if="row.scanned">{{ formatBytes(row.bytes) }}</template>
                  <template v-else>—</template>
                </template>
              </el-table-column>
              <el-table-column :label="t('system.storage.colDbBytes')" width="120">
                <template #default="{ row }">{{ formatBytes(row.databaseBytes) }}</template>
              </el-table-column>
              <el-table-column :label="t('system.storage.colFileCount')" width="110">
                <template #default="{ row }">
                  {{ row.fileCount }}<span v-if="!row.scanned" class="text-muted-inline">{{ t('system.storage.registeredSuffix') }}</span>
                </template>
              </el-table-column>
              <el-table-column :label="t('system.storage.colDirCount')" width="100">
                <template #default="{ row }">{{ row.scanned ? row.directoryCount : '—' }}</template>
              </el-table-column>
              <el-table-column :label="t('system.storage.colSkipped')" width="100">
                <template #default="{ row }">{{ row.skippedCount || '-' }}</template>
              </el-table-column>
            </el-table>
            <el-empty v-else :description="t('system.storage.empty')" />
          </div>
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
import { fetchStorageUsage } from '@/api/system';
import type { StorageUsageResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemStoragePage' });

const { t } = useI18n();

/** 自动刷新间隔：低 IO 模式开销恒定，但仍默认关闭。 */
const REFRESH_INTERVAL_MS = 60000;

const activeTab = ref('overview');
const loading = ref(false);
const autoRefresh = ref(false);
const usage = reactive<StorageUsageResponse>({
  storageRoot: '',
  mode: 'fast',
  filesystem: {
    totalBytes: 0,
    usedBytes: 0,
    availableBytes: 0,
    usagePercent: 0
  },
  entries: [],
  totalBytes: 0,
  externalBytes: 0,
  databaseBytes: 0,
  managedBytes: 0,
  unregisteredBytes: undefined,
  truncated: false,
  cached: false,
  durationMs: 0,
  scannedAt: ''
});

/** 当前结果是否来自深度扫描。 */
const scanned = computed(() => usage.mode === 'scan');

/** 文件系统已用占比，取值 0–100。 */
const filesystemPercent = computed(() => {
  const total = Number(usage.filesystem.totalBytes || 0);
  const used = Number(usage.filesystem.usedBytes || 0);
  if (!total) {
    return 0;
  }
  return Math.min(100, Math.max(0, Math.round((used / total) * 100)));
});

/** 差额可能为负（登记值大于磁盘实际值），保留符号。 */
function formatSignedBytes(value: number): string {
  const bytes = Number(value || 0);
  if (bytes < 0) {
    return `-${formatBytes(-bytes)}`;
  }
  return formatBytes(bytes);
}

/** 低 IO 刷新：只读文件系统容量与登记字节。 */
async function load(): Promise<void> {
  await fetchUsage(false, false);
}

/** 深度扫描：递归遍历目录树，结果受服务端缓存约束。 */
async function deepScan(): Promise<void> {
  await fetchUsage(true, false);
}

async function fetchUsage(scan: boolean, refresh: boolean): Promise<void> {
  loading.value = true;
  try {
    const data = await fetchStorageUsage(scan, refresh);
    Object.assign(usage, data);
  } finally {
    loading.value = false;
  }
}

/** 自动刷新定时器：只跑低 IO 刷新，避免定时深度扫描磁盘；作用域销毁时自动清理。 */
const refreshTimer = useIntervalFn(() => {
  load().catch(() => undefined);
}, REFRESH_INTERVAL_MS, { immediate: false });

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
