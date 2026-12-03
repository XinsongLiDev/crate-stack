<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Runtime"
        title="内存与缓存"
        description="展示当前进程的内存读数与检索缓存占用；Linux、Windows 直接读取系统计数器，其他平台返回空值。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-switch v-model="autoRefresh" active-text="自动刷新" />
      </PanelHeading>

      <el-alert v-if="!snapshot.available" type="info" :closable="false" show-icon class="mb">
        当前平台 {{ snapshot.platform || '未知' }} 不支持进程内存采集，仅展示检索缓存计数。
      </el-alert>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">常驻内存 RSS</div>
          <div class="metric-value">{{ formatBytes(snapshot.rssBytes) }}</div>
          <div class="metric-hint">历史峰值 {{ formatBytes(snapshot.peakRssBytes) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">虚拟内存</div>
          <div class="metric-value">{{ formatBytes(snapshot.virtualBytes) }}</div>
          <div class="metric-hint">数据段 {{ formatBytes(snapshot.dataBytes) }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">检索缓存条目</div>
          <div class="metric-value">{{ snapshot.searchCacheEntries ?? '-' }}</div>
          <div class="metric-hint">上限 {{ snapshot.searchCacheMaxEntries ?? '-' }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">运行平台</div>
          <div class="metric-value">{{ snapshot.platform || '-' }}</div>
          <div class="metric-hint">最近采样 {{ lastLoadedAt || '-' }}</div>
        </div>
      </div>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Cache" title="检索缓存占用" description="缓存条目接近上限时按最近最少使用淘汰，超过 512 条后命中率会下降。" />
      <el-progress
        :percentage="cachePercent"
        :status="cachePercent >= 90 ? 'warning' : undefined"
        :stroke-width="16"
      />
      <p class="text-muted">占用 {{ snapshot.searchCacheEntries ?? 0 }} / {{ snapshot.searchCacheMaxEntries ?? 0 }} 条（{{ cachePercent }}%）；调整缓存上限需修改配置 <code>[search].cache_max_entries</code>（环境变量 <code>RSP_SEARCH__CACHE_MAX_ENTRIES</code>）后重启。</p>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchMemorySnapshot } from '@/api/system';
import type { MemorySnapshotResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemMemoryPage' });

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