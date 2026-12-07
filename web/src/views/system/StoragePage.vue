<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Storage"
        title="本地存储"
        description="直接遍历存储根目录下的文件系统统计真实占用，并与数据库登记字节对比；数据库值只覆盖已登记的制品，孤儿文件、清单、索引与临时目录只能从这里看出来。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button :icon="'RefreshRight'" :loading="loading" @click="rescan">重新扫描</el-button>
        <el-switch v-model="autoRefresh" active-text="自动刷新" />
      </PanelHeading>

      <el-alert v-if="usage.truncated" type="warning" :closable="false" show-icon class="mb">
        部分目录超出遍历预算（单次最多 200000 个条目、12 层深度），统计值可能偏小；缩小目录规模后重试可得到完整结果。
      </el-alert>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">存储根目录实际占用</div>
          <div class="metric-value">{{ formatBytes(usage.totalBytes) }}</div>
          <div class="metric-hint">{{ formatBytes(usage.managedBytes) }} 来自 cargo 与 rustup</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">所在文件系统已用</div>
          <div class="metric-value">{{ formatBytes(usage.filesystem.usedBytes) }}</div>
          <div class="metric-hint">
            总计 {{ formatBytes(usage.filesystem.totalBytes) }}，可用 {{ formatBytes(usage.filesystem.availableBytes) }}
          </div>
        </div>
        <div class="metric-card">
          <div class="metric-label">数据库登记字节</div>
          <div class="metric-value">{{ formatBytes(usage.databaseBytes) }}</div>
          <div class="metric-hint">四张登记表按存储路径去重后的合计</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">未登记的磁盘占用</div>
          <div class="metric-value">{{ formatSignedBytes(usage.unregisteredBytes) }}</div>
          <div class="metric-hint">cargo + rustup 实际字节减去登记字节</div>
        </div>
      </div>

      <p class="text-muted">
        <template v-if="usage.cached">
          本次命中服务端缓存（生成于 {{ usage.scannedAt ? formatDateTime(usage.scannedAt) : '-' }}，耗时 {{ usage.durationMs }} ms），
        </template>
        <template v-else>
          扫描耗时 {{ usage.durationMs }} ms，完成于 {{ usage.scannedAt ? formatDateTime(usage.scannedAt) : '-' }}；
        </template>
        存储根目录 <code>{{ usage.storageRoot || '-' }}</code>。
        结果按 <code>storage.usage_cache_ttl_ms</code> 缓存，需要最新数据点「重新扫描」。
      </p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <div class="section-bar">
        <div class="section-text">
          <h4>文件系统容量</h4>
          <p>存储根目录所在挂载点的整体使用率；与「运行监控」页的磁盘容量是同一口径。</p>
        </div>
      </div>
      <el-progress
        :percentage="filesystemPercent"
        :status="filesystemPercent >= 90 ? 'exception' : filesystemPercent >= 75 ? 'warning' : undefined"
        :stroke-width="16"
      />
      <p class="text-muted">
        已用 {{ formatBytes(usage.filesystem.usedBytes) }} / 总计 {{ formatBytes(usage.filesystem.totalBytes) }}，
        可用 {{ formatBytes(usage.filesystem.availableBytes) }}；总量为 0 表示当前平台不支持探测。
      </p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <div class="section-bar">
        <div class="section-text">
          <h4>目录明细</h4>
          <p>按实际字节数降序；日志目录与外部配置的收件箱可能位于存储根目录之外，单独标注。</p>
        </div>
      </div>
      <div class="result-block">
        <el-table :data="usage.entries" v-loading="loading" border>
          <el-table-column prop="key" label="目录" width="140">
            <template #default="{ row }">
              <span class="mono">{{ row.key }}</span>
              <el-tag v-if="row.external" size="small" type="info" class="tag-gap">根目录外</el-tag>
              <el-tag v-if="row.truncated" size="small" type="warning" class="tag-gap">已截断</el-tag>
            </template>
          </el-table-column>
          <el-table-column prop="path" label="路径" min-width="260" show-overflow-tooltip />
          <el-table-column label="占用" width="120">
            <template #default="{ row }">{{ row.exists ? formatBytes(row.bytes) : '不存在' }}</template>
          </el-table-column>
          <el-table-column prop="fileCount" label="文件数" width="100" />
          <el-table-column prop="directoryCount" label="子目录数" width="100" />
          <el-table-column label="未计入" width="100">
            <template #default="{ row }">{{ row.skippedCount || '-' }}</template>
          </el-table-column>
        </el-table>
        <el-empty v-if="!usage.entries.length" description="尚未扫描到目录，点击刷新重试。" />
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchStorageUsage } from '@/api/system';
import type { StorageUsageResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemStoragePage' });

/** 扫描间隔：目录遍历比指标采样重，默认关闭自动刷新。 */
const REFRESH_INTERVAL_MS = 60000;

const loading = ref(false);
const autoRefresh = ref(false);
const usage = reactive<StorageUsageResponse>({
  storageRoot: '',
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
  unregisteredBytes: 0,
  truncated: false,
  cached: false,
  durationMs: 0,
  scannedAt: ''
});

let timer: number | undefined;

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

/** 拉取存储占用快照，优先走服务端缓存。 */
async function load(): Promise<void> {
  await fetchUsage(false);
}

/** 忽略服务端缓存，强制重新遍历磁盘。 */
async function rescan(): Promise<void> {
  await fetchUsage(true);
}

async function fetchUsage(refresh: boolean): Promise<void> {
  loading.value = true;
  try {
    const data = await fetchStorageUsage(refresh);
    Object.assign(usage, data);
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
    }, REFRESH_INTERVAL_MS);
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

.mono {
  font-family: var(--el-font-family-mono, monospace);
}

.tag-gap {
  margin-left: 6px;
}
</style>
