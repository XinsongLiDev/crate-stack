<template>
  <el-drawer :model-value="modelValue" :title="liveTitle" :size="appStore.mobile ? '100%' : '72%'" @update:model-value="onVisibleChange" @closed="stopPolling">
    <template v-if="live">
      <el-alert v-if="liveError" class="result-block" type="error" :closable="false" show-icon :title="liveError" />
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
        <el-button
          :disabled="!live.availableActions?.includes(1)"
          :title="!live.availableActions?.includes(1) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="control(live.task, 'pause')"
        >{{ t('rustup.sync.pause') }}</el-button>
        <el-button
          :disabled="!live.availableActions?.includes(2)"
          :title="!live.availableActions?.includes(2) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="control(live.task, 'resume')"
        >{{ t('rustup.sync.resume') }}</el-button>
        <el-button
          :disabled="!live.availableActions?.includes(3)"
          :title="!live.availableActions?.includes(3) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="control(live.task, 'stop')"
        >{{ t('rustup.sync.stop') }}</el-button>
        <el-button
          type="danger"
          :disabled="!live.availableActions?.includes(4)"
          :title="!live.availableActions?.includes(4) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="control(live.task, 'cancel')"
        >{{ t('common.cancel') }}</el-button>
        <el-button
          type="warning"
          :disabled="!live.availableActions?.includes(5)"
          :title="!live.availableActions?.includes(5) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="control(live.task, 'retry-failed')"
        >{{ t('rustup.sync.retryFailed') }}</el-button>
        <el-button
          type="primary"
          :disabled="!canSupplement(live.task)"
          :title="!canSupplement(live.task) ? t('rustup.sync.actionUnavailable') : undefined"
          @click="emit('supplement', live.task)"
        >{{ t('rustup.sync.supplement') }}</el-button>
      </div>

      <el-descriptions :column="3" border size="small">
        <el-descriptions-item :label="t('rustup.sync.requestedVersion')">{{ live.task.requestedVersion || '-' }}</el-descriptions-item>
        <el-descriptions-item :label="t('rustup.sync.resolvedVersion')">{{ live.task.resolvedVersion || '-' }}</el-descriptions-item>
        <el-descriptions-item :label="t('rustup.sync.includeRustup')">{{ live.task.includeRustup ? t('common.yes') : t('common.no') }}</el-descriptions-item>
        <el-descriptions-item :label="t('rustup.sync.targetPlatforms')">{{ platformSummary(live) }}</el-descriptions-item>
        <el-descriptions-item :label="t('rustup.sync.components')">{{ live.components?.join(', ') || '-' }}</el-descriptions-item>
      </el-descriptions>

      <div class="toolbar-actions mt-3">
        <el-select v-model="fileStatus" clearable :placeholder="t('rustup.sync.allFileStatuses')" class="w-[170px]" @change="onFileStatusChange">
          <el-option v-for="item in RustupSyncFileStatusOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
        </el-select>
        <el-button :icon="'Refresh'" @click="refreshLive">{{ t('common.refresh') }}</el-button>
      </div>

      <el-table :data="live.files?.items ?? []" border stripe size="small">
        <el-table-column prop="id" label="ID" width="80" />
        <el-table-column prop="upstreamUrl" :label="t('rustup.sync.upstreamUrl')" min-width="260" show-overflow-tooltip />
        <el-table-column :label="t('rustup.sync.lastProxy')" width="100">
          <template #default="{ row }">{{ row.lastProxyRepositoryId ? `#${row.lastProxyRepositoryId}` : '-' }}</template>
        </el-table-column>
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
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { formatProblem } from '@/api/http';
import { controlRustupSyncTask, fetchRustupSyncTaskLive, type RustupSyncTaskAction } from '@/api/rustup';
import {
  RustupSyncFileStatusOptions,
  RustupSyncTaskPhaseOptions,
  RustupSyncTaskStatusOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type { RustupSyncTaskLiveResponse, RustupSyncTaskResponse } from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupSyncTaskLiveDrawer' });

const props = defineProps<{
  /** 抽屉是否可见。 */
  modelValue: boolean;
  /** 打开实时视图时传入的列表行，用于首屏渲染。 */
  row: RustupSyncTaskResponse | null;
}>();

const emit = defineEmits<{
  /** 更新抽屉可见性。 */
  (e: 'update:modelValue', value: boolean): void;
  /** 抽屉内执行控制动作后通知父页刷新列表。 */
  (e: 'changed'): void;
  /** 请求对已结束任务发起补拉。 */
  (e: 'supplement', row: RustupSyncTaskResponse): void;
}>();

const { t } = useI18n();
const appStore = useAppStore();

const live = ref<RustupSyncTaskLiveResponse | null>(null);
const liveError = ref('');
const actionLoading = ref(false);
const filePage = ref(1);
const fileSize = ref(20);
const fileStatus = ref<number | undefined>(undefined);
let pollingInFlight = false;
let pollingFailures = 0;
let liveSequence = 0;
const MAX_POLL_FAILURES = 5;

const liveTitle = computed(() => (live.value ? t('rustup.sync.liveTitleWithId', { id: live.value.task.id }) : t('rustup.sync.liveTitle')));

/** 是否可补拉：只有已结束且已解析出版本的任务可以追加范围。 */
function canSupplement(row: RustupSyncTaskResponse): boolean {
  return [5, 6, 7, 8, 9].includes(Number(row.status)) && Boolean((row.resolvedVersion ?? '').trim());
}

/** 实时视图里的平台摘要：Host 与 Target 已是同一份选择，合并去重后展示。 */
function platformSummary(view: RustupSyncTaskLiveResponse): string {
  const merged = [...new Set([...(view.targetTriples ?? []), ...(view.hostTriples ?? [])])];
  return merged.length ? merged.join(', ') : '-';
}

/** 加载实时视图。 */
async function loadLive(): Promise<void> {
  if (!live.value) {
    return;
  }
  const sequence = ++liveSequence;
  liveError.value = '';
  try {
    const next = await fetchRustupSyncTaskLive(live.value.task.id, {
      filePage: filePage.value,
      fileSize: fileSize.value,
      fileStatus: fileStatus.value
    });
    if (sequence === liveSequence) {
      live.value = next;
    }
  } catch (error) {
    if (sequence === liveSequence) {
      liveError.value = formatProblem(error, t('rustup.sync.liveLoadFailed'));
    }
    throw error;
  }
}

/** 手动刷新实时视图。 */
function refreshLive(): void {
  void loadLive().catch(() => undefined);
}

/** 文件状态筛选变化时回到第一页。 */
function onFileStatusChange(): void {
  filePage.value = 1;
  refreshLive();
}

/** 轮询定时器：作用域销毁时由 useIntervalFn 自动清理。 */
const pollingTimer = useIntervalFn(() => {
  if (pollingInFlight) {
    return;
  }
  if (props.modelValue) {
    pollingInFlight = true;
    loadLive()
      .then(() => {
        pollingFailures = 0;
      })
      .catch(() => {
        pollingFailures += 1;
        if (pollingFailures >= MAX_POLL_FAILURES) {
          stopPolling();
        }
      })
      .finally(() => {
        pollingInFlight = false;
      });
  }
}, 2000, { immediate: false });

/** 启动轮询。 */
function startPolling(): void {
  pollingFailures = 0;
  pollingTimer.resume();
}

/** 停止轮询。 */
function stopPolling(): void {
  pollingTimer.pause();
}

/** 抽屉可见性变化。 */
function onVisibleChange(value: boolean): void {
  emit('update:modelValue', value);
}

/** 执行控制动作。 */
async function control(row: RustupSyncTaskResponse, action: RustupSyncTaskAction): Promise<void> {
  if (actionLoading.value) {
    return;
  }
  actionLoading.value = true;
  liveError.value = '';
  try {
    const result = await controlRustupSyncTask(row.id, action);
    ElMessage.success(result.message || t('rustup.sync.actionSubmitted'));
    emit('changed');
    if (props.modelValue && live.value) {
      await loadLive();
    }
  } catch (error) {
    liveError.value = formatProblem(error, t('rustup.sync.actionFailed'));
  } finally {
    actionLoading.value = false;
  }
}

watch(
  () => [props.modelValue, props.row] as const,
  async ([visible]) => {
    if (!visible || !props.row) {
      return;
    }
    filePage.value = 1;
    live.value = { task: props.row } as RustupSyncTaskLiveResponse;
    await loadLive().catch(() => undefined);
    startPolling();
  }
);
</script>
