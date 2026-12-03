<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Export" title="Rustup 仓库导出" description="支持直接导出 tar 包、按选择导出、生成多卷导出包，或提交后台导出任务后轮询产物。">
        <el-button :icon="'Download'" :loading="exporting" @click="exportDirect">导出 tar</el-button>
        <el-button :loading="exportingSelection" @click="exportBySelection">按选择导出</el-button>
        <el-button type="primary" :loading="voluming" @click="exportMultiVolume">生成多卷</el-button>
        <el-button type="success" :loading="taskCreating" @click="createExportTask">创建导出任务</el-button>
      </PanelHeading>
      <el-form :inline="true" label-width="110px">
        <el-form-item label="仓库编码">
          <el-select v-model="repositoryCode" filterable allow-create style="width: 220px">
            <el-option v-for="item in rustupRepositories" :key="item.code" :label="`${item.name} (${item.code})`" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="选择模式">
          <el-select v-model="exportSelection.mode" style="width: 180px">
            <el-option v-for="item in RustupExportSelectionModeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="版本列表">
          <el-select
            v-model="exportSelection.versions"
            multiple
            filterable
            allow-create
            default-first-option
            :disabled="exportSelection.mode !== 2"
            style="width: 260px"
          />
        </el-form-item>
        <el-form-item label="仅已下载">
          <el-switch v-model="exportSelection.downloadedOnly" />
        </el-form-item>
        <el-form-item label="包含版本目录">
          <el-switch v-model="exportSelection.includeReleaseCatalog" />
        </el-form-item>
        <el-form-item label="包含通道指针">
          <el-switch v-model="exportSelection.includeChannelPointers" />
        </el-form-item>
        <el-form-item label="单卷上限">
          <el-input-number v-model="maxVolumeSizeMb" :min="1" :max="102400" controls-position="right" style="width: 160px" />
          <span class="text-muted" style="margin-left: 8px">MB</span>
        </el-form-item>
      </el-form>

      <el-descriptions v-if="volumeResult" :column="3" border size="small">
        <el-descriptions-item label="快照数">{{ volumeResult.snapshotCount }}</el-descriptions-item>
        <el-descriptions-item label="卷数">{{ volumeResult.totalVolumes }}</el-descriptions-item>
        <el-descriptions-item label="总大小">{{ formatBytes(volumeResult.totalSizeBytes) }}</el-descriptions-item>
        <el-descriptions-item label="清单文件" :span="2">{{ volumeResult.manifestFileName }}</el-descriptions-item>
        <el-descriptions-item label="版本">{{ volumeResult.versions?.join(', ') || '-' }}</el-descriptions-item>
      </el-descriptions>
      <div v-if="volumeResult" class="toolbar-actions">
        <el-button size="small" @click="downloadExportFile(volumeResult.manifestFileName)">下载清单</el-button>
        <el-button v-for="name in volumeResult.volumeFileNames" :key="name" size="small" @click="downloadExportFile(name)">
          {{ name }}
        </el-button>
      </div>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Export Task" title="Rustup 导出任务" description="任务在后台生成导出包，完成后可下载整包或分卷制品。">
        <el-button :icon="'Refresh'" :loading="taskLoading" @click="refreshExportTask">刷新</el-button>
        <el-button :disabled="exportTask?.status !== 3" @click="downloadTaskBundle">下载整包</el-button>
      </PanelHeading>
      <el-form :inline="true" label-width="110px">
        <el-form-item label="任务 ID">
          <el-input v-model="exportTaskId" placeholder="导出任务 jobId" style="width: 220px" clearable />
        </el-form-item>
        <el-form-item label="自动刷新">
          <el-switch v-model="taskAutoRefresh" />
        </el-form-item>
      </el-form>

      <el-descriptions v-if="exportTask" :column="4" border size="small">
        <el-descriptions-item label="任务">{{ exportTask.title }}</el-descriptions-item>
        <el-descriptions-item label="状态">
          <el-tag :type="tagTypeOf(JobStatusOptions, exportTask.status)" effect="plain">
            {{ labelOf(JobStatusOptions, exportTask.status) }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="进度">{{ exportTask.progress }}%</el-descriptions-item>
        <el-descriptions-item label="更新时间">{{ formatDateTime(exportTask.updatedAt) }}</el-descriptions-item>
        <el-descriptions-item label="错误信息" :span="4">
          <span :class="exportTask.errorMessage ? 'danger-text' : 'text-muted'">{{ exportTask.errorMessage || '无' }}</span>
        </el-descriptions-item>
      </el-descriptions>
      <el-progress v-if="exportTask" :percentage="exportTask.progress" :status="taskProgressStatus" style="margin: 12px 0" />

      <el-table v-if="exportArtifacts.length" :data="exportArtifacts" border stripe size="small">
        <el-table-column prop="fileName" label="制品" min-width="220" show-overflow-tooltip />
        <el-table-column label="类型" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupExportArtifactKindOptions, row.kind)" effect="plain">
              {{ labelOf(RustupExportArtifactKindOptions, row.kind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="大小" width="120">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column prop="sha256" label="SHA-256" min-width="200" show-overflow-tooltip />
        <el-table-column label="操作" width="110" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="downloadTaskArtifact(row.fileName)">下载</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else description="暂无产物，请先创建任务或输入任务 ID 查询" :image-size="70" />
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Import" title="Rustup 仓库导入" description="单文件 tar 导入、多卷包一次性导入，或使用多卷会话逐卷上传后再提交。" />
      <el-form :inline="true" label-width="110px">
        <el-form-item label="仓库编码">
          <el-select v-model="repositoryCode" filterable allow-create style="width: 220px">
            <el-option v-for="item in rustupRepositories" :key="item.code" :label="`${item.name} (${item.code})`" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="导入模式">
          <el-select v-model="importMode" style="width: 180px">
            <el-option v-for="item in RustupExportSelectionModeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item v-if="importMode !== 1" label="导入版本">
          <el-select v-model="importVersions" multiple filterable allow-create default-first-option style="width: 260px" />
        </el-form-item>
      </el-form>

      <el-divider content-position="left">单文件导入</el-divider>
      <input type="file" accept=".tar,.tar.gz,.tgz" @change="onSingleChange" />
      <div class="toolbar-actions">
        <el-button type="primary" :loading="importing" :disabled="!singleFile" @click="importSingle">导入单文件</el-button>
      </div>

      <el-divider content-position="left">多卷包一次性导入</el-divider>
      <div class="toolbar-actions">
        <span class="text-muted">清单文件</span>
        <input type="file" accept=".json" @change="onManifestChange" />
        <span class="text-muted">卷文件（可多选）</span>
        <input type="file" multiple accept=".tar,.part" @change="onMultiVolumeFilesChange" />
      </div>
      <div class="toolbar-actions">
        <el-button
          type="primary"
          :loading="multiImporting"
          :disabled="!manifestFile || !multiVolumeFiles.length"
          @click="importMultiVolume"
        >
          导入多卷包
        </el-button>
      </div>

      <el-divider content-position="left">多卷上传会话</el-divider>
      <div class="toolbar-actions">
        <el-button :loading="sessionCreating" @click="createSession">创建上传会话</el-button>
        <el-input v-model="resumeUploadId" placeholder="已有会话 ID（可选）" style="width: 260px" clearable />
        <el-button :loading="sessionResuming" :disabled="!resumeUploadId" @click="resumeSession">恢复会话</el-button>
        <el-tag v-if="sessionId" type="success" effect="plain">会话 {{ sessionId }} · 已上传 {{ uploadedVolumes.join(', ') || '无' }}</el-tag>
      </div>
      <input type="file" multiple accept=".tar,.part" @change="onVolumesChange" :disabled="!sessionId" />
      <div class="toolbar-actions">
        <el-button :loading="uploadingVolumes" :disabled="!sessionId || !volumeFiles.length" @click="uploadVolumes">上传 {{ volumeFiles.length }} 个卷</el-button>
        <el-button type="primary" :loading="completing" :disabled="!sessionId" @click="completeSession">完成导入</el-button>
      </div>

      <el-table v-if="importResults.length" :data="importResults" border stripe size="small" style="margin-top: 12px">
        <el-table-column prop="snapshotId" label="快照 ID" width="100" />
        <el-table-column prop="version" label="版本" min-width="130" />
        <el-table-column prop="importedFiles" label="导入" width="90" />
        <el-table-column prop="skippedFiles" label="跳过" width="90" />
        <el-table-column prop="reusedFiles" label="复用" width="90" />
        <el-table-column prop="duplicateFiles" label="重复" width="90" />
      </el-table>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  completeRustupImportSession,
  createRustupImportSession,
  createRustupMultiVolumeExport,
  downloadRustupExportFile,
  exportRustupBundle,
  exportRustupBundleBySelection,
  fetchRustupImportSession,
  importRustupBundle,
  importRustupMultiVolumeBundle,
  uploadRustupImportVolume
} from '@/api/rustupBundle';
import {
  createRustupExportTask,
  downloadRustupExportArtifact,
  downloadRustupExportTask,
  fetchRustupExportTask
} from '@/api/rustup';
import { fetchRepositories } from '@/api/repository';
import {
  JobStatusOptions,
  RustupExportArtifactKindOptions,
  RustupExportSelectionModeOptions,
  labelOf,
  tagTypeOf
} from '@/api/enums';
import type {
  JobResponse,
  RepositoryResponse,
  RustupExportArtifact,
  RustupExportTaskResult,
  RustupRepositoryExportSelection,
  RustupRepositoryImportSelection,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupTransferPage' });

/** 导出任务轮询间隔（毫秒）。 */
const TASK_POLL_INTERVAL = 2000;

const rustupRepositories = ref<RepositoryResponse[]>([]);
const repositoryCode = ref('');
const exporting = ref(false);
const exportingSelection = ref(false);
const voluming = ref(false);
const importing = ref(false);
const multiImporting = ref(false);
const sessionCreating = ref(false);
const sessionResuming = ref(false);
const uploadingVolumes = ref(false);
const completing = ref(false);
const taskCreating = ref(false);
const taskLoading = ref(false);
const maxVolumeSizeMb = ref(4096);
const volumeResult = ref<RustupRepositoryMultiVolumeExportResponse | null>(null);
const importResults = ref<RustupSnapshotImportResponse[]>([]);
const singleFile = ref<File | null>(null);
const manifestFile = ref<File | null>(null);
const multiVolumeFiles = ref<File[]>([]);
const sessionId = ref('');
const resumeUploadId = ref('');
const uploadedVolumes = ref<number[]>([]);
const volumeFiles = ref<File[]>([]);
const exportTaskId = ref('');
const exportTask = ref<JobResponse | null>(null);
const exportArtifacts = ref<RustupExportArtifact[]>([]);
const taskAutoRefresh = ref(true);

let taskTimer: number | null = null;

const exportSelection = reactive<RustupRepositoryExportSelection>({
  mode: 1,
  versions: [],
  downloadedOnly: true,
  includeReleaseCatalog: true,
  includeChannelPointers: true
});

/** 导入选择模式：1 全量、2 指定版本。后端导入选择只支持版本链白名单。 */
const importMode = ref(1);
const importVersions = ref<string[]>([]);

/** 导出任务进度条状态。 */
const taskProgressStatus = computed<'success' | 'exception' | undefined>(() => {
  const status = exportTask.value?.status;
  if (status === 3) {
    return 'success';
  }
  if (status === 4) {
    return 'exception';
  }
  return undefined;
});

/** 加载 Rustup 仓库列表。 */
async function loadRepositories(): Promise<void> {
  const result = await fetchRepositories(1, 100);
  rustupRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 2);
  repositoryCode.value = repositoryCode.value || rustupRepositories.value[0]?.code || '';
}

/** 当前导出选择：请求体只放后端声明的选择字段，单卷上限是查询参数。 */
function currentSelection(): RustupRepositoryExportSelection {
  return {
    mode: exportSelection.mode,
    versions: exportSelection.versions,
    downloadedOnly: exportSelection.downloadedOnly,
    includeReleaseCatalog: exportSelection.includeReleaseCatalog,
    includeChannelPointers: exportSelection.includeChannelPointers
  };
}

/** 当前单卷上限（字节）。 */
function currentMaxVolumeSizeBytes(): number {
  return maxVolumeSizeMb.value * 1024 * 1024;
}

/** 直接导出 tar。 */
async function exportDirect(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  exporting.value = true;
  try {
    await exportRustupBundle(repositoryCode.value, exportSelection.downloadedOnly ?? true);
    ElMessage.success('导出已开始');
  } finally {
    exporting.value = false;
  }
}

/** 按选择导出（POST，后端按选择生成 tar 并直接返回二进制）。 */
async function exportBySelection(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  exportingSelection.value = true;
  try {
    await exportRustupBundleBySelection(repositoryCode.value, currentSelection(), `${repositoryCode.value}-rustup-repository.tar`);
    ElMessage.success('按选择导出完成');
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : '按选择导出失败');
  } finally {
    exportingSelection.value = false;
  }
}

/** 生成多卷导出。 */
async function exportMultiVolume(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  voluming.value = true;
  try {
    volumeResult.value = await createRustupMultiVolumeExport(repositoryCode.value, currentSelection(), {
      downloadedOnly: exportSelection.downloadedOnly,
      maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
    });
    ElMessage.success(`已生成 ${volumeResult.value.totalVolumes} 个卷`);
  } finally {
    voluming.value = false;
  }
}

/** 下载多卷导出产物。 */
async function downloadExportFile(fileName: string): Promise<void> {
  await downloadRustupExportFile(repositoryCode.value, fileName);
}

/** 解析任务结果中的产物列表。 */
function parseTaskResult(task: JobResponse): RustupExportArtifact[] {
  if (!task.resultJson) {
    return [];
  }
  try {
    const parsed = JSON.parse(task.resultJson) as RustupExportTaskResult;
    return parsed.artifacts ?? [];
  } catch {
    return [];
  }
}

/** 应用任务查询结果。 */
function applyTask(task: JobResponse): void {
  exportTask.value = task;
  exportArtifacts.value = parseTaskResult(task);
  if (task.status !== 1 && task.status !== 2) {
    stopTaskPolling();
  }
}

/** 查询导出任务。 */
async function refreshExportTask(): Promise<void> {
  if (!exportTaskId.value) {
    ElMessage.warning('请先输入任务 ID');
    return;
  }
  taskLoading.value = true;
  try {
    const task = await fetchRustupExportTask(Number(exportTaskId.value));
    applyTask(task);
  } finally {
    taskLoading.value = false;
  }
}

/** 创建导出任务。 */
async function createExportTask(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  taskCreating.value = true;
  try {
    const task = await createRustupExportTask({
      ...currentSelection(),
      maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
    });
    exportTaskId.value = String(task.id);
    applyTask(task);
    startTaskPolling();
    ElMessage.success(`导出任务已创建：${task.id}`);
  } finally {
    taskCreating.value = false;
  }
}

/** 下载导出任务整包。 */
async function downloadTaskBundle(): Promise<void> {
  const task = exportTask.value;
  if (!task) {
    return;
  }
  const result = task.resultJson ? (JSON.parse(task.resultJson) as RustupExportTaskResult) : null;
  await downloadRustupExportTask(task.id, result?.fileName ?? `rustup-export-${task.id}.tar`);
}

/** 下载导出任务中的单个制品。 */
async function downloadTaskArtifact(fileName: string): Promise<void> {
  const task = exportTask.value;
  if (!task) {
    return;
  }
  await downloadRustupExportArtifact(task.id, fileName);
}

/** 启动任务轮询。 */
function startTaskPolling(): void {
  stopTaskPolling();
  if (!taskAutoRefresh.value) {
    return;
  }
  taskTimer = window.setInterval(async () => {
    if (!exportTaskId.value) {
      stopTaskPolling();
      return;
    }
    try {
      const task = await fetchRustupExportTask(Number(exportTaskId.value));
      applyTask(task);
    } catch {
      stopTaskPolling();
    }
  }, TASK_POLL_INTERVAL);
}

/** 停止任务轮询。 */
function stopTaskPolling(): void {
  if (taskTimer !== null) {
    window.clearInterval(taskTimer);
    taskTimer = null;
  }
}

/** 选择单文件。 */
function onSingleChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  singleFile.value = target.files?.[0] ?? null;
}

/** 选择多卷清单。 */
function onManifestChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  manifestFile.value = target.files?.[0] ?? null;
}

/** 选择多卷包的卷文件。 */
function onMultiVolumeFilesChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  multiVolumeFiles.value = Array.from(target.files ?? []);
}

/** 当前导入选择，全部模式时不下发选择。 */
function currentImportSelection(): RustupRepositoryImportSelection | undefined {
  if (importMode.value === 1) {
    return undefined;
  }
  return {
    versionSelections: importVersions.value.map((version) => ({ version }))
  };
}

/** 导入单文件。 */
async function importSingle(): Promise<void> {
  if (!singleFile.value) {
    return;
  }
  importing.value = true;
  try {
    importResults.value = await importRustupBundle(repositoryCode.value, singleFile.value, currentImportSelection());
    ElMessage.success('导入完成');
  } finally {
    importing.value = false;
  }
}

/** 一次性导入多卷包。 */
async function importMultiVolume(): Promise<void> {
  if (!manifestFile.value || !multiVolumeFiles.value.length) {
    return;
  }
  multiImporting.value = true;
  try {
    importResults.value = await importRustupMultiVolumeBundle(
      repositoryCode.value,
      manifestFile.value,
      multiVolumeFiles.value,
      currentImportSelection()
    );
    ElMessage.success('多卷包导入完成');
  } finally {
    multiImporting.value = false;
  }
}

/** 创建多卷上传会话。 */
async function createSession(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  sessionCreating.value = true;
  try {
    const session = await createRustupImportSession(repositoryCode.value);
    sessionId.value = session.uploadId;
    uploadedVolumes.value = session.uploadedVolumes ?? [];
    ElMessage.success('会话已创建');
  } finally {
    sessionCreating.value = false;
  }
}

/** 恢复已有上传会话。 */
async function resumeSession(): Promise<void> {
  if (!resumeUploadId.value) {
    return;
  }
  sessionResuming.value = true;
  try {
    const session = await fetchRustupImportSession(repositoryCode.value, resumeUploadId.value);
    sessionId.value = session.uploadId;
    uploadedVolumes.value = session.uploadedVolumes ?? [];
    ElMessage.success('会话已恢复');
  } finally {
    sessionResuming.value = false;
  }
}

/** 选择卷文件。 */
function onVolumesChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  volumeFiles.value = Array.from(target.files ?? []);
}

/** 上传卷文件。 */
async function uploadVolumes(): Promise<void> {
  uploadingVolumes.value = true;
  try {
    for (let index = 0; index < volumeFiles.value.length; index += 1) {
      const session = await uploadRustupImportVolume(repositoryCode.value, sessionId.value, index, volumeFiles.value[index]);
      uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
    }
    ElMessage.success('卷上传完成');
  } finally {
    uploadingVolumes.value = false;
  }
}

/** 完成多卷导入。 */
async function completeSession(): Promise<void> {
  completing.value = true;
  try {
    importResults.value = await completeRustupImportSession(repositoryCode.value, sessionId.value);
    ElMessage.success('导入完成');
    sessionId.value = '';
    uploadedVolumes.value = [];
    volumeFiles.value = [];
  } finally {
    completing.value = false;
  }
}

onMounted(loadRepositories);
onBeforeUnmount(stopTaskPolling);
</script>
