<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Export" title="Cargo 仓库导出" description="导出仓库包用于离线迁移，可按 crate 名称/版本或来源过滤。">
        <el-button :icon="'Download'" :loading="exporting" @click="exportBundle">导出仓库包</el-button>
      </PanelHeading>
      <el-form :inline="true" label-width="96px">
        <el-form-item label="仓库编码">
          <el-select v-model="exportForm.registryCode" filterable allow-create style="width: 220px">
            <el-option v-for="item in cargoRepositories" :key="item.code" :label="`${item.name} (${item.code})`" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="crate 名称">
          <el-input v-model="exportForm.packageName" placeholder="可选" style="width: 200px" />
        </el-form-item>
        <el-form-item label="版本">
          <el-input v-model="exportForm.packageVersion" placeholder="可选" style="width: 160px" />
        </el-form-item>
        <el-form-item label="来源">
          <el-select v-model="exportForm.source" clearable placeholder="全部" style="width: 160px">
            <el-option v-for="item in CrateVersionSourceOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="严格模式">
          <el-switch v-model="exportForm.strict" />
        </el-form-item>
      </el-form>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Export Task" title="导出任务" description="大仓库建议使用导出任务，可在任务中心跟踪进度并分制品下载。" />
      <el-form :inline="true" label-width="96px">
        <el-form-item label="仓库编码">
          <el-select v-model="taskForm.registryCode" filterable allow-create style="width: 220px">
            <el-option v-for="item in cargoRepositories" :key="item.code" :label="`${item.name} (${item.code})`" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="crate 名称">
          <el-input v-model="taskForm.packageName" placeholder="可选" style="width: 200px" />
        </el-form-item>
        <el-form-item label="版本">
          <el-input v-model="taskForm.packageVersion" placeholder="可选" style="width: 160px" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="creatingTask" @click="createTask">创建导出任务</el-button>
        </el-form-item>
      </el-form>

      <el-table v-if="taskRows.length" :data="taskRows" border stripe size="small">
        <el-table-column prop="id" label="任务 ID" width="100" />
        <el-table-column label="状态" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="进度" min-width="160">
          <template #default="{ row }"><el-progress :percentage="Number(row.progress ?? 0)" /></template>
        </el-table-column>
        <el-table-column label="产物" min-width="220">
          <template #default="{ row }">
            <el-tag v-for="artifact in artifactsOf(row)" :key="artifact.fileName" size="small" effect="plain" style="margin: 2px 4px 2px 0">
              {{ artifact.fileName }} · {{ formatBytes(artifact.sizeBytes) }}
            </el-tag>
            <span v-if="!artifactsOf(row).length" class="text-muted">-</span>
          </template>
        </el-table-column>
        <el-table-column label="创建时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="230" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" :disabled="Number(row.status) !== 3" @click="downloadTask(row)">下载整包</el-button>
            <el-button
              v-for="artifact in artifactsOf(row)"
              :key="artifact.fileName"
              link
              type="primary"
              @click="downloadArtifact(row, artifact.fileName)"
            >
              {{ labelOf(CargoExportArtifactKindOptions, artifact.kind) }}
            </el-button>
            <el-button link type="primary" @click="refreshTask(row)">刷新</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else description="尚未创建导出任务" />

      <el-descriptions v-if="taskRows.length" :column="4" border size="small" style="margin-top: 12px">
        <el-descriptions-item label="任务总数">{{ taskRows.length }}</el-descriptions-item>
        <el-descriptions-item label="成功">{{ successTaskCount }}</el-descriptions-item>
        <el-descriptions-item label="进行中">{{ runningTaskCount }}</el-descriptions-item>
        <el-descriptions-item label="失败">{{ failedTaskCount }}</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Import" title="Cargo 仓库导入" description="导入 cargo-repository.zip 包，服务端会校验 checksums 并写入元数据；大文件自动切换分片上传以支持断点续传。">
        <el-button :icon="'Upload'" :loading="importing" @click="importBundle">开始导入</el-button>
      </PanelHeading>
      <el-form :inline="true" label-width="96px">
        <el-form-item label="仓库编码">
          <el-select v-model="importRegistryCode" filterable allow-create style="width: 220px">
            <el-option v-for="item in cargoRepositories" :key="item.code" :label="`${item.name} (${item.code})`" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="仓库包">
          <input ref="fileInput" type="file" accept=".zip" @change="onFileChange" />
        </el-form-item>
        <el-form-item label="分片上传">
          <el-switch v-model="useChunkUpload" />
        </el-form-item>
        <el-form-item v-if="useChunkUpload" label="续传会话">
          <el-input v-model="resumeUploadId" placeholder="可选，已有上传会话 ID" clearable style="width: 240px" />
        </el-form-item>
      </el-form>
      <el-progress v-if="uploadPercent > 0 && uploading" :percentage="uploadPercent" :stroke-width="12" style="margin-bottom: 12px" />
      <el-alert v-if="importJob" type="success" :closable="false" show-icon style="margin-bottom: 12px">
        <template #title>
          分片上传已完成，后台导入任务 #{{ importJob.id }} 状态：{{ labelOf(JobStatusOptions, importJob.status) }}
        </template>
        <el-button link type="primary" @click="refreshImportJob">刷新任务状态</el-button>
      </el-alert>
      <el-descriptions v-if="importResult" :column="4" border>
        <el-descriptions-item label="导入">{{ importResult.imported }}</el-descriptions-item>
        <el-descriptions-item label="跳过">{{ importResult.skipped }}</el-descriptions-item>
        <el-descriptions-item label="冲突">{{ importResult.conflicts }}</el-descriptions-item>
        <el-descriptions-item label="缺失依赖">{{ importResult.completeness?.missingDependencyCount ?? 0 }}</el-descriptions-item>
        <el-descriptions-item label="未解析依赖">{{ importResult.completeness?.unresolvedDependencyCount ?? 0 }}</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Pack" title="本地 crate 打包" description="选择本地 .crate 文件，服务端打包为标准 cargo-repository.zip 结构。" />
      <input ref="packInput" type="file" multiple accept=".crate" @change="onPackChange" />
      <div class="toolbar-actions">
        <el-button type="primary" :loading="packing" :disabled="!packFiles.length" @click="pack">
          打包 {{ packFiles.length }} 个文件
        </el-button>
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  createCargoExportTask,
  downloadCargoExportArtifact,
  downloadCargoExportTask,
  exportCargoBundle,
  fetchCargoExportTask,
  importCargoBundle,
  packCargoBundle
} from '@/api/cargo';
import { computeFileSha256, uploadFileInChunks } from '@/api/chunkUpload';
import { fetchJob } from '@/api/job';
import { fetchRepositories } from '@/api/repository';
import {
  CargoExportArtifactKindOptions,
  CrateVersionSourceOptions,
  JobStatusOptions,
  labelOf,
  tagTypeOf
} from '@/api/enums';
import type {
  ArtifactImportResponse,
  CargoExportArtifact,
  CargoExportTaskResult,
  JobResponse,
  RepositoryResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'CargoTransferPage' });

const cargoRepositories = ref<RepositoryResponse[]>([]);
const exporting = ref(false);
const importing = ref(false);
const packing = ref(false);
const creatingTask = ref(false);
const exportForm = reactive({ registryCode: '', packageName: '', packageVersion: '', source: undefined as number | undefined, strict: true });
const taskForm = reactive({ registryCode: '', packageName: '', packageVersion: '' });
const importRegistryCode = ref('');
const taskRows = ref<JobResponse[]>([]);
const importResult = ref<ArtifactImportResponse | null>(null);
const fileInput = ref<HTMLInputElement>();
const packInput = ref<HTMLInputElement>();
const packFiles = ref<File[]>([]);
const selectedFile = ref<File | null>(null);
const useChunkUpload = ref(false);
const resumeUploadId = ref('');
const uploading = ref(false);
const uploadPercent = ref(0);
const importJob = ref<JobResponse | null>(null);

/** 成功任务数。 */
const successTaskCount = computed(() => taskRows.value.filter((row) => Number(row.status) === 3).length);

/** 进行中任务数。 */
const runningTaskCount = computed(() => taskRows.value.filter((row) => [1, 2].includes(Number(row.status))).length);

/** 失败任务数。 */
const failedTaskCount = computed(() => taskRows.value.filter((row) => [4, 5].includes(Number(row.status))).length);

/** 解析导出任务结果中的产物列表。 */
function artifactsOf(row: JobResponse): CargoExportArtifact[] {
  if (!row.resultJson) {
    return [];
  }
  try {
    return (JSON.parse(row.resultJson) as CargoExportTaskResult).artifacts ?? [];
  } catch {
    return [];
  }
}

/** 下载导出任务中的单个制品。 */
async function downloadArtifact(row: JobResponse, fileName: string): Promise<void> {
  await downloadCargoExportArtifact(row.id, fileName);
}

/** 加载 Cargo 仓库列表。 */
async function loadRepositories(): Promise<void> {
  const result = await fetchRepositories(1, 100);
  cargoRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 1);
  const first = cargoRepositories.value[0]?.code ?? '';
  exportForm.registryCode = exportForm.registryCode || first;
  taskForm.registryCode = taskForm.registryCode || first;
  importRegistryCode.value = importRegistryCode.value || first;
}

/** 导出仓库包。 */
async function exportBundle(): Promise<void> {
  if (!exportForm.registryCode) {
    ElMessage.warning('请选择仓库');
    return;
  }
  exporting.value = true;
  try {
    await exportCargoBundle(
      exportForm.registryCode,
      {
        packageName: exportForm.packageName || undefined,
        packageVersion: exportForm.packageVersion || undefined,
        source: exportForm.source,
        strict: exportForm.strict
      },
      'cargo-repository.zip'
    );
    ElMessage.success('导出已开始');
  } finally {
    exporting.value = false;
  }
}

/** 创建导出任务。 */
async function createTask(): Promise<void> {
  if (!taskForm.registryCode) {
    ElMessage.warning('请选择仓库');
    return;
  }
  creatingTask.value = true;
  try {
    const job = await createCargoExportTask({
      registryCode: taskForm.registryCode,
      packageName: taskForm.packageName || undefined,
      packageVersion: taskForm.packageVersion || undefined
    });
    taskRows.value = [job, ...taskRows.value];
    ElMessage.success(`已创建导出任务 #${job.id}`);
  } finally {
    creatingTask.value = false;
  }
}

/** 刷新单个任务。 */
async function refreshTask(row: JobResponse): Promise<void> {
  const updated = await fetchCargoExportTask(row.id);
  const index = taskRows.value.findIndex((item) => item.id === row.id);
  if (index >= 0) {
    taskRows.value[index] = updated;
  }
}

/** 下载导出任务产物。 */
async function downloadTask(row: JobResponse): Promise<void> {
  await downloadCargoExportTask(row.id, `cargo-export-${row.id}.zip`);
}

/** 选择导入文件。 */
function onFileChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  selectedFile.value = target.files?.[0] ?? null;
}

/** 导入仓库包。 */
async function importBundle(): Promise<void> {
  if (!importRegistryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  if (!selectedFile.value) {
    ElMessage.warning('请选择仓库包文件');
    return;
  }
  importing.value = true;
  try {
    if (useChunkUpload.value) {
      await importViaChunks(selectedFile.value);
    } else {
      importResult.value = await importCargoBundle(importRegistryCode.value, selectedFile.value);
      ElMessage.success('导入完成');
    }
    if (fileInput.value) {
      fileInput.value.value = '';
    }
    selectedFile.value = null;
  } finally {
    importing.value = false;
    uploading.value = false;
  }
}

/** 分片上传并触发后台导入任务。 */
async function importViaChunks(file: File): Promise<void> {
  uploading.value = true;
  uploadPercent.value = 0;
  const sha256 = await computeFileSha256(file);
  importJob.value = await uploadFileInChunks(
    file,
    {
      uploadType: 5,
      fileName: file.name,
      totalSize: file.size,
      sha256,
      repositoryKind: 1,
      registryCode: importRegistryCode.value
    },
    {
      existingUploadId: resumeUploadId.value || undefined,
      onProgress: (uploadedBytes, totalBytes) => {
        uploadPercent.value = totalBytes > 0 ? Math.round((uploadedBytes / totalBytes) * 100) : 0;
      }
    }
  );
  ElMessage.success(`分片上传完成，导入任务 #${importJob.value.id} 已入队`);
}

/** 刷新分片导入任务状态。 */
async function refreshImportJob(): Promise<void> {
  if (!importJob.value) {
    return;
  }
  importJob.value = await fetchJob(importJob.value.id);
}

/** 选择待打包文件。 */
function onPackChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  packFiles.value = Array.from(target.files ?? []);
}

/** 打包本地 crate。 */
async function pack(): Promise<void> {
  packing.value = true;
  try {
    const blob = await packCargoBundle(packFiles.value);
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = 'cargo-repository.zip';
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
    URL.revokeObjectURL(url);
    ElMessage.success('打包完成，已开始下载');
  } finally {
    packing.value = false;
  }
}

onMounted(loadRepositories);
</script>
