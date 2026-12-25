<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.localScan')" :title="t('ops.localScan.title')" :description="t('ops.localScan.description')" />

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('ops.localScan.tasksTitle')" name="tasks">
          <section class="section-bar">
            <div class="section-text">
              <h2>{{ t('ops.localScan.tasksTitle') }}</h2>
              <p>{{ t('ops.localScan.tasksDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="loadingTasks" @click="loadTasks">{{ t('ops.localScan.refreshTasks') }}</el-button>
            </div>
          </section>
          <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent="createTask">
            <el-form-item :label="t('ops.localScan.scanType')">
              <el-select v-model="taskForm.scanType" class="w-[180px] max-w-full">
                <el-option v-for="item in LocalScanTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('ops.localScan.rootPath')">
              <el-input v-model="taskForm.rootPath" :placeholder="t('common.optional')" class="w-[280px] max-w-full" />
            </el-form-item>
            <el-form-item :label="t('ops.localScan.dryRun')">
              <el-switch v-model="taskForm.dryRun" />
            </el-form-item>
          </el-form>
          <div class="form-actions">
            <el-button type="primary" :icon="'Plus'" :loading="creating" @click="createTask">{{ t('ops.localScan.createTask') }}</el-button>
          </div>

          <el-table v-if="tasks.length || loadingTasks" v-loading="loadingTasks" :data="tasks" border stripe size="small" class="result-block">
            <el-table-column prop="id" :label="t('ops.localScan.taskId')" width="100" />
            <el-table-column :label="t('common.status')" width="110">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('ops.localScan.progress')" min-width="200">
              <template #default="{ row }"><el-progress :percentage="Number(row.progress ?? 0)" /></template>
            </el-table-column>
            <el-table-column prop="title" :label="t('ops.localScan.titleColumn')" min-width="160" show-overflow-tooltip />
            <el-table-column :label="t('common.actions')" width="160" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" @click="refreshTask(row)">{{ t('common.refresh') }}</el-button>
                  <el-button
                    link
                    type="danger"
                    :disabled="[3, 4, 5].includes(Number(row.status))"
                    :title="[3, 4, 5].includes(Number(row.status)) ? t('ops.localScan.cancelUnavailable') : undefined"
                    @click="cancelTask(row)"
                  >{{ t('common.cancel') }}</el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('ops.localScan.noTasks')" :image-size="70" class="result-block" />
        </el-tab-pane>

        <el-tab-pane :label="t('ops.localScan.manualTitle')" name="manual">
          <section class="section-bar">
            <div class="section-text">
              <h2>{{ t('ops.localScan.manualTitle') }}</h2>
              <p>{{ t('ops.localScan.manualDescription') }}</p>
            </div>
          </section>
          <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent>
            <el-form-item :label="t('ops.localScan.rootPath')">
              <el-input v-model="rootPath" :placeholder="t('ops.localScan.rootPathPlaceholder')" class="w-[320px] max-w-full" />
            </el-form-item>
            <el-form-item :label="t('ops.localScan.dryRun')">
              <el-switch v-model="dryRun" />
            </el-form-item>
          </el-form>
          <div class="form-actions">
            <el-button type="primary" :icon="'Search'" :loading="scanning" @click="runScan('import')">{{ t('ops.localScan.scanInbox') }}</el-button>
            <el-dropdown
              trigger="click"
              :disabled="scanning"
              :title="scanning ? t('ops.localScan.scanBusy') : undefined"
              @command="handleScanCommand"
            >
              <el-button :disabled="scanning">
                {{ t('ops.localScan.moreActions') }}
                <el-icon class="ml-1"><ArrowDown /></el-icon>
              </el-button>
              <template #dropdown>
                <el-dropdown-menu>
                  <el-dropdown-item command="metadata" :disabled="!storageReady">{{ t('ops.localScan.rebuildMetadata') }}</el-dropdown-item>
                  <el-dropdown-item command="storage" :disabled="!storageReady">{{ t('ops.localScan.reconcileStorage') }}</el-dropdown-item>
                </el-dropdown-menu>
              </template>
            </el-dropdown>
          </div>
          <p class="field-hint">{{ t('ops.localScan.storageHint') }}</p>

          <div v-if="scanning" class="result-block">
            <el-alert type="info" show-icon :closable="false" :title="t('ops.localScan.syncRunning', { action: scanningTitle })">
              <p>{{ t('ops.localScan.syncRunningHint') }}</p>
              <el-progress :percentage="50" :indeterminate="true" class="mt-2" />
            </el-alert>
          </div>

          <div v-if="scanError" class="result-block">
            <el-alert type="error" show-icon :closable="false" :title="scanError.title">
              <p>{{ scanError.detail }}</p>
              <p class="field-hint">{{ t('ops.localScan.errorMeta', { code: scanError.code || '-', requestId: scanError.requestId || '-' }) }}</p>
            </el-alert>
          </div>

          <div v-if="result" class="result-block">
            <div class="metric-grid">
              <div class="metric-card">
                <div class="metric-label">{{ t('ops.localScan.scannedFiles') }}</div>
                <div class="metric-value">{{ result.scannedFiles }}</div>
                <div class="metric-hint">{{ t('ops.localScan.elapsed', { ms: result.durationMillis }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('ops.localScan.imported') }}</div>
                <div class="metric-value">{{ result.imported }}</div>
                <div class="metric-hint">{{ t('ops.localScan.skippedFailed', { skipped: result.skipped, failed: result.failed }) }} · {{ t('ops.localScan.conflictsCount', { conflicts: result.conflicts }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('ops.localScan.movedCopied') }}</div>
                <div class="metric-value">{{ result.moved }} / {{ result.copied }}</div>
                <div class="metric-hint">{{ t('ops.localScan.deletedCount', { deleted: result.deleted }) }}</div>
              </div>
              <div class="metric-card">
                <div class="metric-label">{{ t('ops.localScan.items') }}</div>
                <div class="metric-value">{{ result.totalItems }}</div>
                <div class="metric-hint">{{ result.itemsTruncated ? t('ops.localScan.resultTruncated') : t('ops.localScan.resultComplete') }}</div>
              </div>
            </div>
            <el-table v-if="result.items?.length" :data="result.items" border stripe size="small" class="mt-3">
              <el-table-column prop="path" :label="t('ops.localScan.file')" min-width="260" show-overflow-tooltip />
              <el-table-column :label="t('common.type')" width="140">
                <template #default="{ row }">{{ labelOf(LocalScanFileTypeOptions, row.fileType) }}</template>
              </el-table-column>
              <el-table-column :label="t('common.status')" width="100">
                <template #default="{ row }">
                  <el-tag :type="tagTypeOf(LocalScanItemStatusOptions, row.status)" effect="plain">
                    {{ labelOf(LocalScanItemStatusOptions, row.status) }}
                  </el-tag>
                </template>
              </el-table-column>
              <el-table-column prop="message" :label="t('ops.localScan.message')" min-width="180" show-overflow-tooltip />
            </el-table>
          </div>
        </el-tab-pane>

        <el-tab-pane :label="t('ops.localScan.tabConfig')" name="config">
          <section class="section-bar">
            <div class="section-text">
              <h2>{{ t('ops.localScan.tabConfig') }}</h2>
              <p>{{ t('ops.localScan.configDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="configLoading" @click="loadConfig">{{ t('ops.localScan.refreshConfig') }}</el-button>
            </div>
          </section>

          <el-descriptions v-loading="configLoading" :column="appStore.mobile ? 1 : 2" border class="result-block">
            <el-descriptions-item :label="t('ops.localScan.enabledState')">
              <el-tag :type="config?.enabled ? 'success' : 'info'" effect="plain">{{ config?.enabled ? t('ops.localScan.enabled') : t('ops.localScan.disabled') }}</el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.inboxRoot')">{{ config?.importInboxRoot || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.storageRoot')">{{ config?.storageRoot || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.storageRootAvailability')">
              <el-tag :type="storageReady ? 'success' : 'danger'" effect="plain">{{ storageReady ? t('ops.localScan.available') : t('ops.localScan.unavailable') }}</el-tag>
              <span v-if="config && !config.storageRootExists" class="field-hint">{{ t('ops.localScan.dirMissing') }}</span>
              <span v-else-if="config && !storageReady" class="field-hint">{{ t('ops.localScan.missingCargoRustup') }}</span>
            </el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.scheduleInterval')">{{ config?.fixedDelay || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.stableQuietPeriod')">{{ config?.stableQuietPeriodMillis ?? '-' }} ms</el-descriptions-item>
            <el-descriptions-item :label="t('ops.localScan.maxFilesPerRun')">{{ config?.maxFilesPerRun ?? '-' }}</el-descriptions-item>
          </el-descriptions>

          <el-alert
            v-if="config && !storageReady"
            class="result-block"
            type="warning"
            show-icon
            :closable="false"
            :title="t('ops.localScan.storageAlertTitle')"
          >
            <p>{{ t('ops.localScan.storageAlertRootPrefix') }} <code>{{ config.storageRoot }}</code>{{ storageRootProblem }}</p>
            <p>
              <code>storage.root</code> {{ t('ops.localScan.storageAlertRelPrefix') }}<strong>{{ t('ops.localScan.storageAlertRelStrong') }}</strong>{{ t('ops.localScan.storageAlertRelMid') }}
              <code>./data</code> {{ t('ops.localScan.storageAlertRelTail') }}
              <code>CRATESTACK_STORAGE__ROOT</code> {{ t('ops.localScan.storageAlertRelTailEnd') }}
            </p>
            <p>{{ t('ops.localScan.storageAlertInboxNote') }}</p>
          </el-alert>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import {
  cancelLocalScanTask,
  createLocalScanTask,
  fetchLocalScanConfig,
  fetchLocalScanTask,
  fetchLocalScanTasks,
  rebuildMetadata,
  reconcileStorage,
  scanImportInbox
} from '@/api/localScan';
import {
  JobStatusOptions,
  LocalScanFileTypeOptions,
  LocalScanItemStatusOptions,
  LocalScanTypeOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import { extractProblem } from '@/api/http';
import type { JobResponse, LocalScanConfigResponse, LocalScanResponse } from '@/api/types';

defineOptions({ name: 'LocalScanPage' });

const { t } = useI18n();
const appStore = useAppStore();

const activeTab = ref<'tasks' | 'manual' | 'config'>('tasks');
const configLoading = ref(false);
const scanning = ref(false);
const scanningKind = ref<'import' | 'metadata' | 'storage' | null>(null);
const creating = ref(false);
const loadingTasks = ref(false);
const config = ref<LocalScanConfigResponse | null>(null);
const result = ref<LocalScanResponse | null>(null);
const rootPath = ref('');
const dryRun = ref(false);
const tasks = ref<JobResponse[]>([]);
const taskForm = reactive({ scanType: 1, rootPath: '', dryRun: false });
const scanError = ref<{ title: string; detail: string; code?: string; requestId?: string } | null>(null);

/** 扫描动作的标题键：在 setup 内取值，语言切换后仍随当前语言变化。 */
const SCAN_TITLE_KEYS: Record<'import' | 'metadata' | 'storage', string> = {
  import: 'ops.localScan.action.import',
  metadata: 'ops.localScan.action.metadata',
  storage: 'ops.localScan.action.storage'
};

/** 当前同步扫描动作的显示标题。 */
const scanningTitle = computed(() => (scanningKind.value ? t(SCAN_TITLE_KEYS[scanningKind.value]) : ''));

/** 存储根是否可用于元数据重建与存储对账。 */
const storageReady = computed(() => Boolean(config.value && config.value.storageRootExists && (config.value.hasCargoDir || config.value.hasRustupDir)));

/** 存储根缺失的具体子目录说明。 */
const storageRootProblem = computed(() => {
  if (!config.value) {
    return '';
  }
  if (!config.value.storageRootExists) {
    return t('ops.localScan.problemMissingDir');
  }
  const missing: string[] = [];
  if (!config.value.hasCargoDir) {
    missing.push('cargo/');
  }
  if (!config.value.hasRustupDir) {
    missing.push('rustup/');
  }
  return missing.length ? t('ops.localScan.problemMissingSubdirs', { dirs: missing.join(t('ops.localScan.listSeparator')) }) : '';
});

/** 加载扫描配置。 */
async function loadConfig(): Promise<void> {
  configLoading.value = true;
  try {
    config.value = await fetchLocalScanConfig();
  } finally {
    configLoading.value = false;
  }
}

/** 执行手动扫描。 */
async function runScan(kind: 'import' | 'metadata' | 'storage'): Promise<void> {
  scanning.value = true;
  scanningKind.value = kind;
  scanError.value = null;
  result.value = null;
  try {
    const payload = { rootPath: rootPath.value || undefined, dryRun: dryRun.value };
    if (kind === 'import') {
      result.value = await scanImportInbox(payload);
    } else if (kind === 'metadata') {
      result.value = await rebuildMetadata(payload);
    } else {
      result.value = await reconcileStorage(payload);
    }
    ElMessage.success(t('ops.localScan.scanDone'));
  } catch (error) {
    // 全局拦截器只弹 message，这里额外留住错误码与 requestId，便于定位存储根配置问题。
    const problem = extractProblem(error);
    scanError.value = {
      title: t('ops.localScan.actionFailed', { action: t(SCAN_TITLE_KEYS[kind]) }),
      detail: problem.message || t('ops.localScan.noErrorDetail'),
      code: problem.code,
      requestId: problem.requestId
    };
    if (!storageReady.value) {
      void loadConfig();
    }
  } finally {
    scanning.value = false;
    scanningKind.value = null;
  }
}

/** 处理手动扫描下拉命令。 */
function handleScanCommand(command: string | number | object): void {
  if (command === 'metadata' || command === 'storage') {
    void runScan(command);
  }
}

/** 创建扫描任务。 */
async function createTask(): Promise<void> {
  creating.value = true;
  try {
    const job = await createLocalScanTask({ ...taskForm });
    tasks.value = [job, ...tasks.value];
    ElMessage.success(t('ops.localScan.taskCreated', { id: job.id }));
  } finally {
    creating.value = false;
  }
}

/** 用最新任务覆盖列表中的同 ID 记录。 */
function replaceTask(updated: JobResponse): void {
  const index = tasks.value.findIndex((item) => item.id === updated.id);
  if (index >= 0) {
    tasks.value[index] = updated;
  }
}

/** 加载本地扫描任务历史。 */
async function loadTasks(): Promise<void> {
  loadingTasks.value = true;
  try {
    tasks.value = await fetchLocalScanTasks();
  } finally {
    loadingTasks.value = false;
  }
}

/** 后台轮询进行中的扫描任务。 */
let pollTimer: number | null = null;
let polling = false;
async function pollActiveTasks(): Promise<void> {
  if (polling) {
    return;
  }
  const active = tasks.value.filter((item) => item.status === 1 || item.status === 2);
  if (!active.length) {
    return;
  }
  polling = true;
  try {
    await Promise.all(
      active.map(async (row) => {
        try {
          replaceTask(await fetchLocalScanTask(row.id));
        } catch {
          // 轮询失败保持现有行数据，下一轮重试。
        }
      })
    );
  } finally {
    polling = false;
  }
}

/** 刷新任务状态。 */
async function refreshTask(row: JobResponse): Promise<void> {
  const updated = await fetchLocalScanTask(row.id);
  replaceTask(updated);
}

/** 取消任务。 */
async function cancelTask(row: JobResponse): Promise<void> {
  const updated = await cancelLocalScanTask(row.id);
  replaceTask(updated);
  ElMessage.success(t('ops.localScan.cancelSubmitted'));
}

onMounted(() => {
  void loadConfig();
  void loadTasks();
  pollTimer = window.setInterval(() => {
    void pollActiveTasks();
  }, 3000);
});

onBeforeUnmount(() => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer);
    pollTimer = null;
  }
});
</script>
