<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Sync" title="同步任务" description="按通道或版本从上游拉取工具链，可暂停、恢复、停止与重试失败文件。">
        <el-select v-model="statusFilter" clearable placeholder="全部状态" style="width: 160px" @change="search">
          <el-option v-for="item in RustupSyncTaskStatusOptions" :key="item.code" :label="item.label" :value="item.code" />
        </el-select>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建同步任务</el-button>
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
      </PanelHeading>

      <el-table v-loading="loading" :data="rows" border stripe @row-dblclick="openLive">
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column prop="requestedVersion" label="请求版本" min-width="130" />
        <el-table-column prop="resolvedVersion" label="解析版本" min-width="130" />
        <el-table-column label="模式" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSnapshotModeOptions, row.syncMode)" effect="plain">
              {{ labelOf(RustupSnapshotModeOptions, row.syncMode) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSyncTaskStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupSyncTaskStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="阶段" width="100">
          <template #default="{ row }">{{ labelOf(RustupSyncTaskPhaseOptions, row.phase) }}</template>
        </el-table-column>
        <el-table-column label="进度" min-width="180">
          <template #default="{ row }">
            <el-progress :percentage="percentOf(row)" :status="row.status === 8 ? 'exception' : row.status === 6 ? 'success' : undefined" />
            <span class="text-muted">{{ row.finishedFiles ?? 0 }} / {{ row.totalFiles ?? 0 }} · 失败 {{ row.failedFiles ?? 0 }}</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="290" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openLive(row)">实时</el-button>
            <el-button link type="primary" :disabled="!canPause(row)" @click="control(row, 'pause')">暂停</el-button>
            <el-button link type="primary" :disabled="!canResume(row)" @click="control(row, 'resume')">恢复</el-button>
            <el-button link type="warning" :disabled="!isActive(row)" @click="control(row, 'stop')">停止</el-button>
            <el-button link type="danger" @click="remove(row)">删除</el-button>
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
            <div class="metric-label">状态</div>
            <div class="metric-value">{{ labelOf(RustupSyncTaskStatusOptions, live.task.status) }}</div>
            <div class="metric-hint">{{ labelOf(RustupSyncTaskPhaseOptions, live.task.phase) }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">总进度</div>
            <div class="metric-value">{{ live.progressPercent ?? 0 }}%</div>
            <div class="metric-hint">{{ formatBytes(live.task.downloadedBytes) }} / {{ formatBytes(live.task.totalBytes) }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">文件</div>
            <div class="metric-value">{{ live.fileCounts?.downloaded ?? 0 }} / {{ live.fileCounts?.total ?? 0 }}</div>
            <div class="metric-hint">失败 {{ live.fileCounts?.failed ?? 0 }} · 跳过 {{ live.fileCounts?.skipped ?? 0 }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">服务器时间</div>
            <div class="metric-value">{{ formatDateTime(live.serverTime) }}</div>
            <div class="metric-hint">每 2 秒自动刷新</div>
          </div>
        </div>

        <div class="toolbar-actions">
          <el-button :disabled="!live.availableActions?.includes(1)" @click="control(live.task, 'pause')">暂停</el-button>
          <el-button :disabled="!live.availableActions?.includes(2)" @click="control(live.task, 'resume')">恢复</el-button>
          <el-button :disabled="!live.availableActions?.includes(3)" @click="control(live.task, 'stop')">停止</el-button>
          <el-button type="danger" :disabled="!live.availableActions?.includes(4)" @click="control(live.task, 'cancel')">取消</el-button>
          <el-button type="warning" :disabled="!live.availableActions?.includes(5)" @click="control(live.task, 'retry-failed')">重试失败</el-button>
        </div>

        <el-descriptions :column="3" border size="small">
          <el-descriptions-item label="请求版本">{{ live.task.requestedVersion || '-' }}</el-descriptions-item>
          <el-descriptions-item label="解析版本">{{ live.task.resolvedVersion || '-' }}</el-descriptions-item>
          <el-descriptions-item label="包含 rustup">{{ live.task.includeRustup ? '是' : '否' }}</el-descriptions-item>
          <el-descriptions-item label="Host">{{ live.hostTriples?.join(', ') || '-' }}</el-descriptions-item>
          <el-descriptions-item label="Target">{{ live.targetTriples?.join(', ') || '-' }}</el-descriptions-item>
          <el-descriptions-item label="组件">{{ live.components?.join(', ') || '-' }}</el-descriptions-item>
        </el-descriptions>

        <div class="toolbar-actions" style="margin-top: 12px">
          <el-select v-model="fileStatus" clearable placeholder="全部文件状态" style="width: 170px" @change="loadLive">
            <el-option v-for="item in RustupSyncFileStatusOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
          <el-button :icon="'Refresh'" @click="loadLive">刷新</el-button>
        </div>

        <el-table :data="live.files?.items ?? []" border stripe size="small">
          <el-table-column prop="id" label="ID" width="80" />
          <el-table-column prop="upstreamUrl" label="上游地址" min-width="260" show-overflow-tooltip />
          <el-table-column label="状态" width="100">
            <template #default="{ row }">
              <el-tag :type="tagTypeOf(RustupSyncFileStatusOptions, row.status)" effect="plain">
                {{ labelOf(RustupSyncFileStatusOptions, row.status) }}
              </el-tag>
            </template>
          </el-table-column>
          <el-table-column label="大小" width="110">
            <template #default="{ row }">{{ formatBytes(row.expectedSizeBytes) }}</template>
          </el-table-column>
          <el-table-column prop="downloadedBytes" label="已下载" width="110" />
          <el-table-column prop="retryCount" label="重试" width="80" />
          <el-table-column prop="lastError" label="错误" min-width="180" show-overflow-tooltip />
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

    <el-dialog v-model="createVisible" title="新建同步任务" width="640px">
      <el-form :model="form" label-width="110px">
        <el-form-item label="通道">
          <el-select v-model="form.channel" style="width: 100%">
            <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="指定版本">
          <el-select
            v-model="form.version"
            filterable
            clearable
            :loading="versionsLoading"
            placeholder="留空则按通道解析最新版本"
            style="width: 100%"
          >
            <el-option v-for="item in versionOptions" :key="item.version" :label="item.version" :value="item.version">
              <span>{{ item.version }}</span>
              <span class="version-hint">{{ item.hint }}</span>
            </el-option>
            <template #empty>
              <span class="version-empty">{{ versionsLoading ? '版本目录加载中…' : '版本目录暂无可用版本' }}</span>
            </template>
          </el-select>
          <span class="field-hint">来自版本目录，只列出可同步的版本；留空则按通道解析</span>
        </el-form-item>
        <el-form-item label="同步模式">
          <el-select v-model="form.mode" style="width: 100%">
            <el-option v-for="item in RustupSnapshotModeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="目标平台">
          <el-select
            v-model="form.target"
            filterable
            clearable
            :loading="catalogLoading"
            placeholder="留空表示不按平台过滤"
            style="width: 100%"
          >
            <el-option v-for="item in targetOptions" :key="item" :label="item" :value="item" />
            <template #empty>
              <span class="version-empty">{{ catalogLoading ? '平台目录加载中…' : '尚未同步任何快照，暂无平台候选' }}</span>
            </template>
          </el-select>
          <span class="field-hint">来自已同步快照的目标矩阵；与下方 Target 列表等价，二者都留空表示不限平台</span>
        </el-form-item>
        <el-form-item label="包含 rustup">
          <el-switch v-model="form.includeRustup" />
        </el-form-item>
        <el-form-item label="Host 列表">
          <el-select
            v-model="form.hostTriples"
            multiple
            filterable
            allow-create
            default-first-option
            collapse-tags
            collapse-tags-tooltip
            :loading="catalogLoading"
            placeholder="不选表示不限 host"
            style="width: 100%"
          >
            <el-option v-for="item in hostOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="Target 列表">
          <el-select
            v-model="form.targetTriples"
            multiple
            filterable
            allow-create
            default-first-option
            collapse-tags
            collapse-tags-tooltip
            :loading="catalogLoading"
            placeholder="不选表示不限 target"
            style="width: 100%"
          >
            <el-option v-for="item in targetOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="组件列表">
          <el-select
            v-model="form.components"
            multiple
            filterable
            allow-create
            default-first-option
            collapse-tags
            collapse-tags-tooltip
            :loading="catalogLoading"
            placeholder="不选表示全部组件"
            style="width: 100%"
          >
            <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="代理选择">
          <el-select v-model="form.proxySelectionMode" style="width: 100%">
            <el-option v-for="item in RustupProxySelectionModeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">取消</el-button>
        <el-button type="primary" :loading="creating" @click="submitCreate">创建</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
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
  tagTypeOf
} from '@/api/enums';
import type { CreateRustupSyncRequest, RustupSyncTaskLiveResponse, RustupSyncTaskResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupSyncTasksPage' });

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

const createVisible = ref(false);
const creating = ref(false);
/** 版本候选，来自版本目录。 */
const versionOptions = ref<RustupSyncVersionOption[]>([]);
const versionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let versionsLoaded = false;
/** 候选值目录（host/target/component），首次开对话框时拉取一次。 */
const catalogLoading = ref(false);
const hostOptions = ref<string[]>([]);
const targetOptions = ref<string[]>([]);
const componentOptions = ref<string[]>([]);
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
const form = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  target: '',
  includeRustup: true,
  hostTriples: [],
  targetTriples: [],
  components: [],
  proxySelectionMode: 1
});

const liveTitle = computed(() => (live.value ? `同步任务 #${live.value.task.id} 实时视图` : '同步任务实时视图'));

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
    if (liveVisible.value) {
      loadLive().catch(() => stopPolling());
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
  ElMessage.success(result.message || '操作已提交');
  await load();
  if (liveVisible.value && live.value) {
    await loadLive();
  }
}

/** 删除任务。 */
async function remove(row: RustupSyncTaskResponse): Promise<void> {
  await ElMessageBox.confirm(`确认删除同步任务 #${row.id}？`, '删除任务', { type: 'warning' });
  await deleteRustupSyncTask(row.id, true);
  ElMessage.success('已删除');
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
    hostOptions.value = catalog.hosts;
    targetOptions.value = catalog.targets;
    componentOptions.value = [...new Set([...catalog.components, ...catalog.packages])].sort();
    catalogLoaded = true;
  } catch {
    // 目录不可用时保留 allow-create 手填能力，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/** 创建同步任务。 */
async function submitCreate(): Promise<void> {
  creating.value = true;
  try {
    const task = await createRustupSyncTask({ ...form });
    createVisible.value = false;
    ElMessage.success(`已创建同步任务 #${task.id}`);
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
