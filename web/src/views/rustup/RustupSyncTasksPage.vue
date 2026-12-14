<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.sync')" :title="t('rustup.sync.title')" :description="t('rustup.sync.description')">
        <el-select v-model="statusFilter" clearable :placeholder="t('rustup.sync.allStatuses')" class="w-[160px]" @change="search">
          <el-option v-for="item in RustupSyncTaskStatusOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
        </el-select>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('rustup.sync.newTask') }}</el-button>
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>

      <el-table v-loading="loading" :data="rows" border stripe @row-dblclick="openLive">
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column prop="requestedVersion" :label="t('rustup.sync.requestedVersion')" min-width="130" />
        <el-table-column prop="resolvedVersion" :label="t('rustup.sync.resolvedVersion')" min-width="130" />
        <el-table-column :label="t('rustup.sync.mode')" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSnapshotModeOptions, row.syncMode)" effect="plain">
              {{ labelOf(RustupSnapshotModeOptions, row.syncMode) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSyncTaskStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupSyncTaskStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.phase')" width="100">
          <template #default="{ row }">{{ labelOf(RustupSyncTaskPhaseOptions, row.phase) }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.progress')" min-width="180">
          <template #default="{ row }">
            <el-progress :percentage="percentOf(row)" :status="row.status === 8 ? 'exception' : row.status === 6 ? 'success' : undefined" />
            <span class="text-muted">{{ t('rustup.sync.fileProgress', { finished: row.finishedFiles ?? 0, total: row.totalFiles ?? 0, failed: row.failedFiles ?? 0 }) }}</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="290" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openLive(row)">{{ t('rustup.sync.live') }}</el-button>
            <el-button link type="primary" :disabled="!canPause(row)" @click="control(row, 'pause')">{{ t('rustup.sync.pause') }}</el-button>
            <el-button link type="primary" :disabled="!canResume(row)" @click="control(row, 'resume')">{{ t('rustup.sync.resume') }}</el-button>
            <el-button link type="warning" :disabled="!isActive(row)" @click="control(row, 'stop')">{{ t('rustup.sync.stop') }}</el-button>
            <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="load"
        />
      </div>
    </el-card>

    <el-drawer v-model="liveVisible" :title="liveTitle" size="72%" @closed="stopPolling">
      <template v-if="live">
        <div class="metric-grid">
          <div class="metric-card">
            <div class="metric-label">{{ t('common.status') }}</div>
            <div class="metric-value">{{ labelOf(RustupSyncTaskStatusOptions, live.task.status) }}</div>
            <div class="metric-hint">{{ labelOf(RustupSyncTaskPhaseOptions, live.task.phase) }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('rustup.sync.totalProgress') }}</div>
            <div class="metric-value">{{ live.progressPercent ?? 0 }}%</div>
            <div class="metric-hint">{{ formatBytes(live.task.downloadedBytes) }} / {{ formatBytes(live.task.totalBytes) }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('rustup.sync.files') }}</div>
            <div class="metric-value">{{ live.fileCounts?.downloaded ?? 0 }} / {{ live.fileCounts?.total ?? 0 }}</div>
            <div class="metric-hint">{{ t('rustup.sync.fileHint', { failed: live.fileCounts?.failed ?? 0, skipped: live.fileCounts?.skipped ?? 0 }) }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('rustup.sync.serverTime') }}</div>
            <div class="metric-value">{{ formatDateTime(live.serverTime) }}</div>
            <div class="metric-hint">{{ t('rustup.sync.autoRefreshHint') }}</div>
          </div>
        </div>

        <div class="toolbar-actions">
          <el-button :disabled="!live.availableActions?.includes(1)" @click="control(live.task, 'pause')">{{ t('rustup.sync.pause') }}</el-button>
          <el-button :disabled="!live.availableActions?.includes(2)" @click="control(live.task, 'resume')">{{ t('rustup.sync.resume') }}</el-button>
          <el-button :disabled="!live.availableActions?.includes(3)" @click="control(live.task, 'stop')">{{ t('rustup.sync.stop') }}</el-button>
          <el-button type="danger" :disabled="!live.availableActions?.includes(4)" @click="control(live.task, 'cancel')">{{ t('common.cancel') }}</el-button>
          <el-button type="warning" :disabled="!live.availableActions?.includes(5)" @click="control(live.task, 'retry-failed')">{{ t('rustup.sync.retryFailed') }}</el-button>
        </div>

        <el-descriptions :column="3" border size="small">
          <el-descriptions-item :label="t('rustup.sync.requestedVersion')">{{ live.task.requestedVersion || '-' }}</el-descriptions-item>
          <el-descriptions-item :label="t('rustup.sync.resolvedVersion')">{{ live.task.resolvedVersion || '-' }}</el-descriptions-item>
          <el-descriptions-item :label="t('rustup.sync.includeRustup')">{{ live.task.includeRustup ? t('common.yes') : t('common.no') }}</el-descriptions-item>
          <el-descriptions-item :label="t('rustup.sync.targetPlatforms')">{{ platformSummary(live) }}</el-descriptions-item>
          <el-descriptions-item :label="t('rustup.sync.components')">{{ live.components?.join(', ') || '-' }}</el-descriptions-item>
        </el-descriptions>

        <div class="toolbar-actions mt-3">
          <el-select v-model="fileStatus" clearable :placeholder="t('rustup.sync.allFileStatuses')" class="w-[170px]" @change="loadLive">
            <el-option v-for="item in RustupSyncFileStatusOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
          <el-button :icon="'Refresh'" @click="loadLive">{{ t('common.refresh') }}</el-button>
        </div>

        <el-table :data="live.files?.items ?? []" border stripe size="small">
          <el-table-column prop="id" label="ID" width="80" />
          <el-table-column prop="upstreamUrl" :label="t('rustup.sync.upstreamUrl')" min-width="260" show-overflow-tooltip />
          <el-table-column :label="t('common.status')" width="100">
            <template #default="{ row }">
              <el-tag :type="tagTypeOf(RustupSyncFileStatusOptions, row.status)" effect="plain">
                {{ labelOf(RustupSyncFileStatusOptions, row.status) }}
              </el-tag>
            </template>
          </el-table-column>
          <el-table-column :label="t('rustup.sync.size')" width="110">
            <template #default="{ row }">{{ formatBytes(row.expectedSizeBytes) }}</template>
          </el-table-column>
          <el-table-column prop="downloadedBytes" :label="t('rustup.sync.downloadedBytes')" width="110" />
          <el-table-column prop="retryCount" :label="t('rustup.sync.retryCount')" width="80" />
          <el-table-column prop="lastError" :label="t('rustup.sync.error')" min-width="180" show-overflow-tooltip />
        </el-table>
        <div class="pager">
          <el-pagination
            v-model:current-page="filePage"
            v-model:page-size="fileSize"
            :total="live.files?.total ?? 0"
            layout="total, prev, pager, next"
            @current-change="loadLive"
          />
        </div>
      </template>
    </el-drawer>

    <el-dialog v-model="createVisible" :title="t('rustup.sync.createTitle')" width="640px">
      <el-form :model="form" label-width="auto">
        <el-form-item :label="t('rustup.sync.channel')">
          <el-select v-model="form.channel" class="w-full">
            <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.version')">
          <el-select
            v-model="form.version"
            filterable
            clearable
            :loading="versionsLoading"
            :placeholder="t('rustup.sync.versionPlaceholder')"
            class="w-full"
          >
            <el-option v-for="item in versionOptions" :key="item.version" :label="item.version" :value="item.version">
              <span>{{ item.version }}</span>
              <span class="version-hint">{{ item.hint }}</span>
            </el-option>
            <template #empty>
              <span class="version-empty">{{ versionsLoading ? t('rustup.sync.versionLoading') : t('rustup.sync.versionEmpty') }}</span>
            </template>
          </el-select>
          <span class="field-hint">{{ t('rustup.sync.versionHint') }}</span>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.syncMode')">
          <el-select v-model="form.mode" class="w-full">
            <el-option v-for="item in RustupSnapshotModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.targetPlatforms')">
          <PlatformPicker
            v-model="platformSelection"
            :platforms="platformOptions"
            :loading="catalogLoading"
            :placeholder="t('platformPicker.placeholder')"
          />
          <span class="field-hint">
            {{ t('rustup.sync.platformHint') }}
          </span>
          <el-alert v-if="platformFallback" type="info" :closable="false" show-icon class="mt-2" :title="t('rustup.sync.platformFallback')" />
        </el-form-item>
        <el-form-item :label="t('rustup.sync.includeRustup')">
          <el-switch v-model="form.includeRustup" />
          <span class="field-hint">{{ t('rustup.sync.includeRustupHint') }}</span>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.componentList')">
          <el-select
            v-model="form.components"
            multiple
            filterable
            allow-create
            default-first-option
            collapse-tags
            collapse-tags-tooltip
            :loading="catalogLoading"
            :placeholder="t('rustup.sync.componentsPlaceholder')"
            class="w-full"
          >
            <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.proxySelection')">
          <el-select v-model="form.proxySelectionMode" class="w-full">
            <el-option v-for="item in RustupProxySelectionModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
          <span class="field-hint">{{ t('rustup.sync.proxySelectionHint') }}</span>
        </el-form-item>
        <el-form-item v-if="form.proxySelectionMode === 2" :label="t('rustup.sync.proxyRepositories')">
          <el-select
            v-model="form.proxyRepositoryIds"
            multiple
            filterable
            collapse-tags
            collapse-tags-tooltip
            :loading="proxyLoading"
            :placeholder="proxyOptions.length ? t('rustup.sync.proxyRepositoriesPlaceholder') : t('rustup.sync.proxyRepositoriesEmpty')"
            class="w-full"
          >
            <el-option v-for="item in proxyOptions" :key="item.id" :label="proxyLabel(item)" :value="item.id" />
          </el-select>
        </el-form-item>
      </el-form>

      <div class="section-bar mt-3">
        <div class="section-text">
          <h4>{{ t('rustup.sync.precheckTitle') }}</h4>
          <p>{{ t('rustup.sync.precheckHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :loading="prechecking" :icon="'Connection'" @click="runPrecheck">{{ t('rustup.sync.precheckAction') }}</el-button>
        </div>
      </div>
      <el-alert
        v-if="precheck"
        class="result-block"
        :type="precheck.anySuccess ? 'success' : 'error'"
        :closable="false"
        show-icon
        :title="precheck.anySuccess ? t('rustup.sync.precheckPassed') : t('rustup.sync.precheckFailed')"
        :description="t('rustup.sync.precheckSummary', { version: precheck.requestedVersion, path: precheck.manifestPath, count: precheck.items.length })"
      />
      <el-table v-if="precheck" class="result-block" :data="precheck.items" border stripe size="small">
        <el-table-column :label="t('rustup.sync.precheckProxy')" min-width="160" show-overflow-tooltip>
          <template #default="{ row }">{{ row.proxyCode || row.proxyRepositoryId || '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="90">
          <template #default="{ row }">
            <el-tag :type="row.success ? 'success' : 'danger'" effect="plain">{{ row.success ? t('common.yes') : t('common.no') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.precheckStatusCode')" width="90">
          <template #default="{ row }">{{ row.statusCode ?? '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.precheckElapsed')" width="100">
          <template #default="{ row }">{{ row.elapsedMillis }} ms</template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.precheckVersion')" width="120">
          <template #default="{ row }">{{ row.version ?? '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.precheckFiles')" width="110">
          <template #default="{ row }">{{ row.fileCount }} / {{ row.matrixEntryCount }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.sync.precheckMessage')" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ row.message || '-' }}</template>
        </el-table-column>
      </el-table>

      <template #footer>
        <el-button @click="createVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="creating" @click="submitCreate">{{ t('common.create') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { ElMessage, ElMessageBox } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import PlatformPicker from '@/components/PlatformPicker.vue';
import {
  checkRustupMetadata,
  controlRustupSyncTask,
  createRustupSyncTask,
  deleteRustupSyncTask,
  fetchRustupSyncTaskLive,
  fetchRustupCatalog,
  fetchRustupSyncTasks,
  fetchRustupSyncVersionOptions,
  RUSTUP_CHANNELS,
  type RustupSyncTaskAction,
  type RustupSyncVersionOption
} from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import {
  RustupProxySelectionModeOptions,
  RustupSnapshotModeOptions,
  RustupSyncFileStatusOptions,
  RustupSyncTaskPhaseOptions,
  RustupSyncTaskStatusOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type {
  CreateRustupSyncRequest,
  ProxyRepositoryResponse,
  RustupMetadataCheckResponse,
  RustupPlatformResponse,
  RustupSyncTaskLiveResponse,
  RustupSyncTaskResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupSyncTasksPage' });

/** rustup 协议 code，用于筛掉只支持 Cargo 的代理仓库。 */
const RUSTUP_PROTOCOL_CODE = 2;
/** 代理仓库分页拉取的单页大小，等于后端 `DEFAULT_MAX_SIZE`。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 `total` 异常导致死循环。 */
const MAX_PROXY_PAGES = 50;

const { t } = useI18n();

const loading = ref(false);
const rows = ref<RustupSyncTaskResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const statusFilter = ref<number | undefined>(undefined);

const liveVisible = ref(false);
const live = ref<RustupSyncTaskLiveResponse | null>(null);
const filePage = ref(1);
const fileSize = ref(20);
const fileStatus = ref<number | undefined>(undefined);
let pollingInFlight = false;

const createVisible = ref(false);
const creating = ref(false);
/** 版本候选，来自版本目录。 */
const versionOptions = ref<RustupSyncVersionOption[]>([]);
const versionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let versionsLoaded = false;
/** 候选值目录（platform/component），首次开对话框时拉取一次。 */
const catalogLoading = ref(false);
const platformOptions = ref<RustupPlatformResponse[]>([]);
const componentOptions = ref<string[]>([]);
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
/** 平台候选是否来自内置白名单（尚未同步任何快照）。 */
const platformFallback = ref(false);
/** 可作为 rustup 代理的仓库，只保留启用且声明了 rustup 协议的项。 */
const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
const proxyLoading = ref(false);
/** 代理候选是否已拉取过。 */
let proxyLoaded = false;
/** 平台选择：Host 与 Target 共用同一份列表，提交时同时写入两个字段。 */
const platformSelection = ref<string[]>([]);
/** 元数据预检结果。 */
const precheck = ref<RustupMetadataCheckResponse | null>(null);
const prechecking = ref(false);
const form = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  includeRustup: true,
  components: [],
  proxySelectionMode: 1,
  proxyRepositoryIds: []
});

const liveTitle = computed(() => (live.value ? t('rustup.sync.liveTitleWithId', { id: live.value.task.id }) : t('rustup.sync.liveTitle')));

/** 计算进度百分比。 */
function percentOf(row: RustupSyncTaskResponse): number {
  const totalFiles = Number(row.totalFiles ?? 0);
  if (!totalFiles) {
    return 0;
  }
  return Math.min(100, Math.round((Number(row.finishedFiles ?? 0) / totalFiles) * 100));
}

/** 是否处于活动状态。 */
function isActive(row: RustupSyncTaskResponse): boolean {
  return [1, 2, 3, 4, 10].includes(Number(row.status));
}

/** 是否可暂停。 */
function canPause(row: RustupSyncTaskResponse): boolean {
  return Number(row.status) === 2;
}

/** 是否可恢复。 */
function canResume(row: RustupSyncTaskResponse): boolean {
  return Number(row.status) === 3;
}

/** 加载任务列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRustupSyncTasks({ status: statusFilter.value, page: page.value, size: size.value });
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 重新查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 加载实时视图。 */
async function loadLive(): Promise<void> {
  if (!live.value) {
    return;
  }
  live.value = await fetchRustupSyncTaskLive(live.value.task.id, {
    filePage: filePage.value,
    fileSize: fileSize.value,
    fileStatus: fileStatus.value
  });
}

/** 打开实时抽屉并开始轮询。 */
async function openLive(row: RustupSyncTaskResponse): Promise<void> {
  liveVisible.value = true;
  filePage.value = 1;
  live.value = { task: row } as RustupSyncTaskLiveResponse;
  await loadLive();
  startPolling();
}

/** 轮询定时器：作用域销毁时由 useIntervalFn 自动清理。 */
const pollingTimer = useIntervalFn(() => {
  if (pollingInFlight) {
    return;
  }
  if (liveVisible.value) {
    pollingInFlight = true;
    loadLive()
      .catch(() => stopPolling())
      .finally(() => {
        pollingInFlight = false;
      });
  }
}, 2000, { immediate: false });

/** 启动轮询。 */
function startPolling(): void {
  pollingTimer.resume();
}

/** 停止轮询。 */
function stopPolling(): void {
  pollingTimer.pause();
}

/** 执行控制动作。 */
async function control(row: RustupSyncTaskResponse, action: RustupSyncTaskAction): Promise<void> {
  const result = await controlRustupSyncTask(row.id, action);
  ElMessage.success(result.message || t('rustup.sync.actionSubmitted'));
  await load();
  if (liveVisible.value && live.value) {
    await loadLive();
  }
}

/** 删除任务。 */
async function remove(row: RustupSyncTaskResponse): Promise<void> {
  await ElMessageBox.confirm(t('rustup.sync.deleteConfirm', { id: row.id }), t('rustup.sync.deleteTitle'), { type: 'warning' });
  await deleteRustupSyncTask(row.id, true);
  ElMessage.success(t('rustup.sync.deleted'));
  await load();
}

/** 打开新建对话框，按需加载版本目录、候选值目录与代理候选。 */
async function openCreate(): Promise<void> {
  createVisible.value = true;
  precheck.value = null;
  void loadCatalog();
  void loadProxyOptions();
  if (versionsLoaded || versionsLoading.value) {
    return;
  }
  versionsLoading.value = true;
  try {
    versionOptions.value = await fetchRustupSyncVersionOptions();
    versionsLoaded = true;
  } finally {
    versionsLoading.value = false;
  }
}

/** 加载 host / target / 组件候选；目标矩阵为空时后端回落内置白名单。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    const catalog = await fetchRustupCatalog();
    platformOptions.value = catalog.platforms;
    platformFallback.value = catalog.platformsSource === 'builtin';
    componentOptions.value = [...new Set([...catalog.components, ...catalog.packages])].sort();
    catalogLoaded = true;
  } catch {
    // 目录不可用时保留 allow-create 手填能力，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/**
 * 加载可作为 rustup 代理的仓库。
 *
 * 只保留启用且协议包含 rustup 的项：Cargo 专用代理出现在这里会让用户选到必然失败的目标。
 */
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
    proxyOptions.value = collected.filter((item) => item.enabled && item.protocolTypes.includes(RUSTUP_PROTOCOL_CODE));
    proxyLoading.value = false;
  }
}

/** 代理仓库下拉的展示文案：名称 + 编码。 */
function proxyLabel(item: ProxyRepositoryResponse): string {
  return `${item.name} · ${item.code}`;
}

/** 切回自动模式时清空已指定的代理，避免提交无意义的 id 列表。 */
watch(
  () => form.proxySelectionMode,
  (mode) => {
    if (mode !== 2) {
      form.proxyRepositoryIds = [];
    }
    precheck.value = null;
  }
);

/** 预检结果对应一组固定的通道 / 版本 / 代理，任一项变化即视为过期。 */
watch(
  () => [form.channel, form.version, form.proxyRepositoryIds.join(',')],
  () => {
    precheck.value = null;
  }
);

/** 实时视图里的平台摘要：Host 与 Target 已是同一份选择，合并去重后展示。 */
function platformSummary(view: RustupSyncTaskLiveResponse): string {
  const merged = [...new Set([...(view.targetTriples ?? []), ...(view.hostTriples ?? [])])];
  return merged.length ? merged.join(', ') : '-';
}

/**
 * 按当前表单的通道 / 版本与代理选择预检元数据。
 *
 * 只发探测请求，不写库；代理顺序与真实拉取一致，用来在正式建任务前确认平台可用。
 */
async function runPrecheck(): Promise<void> {
  if (form.proxySelectionMode === 2 && (form.proxyRepositoryIds ?? []).length === 0) {
    ElMessage.warning(t('rustup.sync.proxyRepositoriesRequired'));
    return;
  }
  prechecking.value = true;
  try {
    precheck.value = await checkRustupMetadata({
      channel: form.channel,
      version: form.version || undefined,
      proxySelectionMode: form.proxySelectionMode,
      proxyRepositoryIds: form.proxySelectionMode === 2 ? form.proxyRepositoryIds : []
    });
  } finally {
    prechecking.value = false;
  }
}

/** 创建同步任务。 */
async function submitCreate(): Promise<void> {
  const proxyIds = form.proxyRepositoryIds ?? [];
  if (form.proxySelectionMode === 2 && proxyIds.length === 0) {
    ElMessage.warning(t('rustup.sync.proxyRepositoriesRequired'));
    return;
  }
  creating.value = true;
  try {
    const task = await createRustupSyncTask({
      ...form,
      // Host 与目标平台共用一份选择：过滤按 target 生效，rustup-init 预缓存只取有产物的子集（后端再兜一层）。
      hostTriples: platformSelection.value,
      targetTriples: platformSelection.value,
      proxyRepositoryIds: form.proxySelectionMode === 2 ? proxyIds : []
    });
    createVisible.value = false;
    ElMessage.success(t('rustup.sync.taskCreated', { id: task.id }));
    await load();
  } finally {
    creating.value = false;
  }
}

onMounted(load);
</script>
