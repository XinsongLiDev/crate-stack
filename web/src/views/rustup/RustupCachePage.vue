<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.cache')" :title="t('rustup.cache.title')" :description="t('rustup.cache.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">{{ t('rustup.cache.summaryEntries') }}</div>
          <div class="metric-value">{{ summary.totalEntries }}</div>
          <div class="metric-hint">{{ t('rustup.cache.summaryEntriesHint') }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('rustup.cache.summaryBytes') }}</div>
          <div class="metric-value">{{ formatBytes(summary.totalBytes) }}</div>
          <div class="metric-hint">{{ t('rustup.cache.summaryBytesHint') }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('rustup.cache.selected') }}</div>
          <div class="metric-value">{{ selectedIds.length }}</div>
          <div class="metric-hint">{{ t('rustup.cache.selectedHint') }}</div>
        </div>
      </div>

      <div class="section-bar mt-3">
        <div class="section-text">
          <h4>{{ t('rustup.cache.filterTitle') }}</h4>
          <p>{{ t('rustup.cache.filterHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
          <el-button :icon="'RefreshLeft'" @click="reset">{{ t('common.reset') }}</el-button>
        </div>
      </div>

      <el-form class="query-form" label-width="auto" @submit.prevent>
        <el-form-item :label="t('common.keyword')">
          <el-input v-model="query.keyword" clearable :placeholder="t('rustup.cache.keywordPlaceholder')" class="w-[280px]" @keyup.enter="search" />
        </el-form-item>
        <el-form-item :label="t('rustup.cache.namespace')">
          <el-select v-model="query.namespace" clearable :placeholder="t('rustup.cache.allNamespaces')" class="w-[200px]">
            <el-option v-for="item in namespaceOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.cache.sourceProxy')">
          <el-select v-model="query.proxyRepositoryId" clearable filterable :loading="proxyLoading" :placeholder="t('rustup.cache.allProxies')" class="w-[240px]">
            <el-option v-for="item in proxyOptions" :key="item.id" :label="`${item.name} · ${item.code}`" :value="item.id" />
          </el-select>
        </el-form-item>
      </el-form>

      <div class="form-actions">
        <el-button :loading="trimming" @click="trimSelected(true)">{{ t('rustup.cache.dryRunSelected') }}</el-button>
        <el-button type="danger" :loading="trimming" @click="trimSelected(false)">{{ t('rustup.cache.deleteSelected') }}</el-button>
        <el-button type="warning" :loading="trimming" @click="trimByFilter">{{ t('rustup.cache.trimByFilter') }}</el-button>
      </div>

      <el-alert
        v-if="lastTrim"
        class="result-block"
        :type="lastTrim.dryRun ? 'info' : 'success'"
        :closable="false"
        show-icon
        :title="lastTrim.dryRun ? t('rustup.cache.dryRunResult') : t('rustup.cache.trimResult')"
        :description="
          t('rustup.cache.trimSummary', {
            matched: lastTrim.matchedEntries,
            deleted: lastTrim.deletedEntries,
            retained: lastTrim.retainedEntries,
            bytes: formatBytes(lastTrim.bytesFreed)
          })
        "
      />

      <el-table
        v-loading="loading"
        class="result-block"
        :data="rows"
        border
        stripe
        @selection-change="onSelectionChange"
      >
        <el-table-column type="selection" width="46" />
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column :label="t('rustup.cache.namespace')" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(namespaceOptions, row.namespace)" effect="plain">{{ row.namespaceLabel }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="cacheKey" :label="t('rustup.cache.cacheKey')" min-width="240" show-overflow-tooltip />
        <el-table-column :label="t('common.size')" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.cache.sourceProxy')" width="160" show-overflow-tooltip>
          <template #default="{ row }">{{ row.sourceProxyCode || '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.cache.state')" width="120">
          <template #default="{ row }">{{ row.stateLabel || row.state }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.cache.fetchedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.fetchedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.cache.lastAccessAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.lastAccessAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="100" fixed="right">
          <template #default="{ row }">
            <el-button link type="danger" :loading="trimming" @click="trimOne(row)">{{ t('common.delete') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && rows.length === 0" :description="t('common.empty')" />
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[20, 50, 100]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="load"
        />
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupCache, trimRustupCache } from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import { ProxyCacheNamespaceOptions, tagTypeOf, textOf } from '@/api/enums';
import type { ProxyRepositoryResponse, RustupCacheEntry, TrimRustupCacheResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupCachePage' });

/** 只列出 rustup 相关的三个命名空间：4 dist、5 update、6 manifest。 */
const namespaceOptions = ProxyCacheNamespaceOptions.filter((item) => [4, 5, 6].includes(Number(item.code)));
/** 代理仓库分页拉取的单页大小。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 total 异常。 */
const MAX_PROXY_PAGES = 50;

const { t } = useI18n();

const loading = ref(false);
const trimming = ref(false);
const rows = ref<RustupCacheEntry[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const summary = reactive({ totalEntries: 0, totalBytes: 0 });
const selectedIds = ref<number[]>([]);
const lastTrim = ref<TrimRustupCacheResponse | null>(null);
const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
const proxyLoading = ref(false);
let proxyLoaded = false;

const query = reactive<{ keyword?: string; namespace?: number; proxyRepositoryId?: number }>({});

/** 加载缓存列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRustupCache({
      keyword: query.keyword || undefined,
      namespace: query.namespace,
      proxyRepositoryId: query.proxyRepositoryId,
      page: page.value,
      size: size.value
    });
    rows.value = result.page?.items ?? [];
    total.value = Number(result.page?.total ?? 0);
    summary.totalEntries = Number(result.summary?.totalEntries ?? 0);
    summary.totalBytes = Number(result.summary?.totalBytes ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 重新查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 重置筛选条件。 */
function reset(): void {
  query.keyword = undefined;
  query.namespace = undefined;
  query.proxyRepositoryId = undefined;
  lastTrim.value = null;
  search();
}

/** 表格勾选变化。 */
function onSelectionChange(items: RustupCacheEntry[]): void {
  selectedIds.value = items.map((item) => item.id);
}

/** 加载来源代理候选，用于按代理筛选。 */
async function loadProxyOptions(): Promise<void> {
  if (proxyLoaded || proxyLoading.value) {
    return;
  }
  proxyLoading.value = true;
  const collected: ProxyRepositoryResponse[] = [];
  try {
    for (let current = 1; current <= MAX_PROXY_PAGES; current += 1) {
      const result = await fetchProxyRepositories(current, PROXY_PAGE_SIZE);
      const items = result.items ?? [];
      collected.push(...items);
      if (items.length < PROXY_PAGE_SIZE || collected.length >= Number(result.total ?? 0)) {
        break;
      }
    }
    proxyLoaded = true;
  } finally {
    proxyOptions.value = collected;
    proxyLoading.value = false;
  }
}

/** 执行裁剪并刷新列表。 */
async function runTrim(payload: { entryIds?: number[]; dryRun: boolean; byFilter?: boolean }): Promise<void> {
  if (!payload.byFilter && !(payload.entryIds ?? []).length) {
    ElMessage.warning(t('rustup.cache.selectRequired'));
    return;
  }
  if (!payload.byFilter && !payload.dryRun) {
    await ElMessageBox.confirm(
      t('rustup.cache.deleteConfirm', { count: (payload.entryIds ?? []).length }),
      t('rustup.cache.deleteTitle'),
      { type: 'warning' }
    );
  }
  trimming.value = true;
  try {
    lastTrim.value = await trimRustupCache({
      entryIds: payload.byFilter ? undefined : payload.entryIds,
      proxyRepositoryId: payload.byFilter ? query.proxyRepositoryId : undefined,
      namespace: payload.byFilter ? query.namespace : undefined,
      dryRun: payload.dryRun
    });
    ElMessage.success(lastTrim.value.dryRun ? t('rustup.cache.dryRunDone') : t('rustup.cache.trimDone'));
    if (!lastTrim.value.dryRun) {
      selectedIds.value = [];
      await load();
    }
  } finally {
    trimming.value = false;
  }
}

/** 裁剪勾选条目。 */
function trimSelected(dryRun: boolean): Promise<void> {
  return runTrim({ entryIds: selectedIds.value, dryRun });
}

/** 按当前筛选条件裁剪。 */
function trimByFilter(): Promise<void> {
  return runTrim({ dryRun: false, byFilter: true });
}

/** 删除单条缓存。 */
function trimOne(row: RustupCacheEntry): Promise<void> {
  return runTrim({ entryIds: [row.id], dryRun: false });
}

onMounted(async () => {
  await Promise.all([load(), loadProxyOptions()]);
});
</script>
