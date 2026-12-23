<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.runtime')"
        :title="t('system.memory.title')"
        :description="t('system.memory.description')"
      />
      <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('system.memory.tabSelect')">
        <el-option :label="t('system.memory.tabProcess')" value="process" />
        <el-option :label="t('system.memory.tabCache')" value="cache" />
      </el-select>
      <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
        <el-tab-pane :label="t('system.memory.tabProcess')" name="process">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.memory.overviewTitle') }}</h2>
              <p>{{ t('system.memory.overviewHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-switch v-model="autoRefresh" :active-text="t('system.memory.autoRefresh')" />
              <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
            </div>
          </div>
          <div class="result-block">
            <el-alert v-if="!snapshot.available" type="info" :closable="false" show-icon class="mb-3">
              {{ t('system.memory.unsupported', { platform: snapshot.platform || t('system.memory.unknownPlatform') }) }}
            </el-alert>
            <div class="metric-grid">
              <div class="metric-card">
                <div class="metric-label">{{ t('system.memory.rss') }}</div>
                <div class="metric-value">{{ formatBytes(snapshot.rssBytes) }}</div>
                <div class="metric-hint">{{ t('system.memory.peakRssHint', { value: formatBytes(snapshot.peakRssBytes) }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.memory.virtual') }}</div>
                <div class="metric-value">{{ formatBytes(snapshot.virtualBytes) }}</div>
                <div class="metric-hint">{{ t('system.memory.dataHint', { value: formatBytes(snapshot.dataBytes) }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.memory.cacheEntries') }}</div>
                <div class="metric-value">{{ snapshot.searchCacheEntries ?? '-' }}</div>
                <div class="metric-hint">{{ t('system.memory.cacheLimitHint', { value: snapshot.searchCacheMaxEntries ?? '-' }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('system.memory.platform') }}</div>
                <div class="metric-value">{{ snapshot.platform || '-' }}</div>
                <div class="metric-hint">{{ t('system.memory.sampledHint', { time: lastLoadedAt || '-' }) }}</div>
              </div>
            </div>
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('system.memory.tabCache')" name="cache">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.memory.cacheTitle') }}</h2>
              <p>{{ t('system.memory.cacheDescription') }}</p>
            </div>
          </div>
          <div class="result-block">
            <el-progress
              :percentage="cachePercent"
              :status="cachePercent >= 90 ? 'warning' : undefined"
              :stroke-width="16"
            />
            <p class="text-muted text-[13px] mt-3 mb-0">
              {{ t('system.memory.cacheUsagePrefix', { used: snapshot.searchCacheEntries ?? 0, max: snapshot.searchCacheMaxEntries ?? 0, percent: cachePercent }) }}<code>[search].cache_max_entries</code>{{ t('system.memory.cacheUsageMid') }}<code>CRATESTACK_SEARCH__CACHE_MAX_ENTRIES</code>{{ t('system.memory.cacheUsageSuffix') }}
            </p>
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
import { fetchMemorySnapshot } from '@/api/system';
import type { MemorySnapshotResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemMemoryPage' });

const { t } = useI18n();

const activeTab = ref('process');
const loading = ref(false);
const autoRefresh = ref(false);
const lastLoadedAt = ref('');
const snapshot = reactive<MemorySnapshotResponse>({
  available: false,
  platform: '',
  rssBytes: null,
  virtualBytes: null,
  dataBytes: null,
  peakRssBytes: null,
  searchCacheEntries: null,
  searchCacheMaxEntries: null
});

/** 缓存占用百分比。 */
const cachePercent = computed(() => {
  const used = Number(snapshot.searchCacheEntries ?? 0);
  const max = Number(snapshot.searchCacheMaxEntries ?? 0);
  if (!max) {
    return 0;
  }
  return Math.min(100, Math.round((used / max) * 100));
});

/** 拉取内存快照。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const data = await fetchMemorySnapshot();
    Object.assign(snapshot, data);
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
