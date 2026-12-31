<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.sync')" :title="t('rustup.sync.title')" :description="t('rustup.sync.description')" />

      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('rustup.sync.listTitle') }}</h2>
          <p>{{ t('rustup.sync.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('rustup.sync.newTask') }}</el-button>
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        </div>
      </div>

      <el-form class="query-form" label-width="auto" @submit.prevent>
        <el-form-item :label="t('common.status')">
          <el-select v-model="statusFilter" clearable :placeholder="t('rustup.sync.allStatuses')" class="w-[220px] max-w-full">
            <el-option v-for="item in RustupSyncTaskStatusOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
      </el-form>
      <div class="form-actions">
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
        <el-button :icon="'RefreshLeft'" @click="resetFilter">{{ t('common.reset') }}</el-button>
      </div>
      <el-alert v-if="listError" class="result-block" type="error" :closable="false" show-icon :title="listError" />
      <el-alert v-if="actionError" class="result-block" type="error" :closable="false" show-icon :title="actionError" />

      <el-table v-loading="loading" class="result-block" :data="rows" border stripe @row-dblclick="openLive">
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column prop="requestedVersion" :label="t('rustup.sync.requestedVersion')" min-width="130" show-overflow-tooltip />
        <el-table-column prop="resolvedVersion" :label="t('rustup.sync.resolvedVersion')" min-width="130" show-overflow-tooltip />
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
        <el-table-column :label="t('rustup.sync.progress')" min-width="220">
          <template #default="{ row }">
            <el-progress :percentage="percentOf(row)" :status="row.status === 8 ? 'exception' : row.status === 6 ? 'success' : undefined" />
            <span class="text-muted">{{ t('rustup.sync.fileProgress', { finished: row.finishedFiles ?? 0, total: row.totalFiles ?? 0, failed: row.failedFiles ?? 0 }) }} · {{ formatBytes(row.downloadedBytes) }} / {{ formatBytes(row.totalBytes) }}</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openLive(row)">{{ t('rustup.sync.live') }}</el-button>
              <el-button v-if="hasAction(row, ACTION_PAUSE)" link type="primary" @click="control(row, 'pause')">{{ t('rustup.sync.pause') }}</el-button>
              <el-button v-else-if="hasAction(row, ACTION_RESUME)" link type="primary" @click="control(row, 'resume')">{{ t('rustup.sync.resume') }}</el-button>
              <el-button v-else-if="hasAction(row, ACTION_STOP)" link type="warning" @click="control(row, 'stop')">{{ t('rustup.sync.stop') }}</el-button>
              <el-button v-else-if="canSupplement(row)" link type="primary" @click="openSupplement(row)">{{ t('rustup.sync.supplement') }}</el-button>
              <el-dropdown v-if="hasAction(row, ACTION_STOP) && (hasAction(row, ACTION_PAUSE) || hasAction(row, ACTION_RESUME))" trigger="click" @command="(command) => handleRowCommand(row, command)">
                <el-button link type="primary">
                  {{ t('common.more') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="stop">{{ t('rustup.sync.stop') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button v-if="hasAction(row, ACTION_DELETE)" link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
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
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="onSizeChange"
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
import { formatProblem } from '@/api/http';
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
import { useAppStore } from '@/store/app';
import { formatBytes } from '@/utils/format';
import RustupSyncTaskCreateDialog from './components/RustupSyncTaskCreateDialog.vue';
import RustupSyncTaskLiveDrawer from './components/RustupSyncTaskLiveDrawer.vue';
import { rustupTaskProgressPercent } from './rustupProgress';

defineOptions({ name: 'RustupSyncTasksPage' });

const { t } = useI18n();
const appStore = useAppStore();

const loading = ref(false);
const listError = ref('');
const actionError = ref('');
const actionLoading = ref(false);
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

const ACTION_PAUSE = 1;
const ACTION_RESUME = 2;
const ACTION_STOP = 3;
const ACTION_DELETE = 6;

/** 服务端是否声明了该动作。 */
function hasAction(row: RustupSyncTaskResponse, action: number): boolean {
  return Array.isArray(row.availableActions) && row.availableActions.includes(action);
}

/** 是否可补拉：只有已结束且已解析出版本的任务可以追加范围。 */
function canSupplement(row: RustupSyncTaskResponse): boolean {
  return [5, 6, 7, 8, 9].includes(Number(row.status)) && Boolean((row.resolvedVersion ?? '').trim());
}

/** 加载任务列表。 */
async function load(): Promise<void> {
  listError.value = '';
  loading.value = true;
  try {
    const result = await fetchRustupSyncTasks({ status: statusFilter.value, page: page.value, size: size.value });
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } catch (error) {
    listError.value = formatProblem(error, t('rustup.sync.listLoadFailed'));
  } finally {
    loading.value = false;
  }
}

/** 每页条数变化时回到第一页。 */
function onSizeChange(): void {
  page.value = 1;
  void load();
}

/** 重新查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 重置状态筛选。 */
function resetFilter(): void {
  statusFilter.value = undefined;
  search();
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
  if (actionLoading.value) {
    return;
  }
  actionError.value = '';
  actionLoading.value = true;
  try {
    const result = await controlRustupSyncTask(row.id, action);
    ElMessage.success(result.message || t('rustup.sync.actionSubmitted'));
    await load();
  } catch (error) {
    actionError.value = formatProblem(error, t('rustup.sync.actionFailed'));
  } finally {
    actionLoading.value = false;
  }
}

/** 处理行内更多菜单动作。 */
function handleRowCommand(row: RustupSyncTaskResponse, command: string | number | object): void {
  const action = String(command);
  if (action === 'stop') {
    void control(row, 'stop');
  }
}

/** 删除任务。 */
async function remove(row: RustupSyncTaskResponse): Promise<void> {
  if (actionLoading.value) {
    return;
  }
  actionError.value = '';
  try {
    await ElMessageBox.confirm(t('rustup.sync.deleteConfirm', { id: row.id }), t('rustup.sync.deleteTitle'), { type: 'warning' });
  } catch {
    return;
  }
  actionLoading.value = true;
  try {
    await deleteRustupSyncTask(row.id, true);
    ElMessage.success(t('rustup.sync.deleted'));
    await load();
  } catch (error) {
    actionError.value = formatProblem(error, t('rustup.sync.deleteFailed'));
  } finally {
    actionLoading.value = false;
  }
}

onMounted(load);
</script>
