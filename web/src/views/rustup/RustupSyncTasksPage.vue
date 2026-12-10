<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.sync')" :title="t('rustup.sync.title')" :description="t('rustup.sync.description')">
        <el-select v-model="statusFilter" clearable :placeholder="t('rustup.sync.allStatuses')" style="width: 160px" @change="search">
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

        <div class="toolbar-actions" style="margin-top: 12px">
          <el-select v-model="fileStatus" clearable :placeholder="t('rustup.sync.allFileStatuses')" style="width: 170px" @change="loadLive">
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
          <el-select v-model="form.channel" style="width: 100%">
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
            style="width: 100%"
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
          <el-select v-model="form.mode" style="width: 100%">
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
            style="width: 100%"
          >
            <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.sync.proxySelection')">
          <el-select v-model="form.proxySelectionMode" style="width: 100%">
            <el-option v-for="item in RustupProxySelectionModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="creating" @click="submitCreate">{{ t('common.create') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import PlatformPicker from '@/components/PlatformPicker.vue';
import {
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
  RustupPlatformResponse,
  RustupSyncTaskLiveResponse,
  RustupSyncTaskResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupSyncTasksPage' });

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
let timer: number | undefined;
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
/** 平台选择：Host 与 Target 共用同一份列表，提交时同时写入两个字段。 */
const platformSelection = ref<string[]>([]);
const form = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  includeRustup: true,
  components: [],
  proxySelectionMode: 1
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

/** 启动轮询。 */
function startPolling(): void {
  stopPolling();
  timer = window.setInterval(() => {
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
  }, 2000);
}

/** 停止轮询。 */
function stopPolling(): void {
  if (timer) {
    window.clearInterval(timer);
    timer = undefined;
  }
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

/** 打开新建对话框，按需加载版本目录与候选值目录。 */
async function openCreate(): Promise<void> {
  createVisible.value = true;
  void loadCatalog();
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

/** 加载 host / target / 组件候选，来源是已同步快照的目标矩阵。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    const catalog = await fetchRustupCatalog();
    platformOptions.value = catalog.platforms;
    componentOptions.value = [...new Set([...catalog.components, ...catalog.packages])].sort();
    catalogLoaded = true;
  } catch {
    // 目录不可用时保留 allow-create 手填能力，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/** 实时视图里的平台摘要：Host 与 Target 已是同一份选择，合并去重后展示。 */
function platformSummary(view: RustupSyncTaskLiveResponse): string {
  const merged = [...new Set([...(view.targetTriples ?? []), ...(view.hostTriples ?? [])])];
  return merged.length ? merged.join(', ') : '-';
}

/** 创建同步任务。 */
async function submitCreate(): Promise<void> {
  creating.value = true;
  try {
    const task = await createRustupSyncTask({
      ...form,
      // Host 与目标平台共用一份选择：过滤按 target 生效，rustup-init 预缓存只取有产物的子集（后端再兜一层）。
      hostTriples: platformSelection.value,
      targetTriples: platformSelection.value
    });
    createVisible.value = false;
    ElMessage.success(t('rustup.sync.taskCreated', { id: task.id }));
    await load();
  } finally {
    creating.value = false;
  }
}

onMounted(load);
onBeforeUnmount(stopPolling);
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}
</style>
