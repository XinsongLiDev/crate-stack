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
          <el-alert v-if="loadError" class="result-block" type="error" :closable="false" show-icon :title="loadError" />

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

          <el-alert v-if="discoveryError" class="result-block" type="error" :closable="false" show-icon :title="discoveryError" />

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
import PanelHeading from '@/components/PanelHeading.vue';
import {
  ProxyCacheNamespaceOptions,
  RustupCacheFileTypeOptions,
  RustupCacheSourceOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import { formatBytes, formatDateTime } from '@/utils/format';
import { useRustupCachePage } from './useRustupCachePage';

defineOptions({ name: 'RustupCachePage' });

/** 只列出 rustup 相关的三个命名空间：4 dist、5 update、6 manifest。 */
const namespaceOptions = ProxyCacheNamespaceOptions.filter((item) => [4, 5, 6].includes(Number(item.code)));

const {
  t,
  appStore,
  activeTab,
  entriesAdvancedOpen,
  discoveryAdvancedOpen,
  downloadingKey,
  snapshotLabel,
  onTabChange,
  refreshActive,
  proxyOptions,
  proxyLoading,
  optionLoading,
  versionOptions,
  platformOptions,
  componentOptions,
  snapshotOptions,
  loading,
  loadError,
  trimming,
  trimError,
  rows,
  total,
  page,
  size,
  summary,
  selectedIds,
  lastTrim,
  query,
  trimFilterDisabled,
  load,
  search,
  reset,
  onEntrySizeChange,
  isTrimmable,
  onSelectionChange,
  entryKey,
  handleTrimCommand,
  trimOne,
  downloadEntry,
  discoveryLoading,
  discoveryError,
  discoveryRows,
  discoveryTotal,
  discoveryPage,
  discoverySize,
  discoverySummary,
  discoveryQuery,
  pullingCache,
  loadDiscovery,
  searchDiscovery,
  resetDiscovery,
  onDiscoverySizeChange,
  discoveryKey,
  downloadDiscoveryRow,
  pullMissingCache
} = useRustupCachePage();
</script>
