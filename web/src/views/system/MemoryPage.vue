<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.runtime')"
        :title="t('system.memory.title')"
        :description="t('system.memory.description')"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        <el-switch v-model="autoRefresh" :active-text="t('system.memory.autoRefresh')" />
      </PanelHeading>

      <el-alert v-if="!snapshot.available" type="info" :closable="false" show-icon class="mb">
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
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.cache')"
        :title="t('system.memory.cacheTitle')"
        :description="t('system.memory.cacheDescription')"
      />
      <el-progress
        :percentage="cachePercent"
        :status="cachePercent >= 90 ? 'warning' : undefined"
        :stroke-width="16"
      />
      <p class="text-muted">
        {{ t('system.memory.cacheUsagePrefix', { used: snapshot.searchCacheEntries ?? 0, max: snapshot.searchCacheMaxEntries ?? 0, percent: cachePercent }) }}<code>[search].cache_max_entries</code>{{ t('system.memory.cacheUsageMid') }}<code>RSP_SEARCH__CACHE_MAX_ENTRIES</code>{{ t('system.memory.cacheUsageSuffix') }}
      </p>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchMemorySnapshot } from '@/api/system';
import type { MemorySnapshotResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemMemoryPage' });

const { t } = useI18n();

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

let timer: number | undefined;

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

// autoRefresh 变化时重建定时器。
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
</style>
