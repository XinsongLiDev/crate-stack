<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.jobs')" :title="t('ops.jobs.title')" :description="t('ops.jobs.description')" />

      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('ops.jobs.listTitle') }}</h2>
          <p>{{ t('ops.jobs.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button type="primary" :icon="'Plus'" @click="openCreateSync">{{ t('ops.jobs.newSync') }}</el-button>
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        </div>
      </div>

      <el-form class="query-form" label-width="auto" @submit.prevent="search">
        <el-form-item :label="t('common.type')">
          <el-select v-model="typeFilter" clearable :placeholder="t('ops.jobs.allTypes')" class="w-[220px] max-w-full">
            <el-option v-for="item in JobTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
      </el-form>
      <div class="form-actions">
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
        <el-button :icon="'RefreshLeft'" @click="resetFilter">{{ t('common.reset') }}</el-button>
      </div>

      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column prop="id" label="ID" width="90" />
        <el-table-column :label="t('common.type')" width="140">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobTypeOptions, row.type)" effect="plain">{{ labelOf(JobTypeOptions, row.type) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="title" :label="t('ops.jobs.columnTitle')" min-width="180" show-overflow-tooltip />
        <el-table-column :label="t('ops.jobs.progress')" min-width="200">
          <template #default="{ row }">
            <el-progress :percentage="Number(row.progress ?? 0)" :status="Number(row.status) === 4 ? 'exception' : Number(row.status) === 3 ? 'success' : undefined" />
          </template>
        </el-table-column>
        <el-table-column :label="t('common.createdAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="160" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openDetail(row)">{{ t('common.detail') }}</el-button>
              <el-button v-if="canCancel(row)" link type="danger" @click="cancel(row)">{{ t('common.cancel') }}</el-button>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else-if="!loading" :description="t('ops.jobs.empty')" :image-size="70" class="result-block" />
      <div v-if="rows.length" class="pager">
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

    <el-drawer v-model="detailVisible" :title="t('ops.jobs.drawerTitle', { id: current?.id ?? '' })" :size="appStore.mobile ? '100%' : '55%'">
      <template v-if="current">
        <div class="toolbar-actions mb-3">
          <el-button :icon="'Refresh'" :loading="detailLoading" @click="refreshDetail">{{ t('ops.jobs.refreshDetail') }}</el-button>
          <el-switch v-model="detailAutoRefresh" :active-text="t('ops.jobs.autoRefresh')" />
          <el-tag v-if="current.progress !== null" effect="plain">{{ t('ops.jobs.progressValue', { percent: current.progress }) }}</el-tag>
        </div>
        <el-descriptions :column="appStore.mobile ? 1 : 2" border size="small">
          <el-descriptions-item :label="t('common.type')">{{ labelOf(JobTypeOptions, current.type) }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.status')">{{ labelOf(JobStatusOptions, current.status) }}</el-descriptions-item>
          <el-descriptions-item :label="t('ops.jobs.columnTitle')" :span="2">{{ current.title || '-' }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.createdAt')">{{ formatDateTime(current.createdAt) }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.updatedAt')">{{ formatDateTime(current.updatedAt) }}</el-descriptions-item>
          <el-descriptions-item :label="t('ops.jobs.errorMessage')" :span="2">
            <span :class="{ 'danger-text': !!current.errorMessage }">{{ current.errorMessage || '-' }}</span>
          </el-descriptions-item>
        </el-descriptions>
        <el-divider content-position="left">{{ t('ops.jobs.requestParams') }}</el-divider>
        <pre class="json-block max-h-[320px]">{{ pretty(current.requestJson) }}</pre>
        <el-divider content-position="left">{{ t('ops.jobs.result') }}</el-divider>
        <pre class="json-block max-h-[320px]">{{ pretty(current.resultJson) }}</pre>
      </template>
    </el-drawer>

    <el-dialog
      v-model="syncVisible"
      :title="t('ops.jobs.syncDialogTitle')"
      :width="appStore.mobile ? '92%' : '560px'"
      :close-on-click-modal="false"
    >
      <el-form ref="syncFormRef" :model="syncForm" :rules="syncRules" label-width="auto" @submit.prevent>
        <el-form-item :label="t('ops.jobs.channel')" prop="channel">
          <el-select v-model="syncForm.channel" class="w-full">
            <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('ops.jobs.version')">
          <el-select
            v-model="syncForm.version"
            filterable
            clearable
            :loading="syncVersionsLoading"
            :placeholder="t('ops.jobs.versionPlaceholder')"
            class="w-full"
          >
            <el-option v-for="item in syncVersionOptions" :key="item.version" :label="item.version" :value="item.version">
              <span>{{ item.version }}</span>
              <span class="version-hint">{{ item.hint }}</span>
            </el-option>
            <template #empty>
              <span class="version-empty">{{ syncVersionsLoading ? t('ops.jobs.versionLoading') : t('ops.jobs.versionEmpty') }}</span>
            </template>
          </el-select>
        </el-form-item>
        <el-form-item :label="t('ops.jobs.syncMode')">
          <el-select v-model="syncForm.mode" class="w-full">
            <el-option v-for="item in RustupSnapshotModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('ops.jobs.targetPlatforms')" prop="targetTriples">
          <PlatformPicker
            v-model="syncForm.targetTriples"
            :platforms="platformOptions"
            :loading="catalogLoading"
            :placeholder="t('platformPicker.placeholder')"
          />
        </el-form-item>
      </el-form>
      <el-alert type="info" :closable="false" show-icon>
        {{ t('ops.jobs.syncAlertPart1') }} <code>POST /api/jobs/rustup-sync</code>{{ t('ops.jobs.syncAlertPart2') }}
        <code>DEPLOYMENT_ONLINE_RUSTUP_DISABLED</code>{{ t('ops.jobs.syncAlertPart3') }}
      </el-alert>
      <template #footer>
        <el-button @click="syncVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="syncCreating" @click="submitSync">{{ t('common.create') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref, watch } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import PlatformPicker from '@/components/PlatformPicker.vue';
import { useAppStore } from '@/store/app';
import { createRustupSyncJob, fetchJob, fetchJobs } from '@/api/job';
import { fetchRustupCatalog, fetchRustupSyncVersionOptions, RUSTUP_CHANNELS, type RustupSyncVersionOption } from '@/api/rustup';
import { cancelLocalScanTask } from '@/api/localScan';
import { JobStatusOptions, JobTypeOptions, RustupSnapshotModeOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type { CreateRustupSyncRequest, JobResponse, RustupPlatformResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'JobsPage' });

const { t } = useI18n();
const appStore = useAppStore();

/** 详情自动刷新间隔（毫秒）。 */
const DETAIL_POLL_INTERVAL = 2000;

const loading = ref(false);
const detailLoading = ref(false);
const rows = ref<JobResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const typeFilter = ref<number | undefined>(undefined);
const detailVisible = ref(false);
const detailAutoRefresh = ref(true);
const current = ref<JobResponse | null>(null);

let detailPollingInFlight = false;

const syncVisible = ref(false);
const syncCreating = ref(false);
const syncFormRef = ref<FormInstance>();
/** 版本候选，来自版本目录。 */
const syncVersionOptions = ref<RustupSyncVersionOption[]>([]);
const syncVersionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let syncVersionsLoaded = false;
/** 平台候选，来自候选值目录的三维拆解。 */
const platformOptions = ref<RustupPlatformResponse[]>([]);
const catalogLoading = ref(false);
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
const syncForm = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  targetTriples: []
});
const syncRules = computed<FormRules>(() => ({
  channel: [{ required: true, message: t('ops.jobs.channelRequired'), trigger: 'change' }],
  targetTriples: [
    {
      validator: (_rule, value, callback) => {
        if (syncForm.mode === 2 && (!Array.isArray(value) || value.length === 0)) {
          callback(new Error(t('ops.jobs.targetPlatformsRequired')));
          return;
        }
        callback();
      },
      trigger: 'change'
    }
  ]
}));

/** 打开新建对话框，按需加载版本目录。 */
async function openCreateSync(): Promise<void> {
  syncVisible.value = true;
  void nextTick(() => syncFormRef.value?.clearValidate());
  void loadCatalog();
  if (syncVersionsLoaded || syncVersionsLoading.value) {
    return;
  }
  syncVersionsLoading.value = true;
  try {
    syncVersionOptions.value = await fetchRustupSyncVersionOptions();
    syncVersionsLoaded = true;
  } finally {
    syncVersionsLoading.value = false;
  }
}

/** 加载目标平台候选，来源是已同步快照的目标矩阵。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    platformOptions.value = (await fetchRustupCatalog()).platforms;
    catalogLoaded = true;
  } catch {
    // 目录不可用时仍可留空提交，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/** 通过任务域创建 rustup 同步任务，成功后直接打开任务详情。 */
async function submitSync(): Promise<void> {
  const valid = await syncFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  syncCreating.value = true;
  try {
    const job = await createRustupSyncJob({
      channel: syncForm.channel || undefined,
      version: syncForm.version || undefined,
      mode: syncForm.mode,
      targetTriples: syncForm.targetTriples
    });
    syncVisible.value = false;
    ElMessage.success(t('ops.jobs.taskCreated', { id: job.id }));
    await load();
    current.value = job;
    detailVisible.value = true;
  } finally {
    syncCreating.value = false;
  }
}

/** 目标平台或同步模式变化后清除就近校验提示。 */
watch(
  () => [syncForm.mode, syncForm.targetTriples.length],
  () => {
    void syncFormRef.value?.clearValidate('targetTriples');
  }
);

/**
 * 是否可取消。
 *
 * 后端只对本地导入扫描任务（JobType=5）暴露取消端点
 * POST /api/local-scans/tasks/{jobId}/cancel；Rustup 同步任务需在同步任务页按其 taskId 取消。
 */
function canCancel(row: JobResponse): boolean {
  return Number(row.type) === 5 && [1, 2].includes(Number(row.status));
}

/** 刷新详情。 */
async function refreshDetail(): Promise<void> {
  if (!current.value) {
    return;
  }
  detailLoading.value = true;
  try {
    current.value = await fetchJob(current.value.id);
    if (!canCancel(current.value)) {
      stopDetailPolling();
    }
  } finally {
    detailLoading.value = false;
  }
}

/** 取消任务。 */
async function cancel(row: JobResponse): Promise<void> {
  await ElMessageBox.confirm(t('ops.jobs.cancelConfirm', { id: row.id }), t('ops.jobs.cancelTitle'), { type: 'warning' });
  await cancelLocalScanTask(row.id);
  ElMessage.success(t('ops.jobs.cancelSubmitted'));
  await load();
}

/** 详情轮询定时器：作用域销毁时由 useIntervalFn 自动清理。 */
const detailTimer = useIntervalFn(() => {
  if (!detailVisible.value || !current.value || !canCancel(current.value)) {
    stopDetailPolling();
    return;
  }
  if (detailPollingInFlight) {
    return;
  }
  detailPollingInFlight = true;
  void refreshDetail().finally(() => {
    detailPollingInFlight = false;
  });
}, DETAIL_POLL_INTERVAL, { immediate: false });

/** 启动详情轮询。 */
function startDetailPolling(): void {
  if (!detailAutoRefresh.value) {
    return;
  }
  detailTimer.resume();
}

/** 停止详情轮询。 */
function stopDetailPolling(): void {
  detailTimer.pause();
}

watch(detailVisible, (visible) => {
  if (visible) {
    startDetailPolling();
  } else {
    stopDetailPolling();
  }
});

/** 格式化 JSON 文本。 */
function pretty(value: string | null | undefined): string {
  if (!value) {
    return '-';
  }
  try {
    return JSON.stringify(JSON.parse(value), null, 2);
  } catch {
    return value;
  }
}

/** 加载任务列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchJobs({ type: typeFilter.value, page: page.value, size: size.value });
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

/** 重置类型筛选并重新查询。 */
function resetFilter(): void {
  typeFilter.value = undefined;
  search();
}

/** 打开任务详情。 */
function openDetail(row: JobResponse): void {
  current.value = row;
  detailVisible.value = true;
}

onMounted(load);
</script>
