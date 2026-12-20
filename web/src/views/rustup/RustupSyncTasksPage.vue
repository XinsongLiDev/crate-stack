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
            <span class="text-muted">{{ t('rustup.sync.fileProgress', { finished: row.finishedFiles ?? 0, total: row.totalFiles ?? 0, failed: row.failedFiles ?? 0 }) }} · {{ formatBytes(row.downloadedBytes) }} / {{ formatBytes(row.totalBytes) }}</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="380" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openLive(row)">{{ t('rustup.sync.live') }}</el-button>
            <el-button link type="primary" :disabled="!canSupplement(row)" @click="openSupplement(row)">{{ t('rustup.sync.supplement') }}</el-button>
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

    <RustupSyncTaskLiveDrawer v-model="liveVisible" :row="liveRow" @changed="load" @supplement="supplementFromLive" />

    <RustupSyncTaskCreateDialog v-model="createVisible" :source-task-id="supplementTaskId" @created="load" />
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  controlRustupSyncTask,
  deleteRustupSyncTask,
  fetchRustupSyncTasks,
  type RustupSyncTaskAction
} from '@/api/rustup';
import {
  RustupSnapshotModeOptions,
  RustupSyncTaskPhaseOptions,
  RustupSyncTaskStatusOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type { RustupSyncTaskResponse } from '@/api/types';
import { formatBytes } from '@/utils/format';
import RustupSyncTaskCreateDialog from './components/RustupSyncTaskCreateDialog.vue';
import RustupSyncTaskLiveDrawer from './components/RustupSyncTaskLiveDrawer.vue';
import { rustupTaskProgressPercent } from './rustupProgress';

defineOptions({ name: 'RustupSyncTasksPage' });

const { t } = useI18n();

const loading = ref(false);
const rows = ref<RustupSyncTaskResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const statusFilter = ref<number | undefined>(undefined);

const liveVisible = ref(false);
const liveRow = ref<RustupSyncTaskResponse | null>(null);
const createVisible = ref(false);
/** 补拉源任务 id；为空表示新建任务。 */
const supplementTaskId = ref<number | null>(null);

/** 计算进度百分比。 */
function percentOf(row: RustupSyncTaskResponse): number {
  return rustupTaskProgressPercent(row);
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

/** 是否可补拉：只有已结束且已解析出版本的任务可以追加范围。 */
function canSupplement(row: RustupSyncTaskResponse): boolean {
  return [5, 6, 7, 8, 9].includes(Number(row.status)) && Boolean((row.resolvedVersion ?? '').trim());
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

/** 打开实时抽屉。 */
function openLive(row: RustupSyncTaskResponse): void {
  liveRow.value = row;
  liveVisible.value = true;
}

/** 打开新建对话框。 */
function openCreate(): void {
  supplementTaskId.value = null;
  createVisible.value = true;
}

/** 打开补拉对话框。 */
function openSupplement(row: RustupSyncTaskResponse): void {
  supplementTaskId.value = row.id;
  createVisible.value = true;
}

/** 从实时抽屉跳转到补拉对话框。 */
function supplementFromLive(row: RustupSyncTaskResponse): void {
  liveVisible.value = false;
  openSupplement(row);
}

/** 执行控制动作。 */
async function control(row: RustupSyncTaskResponse, action: RustupSyncTaskAction): Promise<void> {
  const result = await controlRustupSyncTask(row.id, action);
  ElMessage.success(result.message || t('rustup.sync.actionSubmitted'));
  await load();
}

/** 删除任务。 */
async function remove(row: RustupSyncTaskResponse): Promise<void> {
  await ElMessageBox.confirm(t('rustup.sync.deleteConfirm', { id: row.id }), t('rustup.sync.deleteTitle'), { type: 'warning' });
  await deleteRustupSyncTask(row.id, true);
  ElMessage.success(t('rustup.sync.deleted'));
  await load();
}

onMounted(load);
</script>
