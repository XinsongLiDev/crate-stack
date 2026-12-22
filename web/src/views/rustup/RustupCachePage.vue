<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.cache')" :title="t('rustup.cache.title')" :description="t('rustup.cache.description')">
        <el-button :icon="'Refresh'" :loading="activeTab === 'entries' ? loading : discoveryLoading" @click="refreshActive">{{ t('common.refresh') }}</el-button>
      </PanelHeading>

      <el-tabs v-model="activeTab" class="page-tabs" @tab-change="onTabChange">
        <el-tab-pane :label="t('rustup.cache.tabEntries')" name="entries">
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
              <h2>{{ t('rustup.cache.filterTitle') }}</h2>
              <p>{{ t('rustup.cache.filterHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-dropdown trigger="click" :disabled="trimming" @command="handleTrimCommand">
                <el-button :loading="trimming">
                  {{ t('rustup.cache.trimActions') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="dryRunSelected" :disabled="!selectedIds.length">{{ t('rustup.cache.dryRunSelected') }}</el-dropdown-item>
                    <el-dropdown-item command="deleteSelected" :disabled="!selectedIds.length">{{ t('rustup.cache.deleteSelected') }}</el-dropdown-item>
                    <el-dropdown-item command="trimByFilter" :disabled="trimFilterDisabled" divided>{{ t('rustup.cache.trimByFilter') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
            </div>
          </div>

          <el-alert
            v-if="trimError"
            class="result-block"
            type="error"
            :closable="false"
            show-icon
            :title="trimError"
          />

          <el-form class="query-form filter-grid" label-width="auto" @submit.prevent>
            <el-form-item :label="t('common.keyword')">
              <el-input v-model="query.keyword" clearable :placeholder="t('rustup.cache.keywordPlaceholder')" class="w-full" @keyup.enter="search" />
            </el-form-item>
            <el-form-item :label="t('rustup.cache.snapshot')">
              <el-select v-model="query.snapshotId" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.allSnapshots')" class="w-full">
                <el-option v-for="item in snapshotOptions" :key="item.id" :label="snapshotLabel(item)" :value="item.id" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.version')">
              <el-select v-model="query.version" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.versionPlaceholder')" class="w-full">
                <el-option v-for="item in versionOptions" :key="item.version" :label="item.version" :value="item.version">
                  <span>{{ item.version }}</span>
                  <span v-if="item.hint" class="ml-2 text-xs text-app-muted">{{ item.hint }}</span>
                </el-option>
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.platform')">
              <el-select v-model="query.platform" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.platformPlaceholder')" class="w-full">
                <el-option v-for="item in platformOptions" :key="item" :label="item" :value="item" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.fileType')">
              <el-select v-model="query.fileType" clearable :placeholder="t('rustup.cache.allFileTypes')" class="w-full">
                <el-option v-for="item in RustupCacheFileTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
          </el-form>
          <el-collapse v-model="entriesAdvancedOpen" class="mt-2">
            <el-collapse-item name="advanced" :title="t('rustup.cache.advancedFilter')">
              <el-form class="query-form filter-grid" label-width="auto" @submit.prevent>
                <el-form-item :label="t('rustup.cache.component')">
                  <el-select v-model="query.component" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.componentPlaceholder')" class="w-full">
                    <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
                  </el-select>
                </el-form-item>
                <el-form-item :label="t('rustup.cache.source')">
                  <el-select v-model="query.source" clearable :placeholder="t('rustup.cache.allSources')" class="w-full">
                    <el-option v-for="item in RustupCacheSourceOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
                  </el-select>
                </el-form-item>
                <el-form-item :label="t('rustup.cache.namespace')">
                  <el-select v-model="query.namespace" clearable :placeholder="t('rustup.cache.allNamespaces')" class="w-full">
                    <el-option v-for="item in namespaceOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
                  </el-select>
                </el-form-item>
                <el-form-item :label="t('rustup.cache.sourceProxy')">
                  <el-select v-model="query.proxyRepositoryId" clearable filterable :loading="proxyLoading" :placeholder="t('rustup.cache.allProxies')" class="w-full">
                    <el-option v-for="item in proxyOptions" :key="item.id" :label="`${item.name} · ${item.code}`" :value="item.id" />
                  </el-select>
                </el-form-item>
              </el-form>
            </el-collapse-item>
          </el-collapse>

          <div class="form-actions">
            <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
            <el-button :icon="'RefreshLeft'" @click="reset">{{ t('common.reset') }}</el-button>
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
            <el-table-column type="selection" width="46" :selectable="isTrimmable" />
            <el-table-column prop="id" label="ID" width="80" />
            <el-table-column :label="t('rustup.cache.source')" width="130">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(RustupCacheSourceOptions, row.source)" effect="plain">{{ labelOf(RustupCacheSourceOptions, row.source) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.namespace')" width="130">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(namespaceOptions, row.namespace)" effect="plain">{{ labelOf(namespaceOptions, row.namespace) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.packageName')" width="120" show-overflow-tooltip>
              <template #default="{ row }">{{ row.packageName || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.packageVersion')" width="110">
              <template #default="{ row }">{{ row.packageVersion || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.componentKind')" width="140" show-overflow-tooltip>
              <template #default="{ row }">{{ row.componentKind || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.platform')" width="220" show-overflow-tooltip>
              <template #default="{ row }">{{ row.hostTriple || row.targetTriple || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.fileType')" width="120">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(RustupCacheFileTypeOptions, row.fileType)" effect="plain">{{ labelOf(RustupCacheFileTypeOptions, row.fileType) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.fileName')" min-width="260" show-overflow-tooltip>
              <template #default="{ row }">{{ row.fileName || row.cacheKey }}</template>
            </el-table-column>
            <el-table-column :label="t('common.size')" width="110">
              <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.sourceProxy')" width="160" show-overflow-tooltip>
              <template #default="{ row }">{{ row.sourceProxyCode || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.state')" width="110">
              <template #default="{ row }">{{ row.stateLabel || row.state }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.fetchedAt')" width="180">
              <template #default="{ row }">{{ formatDateTime(row.fetchedAt) }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.lastAccessAt')" width="180">
              <template #default="{ row }">{{ formatDateTime(row.lastAccessAt) }}</template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="130" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" :loading="downloadingKey === entryKey(row)" @click="downloadEntry(row)">{{ t('common.download') }}</el-button>
                  <el-button v-if="isTrimmable(row)" link type="danger" :loading="trimming" @click="trimOne(row)">{{ t('common.delete') }}</el-button>
                </div>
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
              @size-change="onEntrySizeChange"
            />
          </div>
        </el-tab-pane>

        <el-tab-pane :label="t('rustup.cache.tabDiscovery')" name="discovery">
          <div class="metric-grid">
            <div class="metric-card">
              <div class="metric-label">{{ t('rustup.cache.discoverySummaryEntries') }}</div>
              <div class="metric-value">{{ discoverySummary.totalEntries }}</div>
              <div class="metric-hint">{{ t('rustup.cache.discoverySummaryEntriesHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('rustup.cache.discoverySummaryCached') }}</div>
              <div class="metric-value">{{ discoverySummary.cachedEntries }}</div>
              <div class="metric-hint">{{ t('rustup.cache.discoverySummaryCachedHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('rustup.cache.discoverySummaryCachedBytes') }}</div>
              <div class="metric-value">{{ formatBytes(discoverySummary.cachedBytes) }}</div>
              <div class="metric-hint">{{ t('rustup.cache.discoverySummaryCachedBytesHint') }}</div>
            </div>
          </div>

          <div class="section-bar mt-3">
            <div class="section-text">
              <h2>{{ t('rustup.cache.discoveryTitle') }}</h2>
              <p>{{ t('rustup.cache.discoveryHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button
                type="primary"
                :loading="pullingCache"
                :disabled="!discoveryQuery.snapshotId"
                :title="!discoveryQuery.snapshotId ? t('rustup.cache.serverPullSnapshotRequired') : undefined"
                @click="pullMissingCache"
              >
                {{ t('rustup.cache.serverPull') }}
              </el-button>
            </div>
          </div>

          <el-form class="query-form filter-grid" label-width="auto" @submit.prevent>
            <el-form-item :label="t('common.keyword')">
              <el-input v-model="discoveryQuery.keyword" clearable :placeholder="t('rustup.cache.discoveryKeywordPlaceholder')" class="w-full" @keyup.enter="searchDiscovery" />
            </el-form-item>
            <el-form-item :label="t('rustup.cache.snapshot')">
              <el-select v-model="discoveryQuery.snapshotId" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.allSnapshots')" class="w-full">
                <el-option v-for="item in snapshotOptions" :key="item.id" :label="snapshotLabel(item)" :value="item.id" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.version')">
              <el-select v-model="discoveryQuery.version" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.versionPlaceholder')" class="w-full">
                <el-option v-for="item in versionOptions" :key="item.version" :label="item.version" :value="item.version">
                  <span>{{ item.version }}</span>
                  <span v-if="item.hint" class="ml-2 text-xs text-app-muted">{{ item.hint }}</span>
                </el-option>
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.platform')">
              <el-select v-model="discoveryQuery.platform" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.platformPlaceholder')" class="w-full">
                <el-option v-for="item in platformOptions" :key="item" :label="item" :value="item" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.cache.cached')">
              <el-select v-model="discoveryQuery.cached" clearable :placeholder="t('rustup.cache.allCachedStates')" class="w-full">
                <el-option :label="t('rustup.cache.cachedYes')" :value="true" />
                <el-option :label="t('rustup.cache.cachedNo')" :value="false" />
              </el-select>
            </el-form-item>
          </el-form>
          <el-collapse v-model="discoveryAdvancedOpen" class="mt-2">
            <el-collapse-item name="advanced" :title="t('rustup.cache.advancedFilter')">
              <el-form class="query-form filter-grid" label-width="auto" @submit.prevent>
                <el-form-item :label="t('rustup.cache.component')">
                  <el-select v-model="discoveryQuery.component" clearable filterable :loading="optionLoading" :placeholder="t('rustup.cache.componentPlaceholder')" class="w-full">
                    <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
                  </el-select>
                </el-form-item>
                <el-form-item :label="t('rustup.cache.fileType')">
                  <el-select v-model="discoveryQuery.fileType" clearable :placeholder="t('rustup.cache.allFileTypes')" class="w-full">
                    <el-option v-for="item in RustupCacheFileTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
                  </el-select>
                </el-form-item>
              </el-form>
            </el-collapse-item>
          </el-collapse>

          <div class="form-actions">
            <el-button type="primary" :icon="'Search'" :loading="discoveryLoading" @click="searchDiscovery">{{ t('common.search') }}</el-button>
            <el-button :icon="'RefreshLeft'" @click="resetDiscovery">{{ t('common.reset') }}</el-button>
          </div>

          <el-table v-loading="discoveryLoading" class="result-block" :data="discoveryRows" border stripe>
            <el-table-column :label="t('rustup.cache.manifestVersion')" width="140">
              <template #default="{ row }">{{ row.manifestVersion }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.releaseDate')" width="130">
              <template #default="{ row }">{{ row.releaseDate || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.packageName')" width="120" show-overflow-tooltip>
              <template #default="{ row }">{{ row.packageName }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.componentKind')" width="140" show-overflow-tooltip>
              <template #default="{ row }">{{ row.componentKind || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.platform')" width="220" show-overflow-tooltip>
              <template #default="{ row }">{{ row.hostTriple || row.targetTriple || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.fileName')" min-width="260" show-overflow-tooltip>
              <template #default="{ row }">{{ row.fileName }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.fileType')" width="120">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(RustupCacheFileTypeOptions, row.fileType)" effect="plain">{{ labelOf(RustupCacheFileTypeOptions, row.fileType) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('common.size')" width="110">
              <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.cached')" width="140">
              <template #default="{ row }">
                <el-tag :type="row.cached ? 'success' : 'info'" effect="plain">{{ row.cached ? t('rustup.cache.cachedYes') : t('rustup.cache.cachedNo') }}</el-tag>
                <div v-if="row.cached && row.cachedSizeBytes !== null" class="text-xs text-app-muted">{{ formatBytes(row.cachedSizeBytes) }}</div>
              </template>
            </el-table-column>
            <el-table-column :label="t('rustup.cache.manifestPath')" min-width="220" show-overflow-tooltip>
              <template #default="{ row }">{{ row.manifestStoragePath }}</template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="130" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" :loading="downloadingKey === discoveryKey(row)" @click="downloadDiscoveryRow(row)">
                    {{ row.cached ? t('common.download') : t('rustup.cache.pullAndDownload') }}
                  </el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-if="!discoveryLoading && discoveryRows.length === 0" :description="t('common.empty')" />
          <div class="pager">
            <el-pagination
              v-model:current-page="discoveryPage"
              v-model:page-size="discoverySize"
              :total="discoveryTotal"
              :page-sizes="[20, 50, 100]"
              layout="total, sizes, prev, pager, next"
              @current-change="loadDiscovery"
              @size-change="onDiscoverySizeChange"
            />
          </div>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  downloadRustupCacheFile,
  fetchAllRustupSnapshots,
  fetchRustupCache,
  fetchRustupCacheDiscovery,
  fetchRustupCatalog,
  fetchRustupSyncVersionOptions,
  pullRustupCache,
  trimRustupCache
} from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import {
  ProxyCacheNamespaceOptions,
  RustupCacheFileTypeOptions,
  RustupCacheSourceOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type {
  ProxyRepositoryResponse,
  RustupCacheDiscoveryEntry,
  RustupCacheEntry,
  RustupSnapshotResponse,
  TrimRustupCacheResponse
} from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatBytes, formatDateTime } from '@/utils/format';
import {
  collectComponentOptions,
  collectPlatformOptions,
  mergeCacheVersionOptions,
  type CacheVersionOption
} from './rustupCacheFilterOptions';

defineOptions({ name: 'RustupCachePage' });

/** 只列出 rustup 相关的三个命名空间：4 dist、5 update、6 manifest。 */
const namespaceOptions = ProxyCacheNamespaceOptions.filter((item) => [4, 5, 6].includes(Number(item.code)));
/** 代理仓库分页拉取的单页大小。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 total 异常。 */
const MAX_PROXY_PAGES = 50;

const { t } = useI18n();
const appStore = useAppStore();

const activeTab = ref<string>('entries');
const entriesAdvancedOpen = ref<string[]>([]);
const discoveryAdvancedOpen = ref<string[]>([]);
const loading = ref(false);
const trimming = ref(false);
/** 裁剪前的字段级校验提示，紧邻裁剪操作区展示。 */
const trimError = ref('');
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
const optionLoading = ref(false);
let optionLoaded = false;
const versionOptions = ref<CacheVersionOption[]>([]);
const platformOptions = ref<string[]>([]);
const componentOptions = ref<string[]>([]);
const snapshotOptions = ref<RustupSnapshotResponse[]>([]);
const pullingCache = ref(false);

const discoveryLoading = ref(false);
const discoveryRows = ref<RustupCacheDiscoveryEntry[]>([]);
const discoveryTotal = ref(0);
const discoveryPage = ref(1);
const discoverySize = ref(20);
const discoverySummary = reactive({ totalEntries: 0, cachedEntries: 0, cachedBytes: 0 });
let discoveryLoaded = false;

const downloadingKey = ref<string | null>(null);

const query = reactive<{
  keyword?: string;
  source?: number;
  namespace?: number;
  proxyRepositoryId?: number;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  snapshotId?: number;
}>({});

const discoveryQuery = reactive<{
  keyword?: string;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  cached?: boolean;
  snapshotId?: number;
}>({});

/** 当前筛选来源不是代理缓存时，按筛选条件裁剪没有意义。 */
const trimFilterDisabled = computed(() => query.source !== undefined && query.source !== 1);

/** 加载缓存列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRustupCache({
      keyword: query.keyword || undefined,
      snapshotId: query.snapshotId,
      source: query.source,
      namespace: query.namespace,
      proxyRepositoryId: query.proxyRepositoryId,
      version: query.version || undefined,
      platform: query.platform || undefined,
      component: query.component || undefined,
      fileType: query.fileType,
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

/** 重新查询缓存列表。 */
function search(): void {
  page.value = 1;
  void load();
}

/** 重置缓存筛选条件。 */
function reset(): void {
  query.keyword = undefined;
  query.source = undefined;
  query.namespace = undefined;
  query.proxyRepositoryId = undefined;
  query.version = undefined;
  query.platform = undefined;
  query.component = undefined;
  query.fileType = undefined;
  query.snapshotId = undefined;
  lastTrim.value = null;
  search();
}

/** 每页条数变化时回到第一页。 */
function onEntrySizeChange(): void {
  page.value = 1;
  void load();
}

/** 仅代理缓存条目（source = 1）参与裁剪。 */
function isTrimmable(row: RustupCacheEntry): boolean {
  return row.source === 1;
}

/** 表格勾选变化，只保留代理缓存条目 ID。 */
function onSelectionChange(items: RustupCacheEntry[]): void {
  selectedIds.value = items.filter(isTrimmable).map((item) => item.id);
}

/** 缓存条目下载按钮的加载键。 */
function entryKey(row: RustupCacheEntry): string {
  return `${row.source}:${row.id}`;
}

/** 发现条目下载按钮的加载键。 */
function discoveryKey(row: RustupCacheDiscoveryEntry): string {
  return `${row.manifestStoragePath}:${row.storagePath}`;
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

/** 加载版本、平台与组件候选项，全部来自服务端已有数据。 */
async function loadFilterOptions(): Promise<void> {
  if (optionLoaded || optionLoading.value) {
    return;
  }
  optionLoading.value = true;
  try {
    const [catalogResult, snapshotResult, versionResult] = await Promise.allSettled([
      fetchRustupCatalog(),
      fetchAllRustupSnapshots(),
      fetchRustupSyncVersionOptions()
    ]);
    const releaseOptions = versionResult.status === 'fulfilled' ? versionResult.value : [];
    const snapshotVersions =
      snapshotResult.status === 'fulfilled'
        ? snapshotResult.value
            .map((item) => item.version)
            .filter((value): value is string => typeof value === 'string' && value.trim().length > 0)
        : [];
    versionOptions.value = mergeCacheVersionOptions(releaseOptions, snapshotVersions);
    if (snapshotResult.status === 'fulfilled') {
      snapshotOptions.value = snapshotResult.value;
    }
    const catalog = catalogResult.status === 'fulfilled' ? catalogResult.value : null;
    platformOptions.value = collectPlatformOptions(catalog);
    componentOptions.value = collectComponentOptions(catalog);
    optionLoaded = [catalogResult, snapshotResult, versionResult].some((result) => result.status === 'fulfilled');
  } finally {
    optionLoading.value = false;
  }
}

/** 执行裁剪并刷新列表。 */
async function runTrim(payload: { entryIds?: number[]; dryRun: boolean; byFilter?: boolean }): Promise<void> {
  if (!payload.byFilter && !(payload.entryIds ?? []).length) {
    trimError.value = t('rustup.cache.selectRequired');
    return;
  }
  trimError.value = '';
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

/** 处理裁剪下拉菜单动作。 */
function handleTrimCommand(command: string): void {
  if (command === 'dryRunSelected') {
    void trimSelected(true);
    return;
  }
  if (command === 'deleteSelected') {
    void trimSelected(false);
    return;
  }
  void trimByFilter();
}

/** 按当前筛选条件裁剪代理缓存。 */
function trimByFilter(): Promise<void> | void {
  if (trimFilterDisabled.value) {
    trimError.value = t('rustup.cache.trimFilterDisabledHint');
    return;
  }
  trimError.value = '';
  return runTrim({ dryRun: false, byFilter: true });
}

/** 删除单条代理缓存。 */
function trimOne(row: RustupCacheEntry): Promise<void> | void {
  if (!isTrimmable(row)) {
    trimError.value = t('rustup.cache.trimFilterDisabledHint');
    return;
  }
  trimError.value = '';
  return runTrim({ entryIds: [row.id], dryRun: false });
}

/** 下载缓存条目。 */
async function downloadEntry(row: RustupCacheEntry): Promise<void> {
  const key = entryKey(row);
  downloadingKey.value = key;
  const fallbackName = row.fileName || row.cacheKey.split('/').pop() || 'rustup-cache-file';
  try {
    await downloadRustupCacheFile(row.downloadUrl, fallbackName);
  } catch {
    // saveDownload 已对失败做统一提示。
  } finally {
    if (downloadingKey.value === key) {
      downloadingKey.value = null;
    }
  }
}

/** 加载清单发现列表。 */
async function loadDiscovery(): Promise<void> {
  discoveryLoading.value = true;
  try {
    const result = await fetchRustupCacheDiscovery({
      keyword: discoveryQuery.keyword || undefined,
      snapshotId: discoveryQuery.snapshotId,
      version: discoveryQuery.version || undefined,
      platform: discoveryQuery.platform || undefined,
      component: discoveryQuery.component || undefined,
      fileType: discoveryQuery.fileType,
      cached: discoveryQuery.cached,
      page: discoveryPage.value,
      size: discoverySize.value
    });
    discoveryRows.value = result.page?.items ?? [];
    discoveryTotal.value = Number(result.page?.total ?? 0);
    discoverySummary.totalEntries = Number(result.summary?.totalEntries ?? 0);
    discoverySummary.cachedEntries = Number(result.summary?.cachedEntries ?? 0);
    discoverySummary.cachedBytes = Number(result.summary?.cachedBytes ?? 0);
    discoveryLoaded = true;
  } finally {
    discoveryLoading.value = false;
  }
}

/** 重新查询清单发现。 */
function searchDiscovery(): void {
  discoveryPage.value = 1;
  void loadDiscovery();
}

/** 重置清单发现筛选条件。 */
function resetDiscovery(): void {
  discoveryQuery.keyword = undefined;
  discoveryQuery.version = undefined;
  discoveryQuery.platform = undefined;
  discoveryQuery.component = undefined;
  discoveryQuery.fileType = undefined;
  discoveryQuery.cached = undefined;
  discoveryQuery.snapshotId = undefined;
  searchDiscovery();
}

/** 清单发现每页条数变化时回到第一页。 */
function onDiscoverySizeChange(): void {
  discoveryPage.value = 1;
  void loadDiscovery();
}

/** 切换页签时按需加载清单发现。 */
function onTabChange(name: string | number): void {
  if (String(name) === 'discovery' && !discoveryLoaded) {
    void loadDiscovery();
  }
}

/** 刷新当前页签。 */
function refreshActive(): void {
  if (activeTab.value === 'discovery') {
    void loadDiscovery();
  } else {
    void load();
  }
}

/** 下载发现条目；未缓存条目拉取成功后刷新本地缓存状态。 */
async function downloadDiscoveryRow(row: RustupCacheDiscoveryEntry): Promise<void> {
  const key = discoveryKey(row);
  downloadingKey.value = key;
  let succeeded = false;
  try {
    await downloadRustupCacheFile(row.downloadUrl, row.fileName);
    succeeded = true;
  } catch {
    // saveDownload 已对失败做统一提示。
  } finally {
    if (downloadingKey.value === key) {
      downloadingKey.value = null;
    }
  }
  if (succeeded && !row.cached) {
    await loadDiscovery();
  }
}

/** 快照下拉显示版本与 ID。 */
function snapshotLabel(item: RustupSnapshotResponse): string {
  return `${item.version || '-'} (#${item.id})`;
}

/** 按快照当前范围在服务端补齐缺失缓存。 */
async function pullMissingCache(): Promise<void> {
  if (!discoveryQuery.snapshotId || pullingCache.value) {
    return;
  }
  pullingCache.value = true;
  try {
    const task = await pullRustupCache({
      snapshotId: discoveryQuery.snapshotId,
      packageName: discoveryQuery.keyword || undefined,
      componentKind: discoveryQuery.component || undefined,
      hostTriple: discoveryQuery.platform || undefined,
      targetTriple: discoveryQuery.platform || undefined
    });
    ElMessage.success(t('rustup.cache.serverPullCreated', { id: task.id }));
  } finally {
    pullingCache.value = false;
  }
}

onMounted(async () => {
  await Promise.all([load(), loadProxyOptions(), loadFilterOptions()]);
});
</script>
