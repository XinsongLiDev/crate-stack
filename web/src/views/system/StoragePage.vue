<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Storage"
        title="本地存储"
        description="默认只读文件系统容量与数据库登记字节，一次 statvfs 加一条聚合查询就够，不遍历磁盘；需要磁盘上的真实目录占用与孤儿文件时再做深度扫描。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button :icon="'Aim'" :loading="loading" @click="deepScan">深度扫描</el-button>
        <el-switch v-model="autoRefresh" active-text="自动刷新" />
      </PanelHeading>

      <el-alert v-if="usage.truncated" type="warning" :closable="false" show-icon class="mb">
        部分目录超出遍历预算（单次最多 200000 个条目、12 层深度），统计值可能偏小；缩小目录规模后重试可得到完整结果。
      </el-alert>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">存储根目录实际占用</div>
          <div class="metric-value">
            {{ scanned ? formatBytes(usage.totalBytes) : '未扫描' }}
          </div>
          <div class="metric-hint">
            <template v-if="scanned">{{ formatBytes(usage.managedBytes) }} 来自 cargo 与 rustup</template>
            <template v-else>深度扫描后可见真实字节数</template>
          </div>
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
          <div class="metric-value">
            {{ usage.unregisteredBytes === undefined ? '未扫描' : formatSignedBytes(usage.unregisteredBytes) }}
          </div>
          <div class="metric-hint">cargo + rustup 实际字节减去登记字节</div>
        </div>
      </div>

      <p class="text-muted">
        <template v-if="usage.mode === 'fast'">
          低 IO 模式：只读文件系统容量与登记字节，未遍历磁盘（耗时 {{ usage.durationMs }} ms）；
        </template>
        <template v-else-if="usage.cached">
          深度扫描命中服务端缓存（生成于 {{ usage.scannedAt ? formatDateTime(usage.scannedAt) : '-' }}，耗时 {{ usage.durationMs }} ms）；
        </template>
        <template v-else>
          深度扫描耗时 {{ usage.durationMs }} ms，完成于 {{ usage.scannedAt ? formatDateTime(usage.scannedAt) : '-' }}；
        </template>
        存储根目录 <code>{{ usage.storageRoot || '-' }}</code>。
        <template v-if="usage.mode === 'scan'">
          结果按 <code>storage.usage_cache_ttl_ms</code> 缓存，需要最新数据点「深度扫描」时再点一次。
        </template>
      </p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <div class="section-bar">
        <div class="section-text">
          <h4>文件系统容量</h4>
          <p>存储根目录所在挂载点的整体使用率；与「运行监控」页的磁盘容量是同一口径，任何模式下都有值。</p>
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
          <p>
            <template v-if="scanned">按实际字节数降序；日志目录与外部配置的收件箱可能位于存储根目录之外，单独标注。</template>
            <template v-else>低 IO 模式下「占用」与「文件数」来自数据库登记值，真实字节需要深度扫描。</template>
          </p>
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
            <template #default="{ row }">
              <template v-if="!row.exists">不存在</template>
              <template v-else-if="row.scanned">{{ formatBytes(row.bytes) }}</template>
              <template v-else>—</template>
            </template>
          </el-table-column>
          <el-table-column label="登记字节" width="120">
            <template #default="{ row }">{{ formatBytes(row.databaseBytes) }}</template>
          </el-table-column>
          <el-table-column label="文件数" width="110">
            <template #default="{ row }">
              {{ row.fileCount }}<span v-if="!row.scanned" class="text-muted-inline">（登记）</span>
            </template>
          </el-table-column>
          <el-table-column label="子目录数" width="100">
            <template #default="{ row }">{{ row.scanned ? row.directoryCount : '—' }}</template>
          </el-table-column>
          <el-table-column label="未计入" width="100">
            <template #default="{ row }">{{ row.skippedCount || '-' }}</template>
          </el-table-column>
        </el-table>
        <el-empty v-if="!usage.entries.length" description="尚未读到目录，点击刷新重试。" />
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

/** 自动刷新间隔：低 IO 模式开销恒定，但仍默认关闭。 */
const REFRESH_INTERVAL_MS = 60000;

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

let timer: number | undefined;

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

/** 同步自动刷新定时器：只跑低 IO 刷新，避免定时深度扫描磁盘。 */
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

.text-muted-inline {
  color: var(--el-text-color-secondary);
  font-size: 12px;
  margin-left: 2px;
}

.mono {
  font-family: var(--el-font-family-mono, monospace);
}

.tag-gap {
  margin-left: 6px;
}
</style>
