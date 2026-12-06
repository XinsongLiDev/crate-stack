<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Transfer"
        title="Cargo 仓库导入导出"
        description="导出仓库包、跟踪导出任务、导入仓库包与本地 crate 打包集中在本页，按标签切换。"
      >
        <span class="field-inline">
          <span class="field-label">仓库</span>
          <el-select v-model="registryCode" filterable allow-create placeholder="选择或输入仓库编码" style="width: 240px">
            <el-option
              v-for="item in cargoRepositories"
              :key="item.code"
              :label="`${item.name} (${item.code})`"
              :value="item.code"
            />
          </el-select>
        </span>
        <el-button :icon="'Refresh'" @click="loadRepositories">刷新仓库</el-button>
      </PanelHeading>

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane label="导出" name="export">
          <div class="section-bar">
            <div class="section-text">
              <h4>导出仓库包</h4>
              <p>留空 crate 名称与版本时导出整仓；严格模式下依赖缺失会直接失败。</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'Download'" :loading="exporting" @click="exportBundle">导出仓库包</el-button>
            </div>
          </div>
          <el-form :inline="true" label-width="96px" class="query-form">
            <el-form-item label="crate 名称">
              <el-input v-model="exportForm.packageName" placeholder="可选，留空导出整仓" style="width: 220px" />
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
        </el-tab-pane>

        <el-tab-pane label="导出任务" name="task">
          <div class="section-bar">
            <div class="section-text">
              <h4>后台导出任务</h4>
              <p>大仓库改用导出任务，可在任务中心跟踪进度并按制品下载。</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'Plus'" :loading="creatingTask" @click="createTask">创建导出任务</el-button>
            </div>
          </div>
          <el-form :inline="true" label-width="96px" class="query-form">
            <el-form-item label="crate 名称">
              <el-input v-model="taskForm.packageName" placeholder="可选，留空导出整仓" style="width: 220px" />
            </el-form-item>
            <el-form-item label="版本">
              <el-input v-model="taskForm.packageVersion" placeholder="可选" style="width: 160px" />
            </el-form-item>
            <el-form-item label="单卷上限">
              <el-input-number v-model="taskForm.maxVolumeSizeMb" :min="0" :max="102400" :step="64" controls-position="right" style="width: 160px" />
              <span class="field-hint">MiB，0 表示单卷导出；非 0 时按该上限切分为多卷并额外产出卷清单</span>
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
          <el-empty v-else description="尚未创建导出任务" :image-size="70" />

          <el-descriptions v-if="taskRows.length" :column="4" border size="small" class="result-block">
            <el-descriptions-item label="任务总数">{{ taskRows.length }}</el-descriptions-item>
            <el-descriptions-item label="成功">{{ successTaskCount }}</el-descriptions-item>
            <el-descriptions-item label="进行中">{{ runningTaskCount }}</el-descriptions-item>
            <el-descriptions-item label="失败">{{ failedTaskCount }}</el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>

        <el-tab-pane label="导入" name="import">
          <div class="section-bar">
            <div class="section-text">
              <h4>导入仓库包</h4>
              <p>导入 cargo-repository.zip，服务端校验 checksums 后写入元数据；超过 64 MiB 的包自动走分片上传，失败可断点续传。</p>
            </div>
            <div class="toolbar-actions">
              <el-button v-if="uploading" :icon="'Close'" @click="cancelUpload">取消上传</el-button>
              <el-button type="primary" :icon="'Upload'" :loading="importing" @click="importBundle">开始导入</el-button>
            </div>
          </div>
          <el-form :inline="true" label-width="96px" class="query-form">
            <el-form-item label="包类型">
              <el-radio-group v-model="importSource">
                <el-radio-button value="single">单卷包</el-radio-button>
                <el-radio-button value="multi">多卷包</el-radio-button>
              </el-radio-group>
              <span class="field-hint">多卷包由导出任务切分，需同时上传卷清单与全部卷，单次请求提交，不走分片</span>
            </el-form-item>
            <el-form-item v-if="importSource === 'single'" label="上传方式">
              <el-radio-group v-model="importMode">
                <el-radio-button value="auto">自动</el-radio-button>
                <el-radio-button value="chunk">分片</el-radio-button>
                <el-radio-button value="direct">直传</el-radio-button>
              </el-radio-group>
              <span class="field-hint">自动模式下超过 64 MiB 的文件走分片；分片并发 3 路、单分片失败自动退避重试 3 次</span>
            </el-form-item>
            <el-form-item v-if="importSource === 'single' && importMode !== 'direct'" label="续传会话">
              <el-input v-model="resumeUploadId" placeholder="可选，已有上传会话 ID" clearable style="width: 260px" />
            </el-form-item>
          </el-form>

          <el-alert
            v-if="resumeRecord"
            :type="resumeStale ? 'warning' : 'info'"
            :closable="false"
            show-icon
            class="result-block"
          >
            <template #title>
              检测到本仓库未完成的分片上传会话
              <span class="mono">{{ resumeRecord.uploadId }}</span>
              <template v-if="resumeProgress">
                · {{ resumeProgress.fileName }} · 已传 {{ formatBytes(resumeProgress.uploadedBytes) }} /
                {{ formatBytes(resumeProgress.totalBytes) }}
              </template>
            </template>
            <div class="form-actions">
              <el-button link type="primary" :disabled="resumeStale" @click="useResumeRecord">填入会话并续传</el-button>
              <el-button link @click="dismissResumeRecord">忽略</el-button>
              <span v-if="resumeStale" class="field-hint">服务端会话已失效或已过期，填入也无法续传，忽略即可</span>
            </div>
          </el-alert>

          <FilePicker
            v-if="importSource === 'single'"
            accept=".zip"
            label="选择仓库包"
            placeholder="未选择仓库包（仅支持 .zip）"
            :summary="importFileSummary"
            @change="onImportFile"
          />
          <div v-else class="picker-stack">
            <FilePicker
              accept=".json"
              label="卷清单"
              placeholder="未选择卷清单（*-manifest.json）"
              :summary="manifestSummary"
              @change="onManifestFile"
            />
            <FilePicker
              accept=".zip"
              multiple
              label="卷文件"
              placeholder="按清单顺序选择全部卷（.zip，可多选）"
              :summary="volumeFilesSummary"
              @change="onVolumeFiles"
            />
          </div>

          <el-progress
            v-if="uploading && uploadPercent > 0"
            :percentage="uploadPercent"
            :stroke-width="12"
            class="result-block"
          />
          <el-alert
            v-if="uploadHint"
            :type="uploadHintType"
            :closable="false"
            show-icon
            :title="uploadHint"
            class="result-block"
          />
          <el-alert v-if="importJob" type="success" :closable="false" show-icon class="result-block">
            <template #title>
              分片上传已完成，后台导入任务 #{{ importJob.id }} 状态：{{ labelOf(JobStatusOptions, importJob.status) }}
            </template>
            <el-button link type="primary" @click="refreshImportJob">刷新任务状态</el-button>
          </el-alert>
          <el-descriptions v-if="importResult" :column="4" border class="result-block">
            <el-descriptions-item label="导入">{{ importResult.imported }}</el-descriptions-item>
            <el-descriptions-item label="跳过">{{ importResult.skipped }}</el-descriptions-item>
            <el-descriptions-item label="冲突">{{ importResult.conflicts }}</el-descriptions-item>
            <el-descriptions-item label="缺失依赖">{{ importResult.completeness?.missingDependencyCount ?? 0 }}</el-descriptions-item>
            <el-descriptions-item label="未解析依赖">{{ importResult.completeness?.unresolvedDependencyCount ?? 0 }}</el-descriptions-item>
          </el-descriptions>
          <div v-if="importSkippedRows.length" class="result-block">
            <el-alert
              type="warning"
              :closable="false"
              show-icon
              :title="`有 ${importSkippedRows.length} 个条目被跳过，其余条目已正常导入`"
            />
            <el-table :data="importSkippedRows" size="small" border>
              <el-table-column prop="path" label="包内路径" min-width="240" />
              <el-table-column prop="crateName" label="crate" min-width="140" />
              <el-table-column prop="crateVersion" label="版本" width="140" />
              <el-table-column prop="reason" label="原因" min-width="220" />
            </el-table>
          </div>
        </el-tab-pane>

        <el-tab-pane label="本地打包" name="pack">
          <div class="section-bar">
            <div class="section-text">
              <h4>本地 crate 打包</h4>
              <p>选择本地 .crate 文件或整个目录，服务端打包为标准 cargo-repository.zip 结构；非 .crate、元数据损坏与重复版本的条目会被跳过并列出。</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'Box'" :loading="packing" :disabled="!packFiles.length" @click="pack">
                打包 {{ packFiles.length }} 个文件
              </el-button>
            </div>
          </div>
          <div class="picker-stack">
            <FilePicker
              multiple
              accept=".crate"
              label="选择 .crate 文件"
              placeholder="未选择 .crate 文件（可多选）"
              :summary="packFileSummary"
              @change="onPackFiles"
            />
            <FilePicker
              directory
              label="选择 crate 目录"
              placeholder="未选择目录（递归收集目录下的 .crate 文件）"
              :summary="packDirectorySummary"
              @change="onPackDirectory"
            />
          </div>
          <el-alert
            v-if="packFilteredNote"
            type="info"
            :closable="false"
            show-icon
            :title="packFilteredNote"
            class="result-block"
          />
          <div v-if="packReport" class="result-block">
            <el-alert type="warning" :closable="false" show-icon :title="`打包完成，已跳过 ${packReport.count} 个文件`" />
            <el-table :data="packReportRows" size="small" border>
              <el-table-column prop="name" label="文件" min-width="220" />
              <el-table-column prop="reason" label="跳过原因" min-width="220" />
            </el-table>
          </div>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>
<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import FilePicker from '@/components/FilePicker.vue';
import {
  createCargoExportTask,
  downloadCargoExportArtifact,
  downloadCargoExportTask,
  exportCargoBundle,
  fetchCargoExportTask,
  importCargoBundle,
  importCargoMultiVolume,
  packCargoBundle
} from '@/api/cargo';
import type { PackSkippedReport } from '@/api/cargo';
import {
  AUTO_CHUNK_UPLOAD_THRESHOLD,
  computeFileSha256,
  fetchChunkUploadProgress,
  uploadFileInChunks
} from '@/api/chunkUpload';
import type { ChunkUploadProgress } from '@/api/chunkUpload';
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
import {
  cargoUploadResumeScope,
  clearUploadResume,
  loadUploadResume,
  saveUploadResume
} from '@/utils/uploadResume';
import type { UploadResumeRecord } from '@/utils/uploadResume';

defineOptions({ name: 'CargoTransferPage' });

/** 当前标签页。 */
const activeTab = ref('export');
const cargoRepositories = ref<RepositoryResponse[]>([]);
const registryCode = ref('');
const exporting = ref(false);
const importing = ref(false);
const packing = ref(false);
const creatingTask = ref(false);
const exportForm = reactive({
  packageName: '',
  packageVersion: '',
  source: undefined as number | undefined,
  strict: true
});
const taskForm = reactive({ packageName: '', packageVersion: '', maxVolumeSizeMb: 0 });
const taskRows = ref<JobResponse[]>([]);
const importResult = ref<ArtifactImportResponse | null>(null);
const packFiles = ref<File[]>([]);
/** 通过目录选择的顶层目录名，仅用于摘要展示。 */
const packDirectory = ref('');
/** 目录选择时的文件总数与其中 .crate 数量。 */
const packDirectorySkipped = ref<{ total: number; kept: number } | null>(null);
const selectedFile = ref<File | null>(null);
/** 多卷导入的卷清单文件。 */
const manifestFile = ref<File | null>(null);
/** 多卷导入的卷文件，顺序必须与清单一致。 */
const volumeFiles = ref<File[]>([]);
/** 包类型：single 为单卷 zip（支持分片续传），multi 为卷清单加全部卷。 */
const importSource = ref<'single' | 'multi'>('single');
/** 上传方式：auto 按文件大小自动选择，chunk 强制分片，direct 强制单次直传。 */
const importMode = ref<'auto' | 'chunk' | 'direct'>('auto');
const resumeUploadId = ref('');
const uploading = ref(false);
const uploadPercent = ref(0);
const uploadHint = ref('');
const uploadHintType = ref<'info' | 'warning'>('info');
const uploadAbort = ref<AbortController | null>(null);
const importJob = ref<JobResponse | null>(null);
/** 本仓库遗留的续传记录（localStorage），页面加载或切换仓库时刷新。 */
const resumeRecord = ref<UploadResumeRecord | null>(null);
/** 续传记录的实时进度，查询失败时置为 null 并把记录标记为失效。 */
const resumeProgress = ref<ChunkUploadProgress | null>(null);
/** 记录对应的服务端会话是否已不可用（过期、已清理或已完成合并）。 */
const resumeStale = ref(false);

/** 成功任务数。 */
const successTaskCount = computed(() => taskRows.value.filter((row) => Number(row.status) === 3).length);

/** 进行中任务数。 */
const runningTaskCount = computed(() => taskRows.value.filter((row) => [1, 2].includes(Number(row.status))).length);

/** 失败任务数。 */
const failedTaskCount = computed(() => taskRows.value.filter((row) => [4, 5].includes(Number(row.status))).length);

/** 当前文件是否走分片上传：auto 模式按 64 MiB 阈值判断，chunk 强制、direct 禁用。 */
const willUseChunkUpload = computed(() => {
  if (importMode.value === 'direct') {
    return false;
  }
  if (importMode.value === 'chunk') {
    return true;
  }
  return (selectedFile.value?.size ?? 0) > AUTO_CHUNK_UPLOAD_THRESHOLD;
});

/** 导入文件摘要，附带将采用的上传方式。 */
const importFileSummary = computed(() => {
  const file = selectedFile.value;
  if (!file) {
    return '';
  }
  return `${file.name} · ${formatBytes(file.size)} · ${willUseChunkUpload.value ? '分片上传' : '直传'}`;
});

/** 多卷导入的卷清单摘要。 */
const manifestSummary = computed(() => {
  const file = manifestFile.value;
  return file ? `${file.name} · ${formatBytes(file.size)}` : '';
});

/** 多卷导入的卷文件摘要，同时提示顺序要求。 */
const volumeFilesSummary = computed(() => {
  if (!volumeFiles.value.length) {
    return '';
  }
  const totalBytes = volumeFiles.value.reduce((sum, file) => sum + file.size, 0);
  return `${volumeFiles.value.length} 个卷 · ${formatBytes(totalBytes)}`;
});

/** 导入结果里被跳过的条目明细。 */
const importSkippedRows = computed(() => importResult.value?.skippedEntries ?? []);

/** 待打包文件摘要。 */
const packFileSummary = computed(() => {
  const totalBytes = packFiles.value.reduce((sum, file) => sum + file.size, 0);
  return packFiles.value.length ? `已选 ${packFiles.value.length} 个文件 · ${formatBytes(totalBytes)}` : '';
});

/** 目录选择后按 .crate 过滤的提示；没有目录选择时为空。 */
const packFilteredNote = computed(() => {
  const skipped = packDirectorySkipped.value;
  if (!skipped) {
    return '';
  }
  return `目录中共 ${skipped.total} 个文件，其中 ${skipped.total - skipped.kept} 个不是 .crate 已被忽略`;
});

/** 目录选择摘要。 */
const packDirectorySummary = computed(() => {
  const directory = packDirectory.value;
  if (!directory) {
    return '';
  }
  return `${directory} · 收集到 ${packFiles.value.length} 个 .crate 文件`;
});

/** 打包结果里被服务端跳过的文件；为空表示没有任何跳过。 */
const packReport = ref<PackSkippedReport | null>(null);

/** 跳过明细表格数据，把「文件名: 原因」拆成两列。 */
const packReportRows = computed(() =>
  (packReport.value?.files ?? []).map((item) => {
    const index = item.indexOf(': ');
    return index > 0
      ? { name: item.slice(0, index), reason: item.slice(index + 2) }
      : { name: item, reason: '' };
  })
);

/** 解析导出任务结果中的产物列表。 */
function artifactsOf(row: JobResponse): CargoExportArtifact[] {
  return taskResultOf(row)?.artifacts ?? [];
}

/** 下载导出任务中的单个制品。 */
async function downloadArtifact(row: JobResponse, fileName: string): Promise<void> {
  await downloadCargoExportArtifact(row.id, fileName);
}

/** 加载 Cargo 仓库列表。 */
async function loadRepositories(): Promise<void> {
  const result = await fetchRepositories(1, 100);
  cargoRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 1);
  registryCode.value = registryCode.value || cargoRepositories.value[0]?.code || '';
}

/** 导出仓库包。 */
async function exportBundle(): Promise<void> {
  if (!registryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  exporting.value = true;
  try {
    await exportCargoBundle(
      registryCode.value,
      {
        packageName: exportForm.packageName || undefined,
        packageVersion: exportForm.packageVersion || undefined,
        source: exportForm.source,
        strict: exportForm.strict
      },
      'cargo-repository.zip'
    );
  } finally {
    exporting.value = false;
  }
}

/** 创建导出任务。 */
async function createTask(): Promise<void> {
  if (!registryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  creatingTask.value = true;
  try {
    const job = await createCargoExportTask({
      registryCode: registryCode.value,
      packageName: taskForm.packageName || undefined,
      packageVersion: taskForm.packageVersion || undefined,
      maxVolumeSizeBytes: taskForm.maxVolumeSizeMb > 0 ? taskForm.maxVolumeSizeMb * 1024 * 1024 : undefined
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

/** 解析导出任务结果：找不到结果时返回 null。 */
function taskResultOf(row: JobResponse): CargoExportTaskResult | null {
  if (!row.resultJson) {
    return null;
  }
  try {
    return JSON.parse(row.resultJson) as CargoExportTaskResult;
  } catch {
    return null;
  }
}

/** 下载导出任务主产物：单卷为 zip，多卷为卷清单 json，文件名以任务结果为准。 */
async function downloadTask(row: JobResponse): Promise<void> {
  const fileName = taskResultOf(row)?.fileName || `cargo-export-${row.id}.zip`;
  await downloadCargoExportTask(row.id, fileName);
}

/** 读取本仓库的续传记录并向服务端确认会话是否仍然有效。 */
async function refreshResumeRecord(): Promise<void> {
  resumeRecord.value = null;
  resumeProgress.value = null;
  resumeStale.value = false;
  if (!registryCode.value) {
    return;
  }
  const record = loadUploadResume(cargoUploadResumeScope(registryCode.value));
  if (!record) {
    return;
  }
  resumeRecord.value = record;
  try {
    const progress = await fetchChunkUploadProgress(record.uploadId);
    resumeProgress.value = progress;
    if (progress.completed) {
      // 服务端已完成合并，记录没有继续价值，直接清掉避免下次再打扰。
      clearUploadResume(cargoUploadResumeScope(registryCode.value));
      resumeRecord.value = null;
      resumeProgress.value = null;
      return;
    }
  } catch {
    // 会话已被服务端清理或超过 session_ttl_ms，记录不再可用。
    resumeStale.value = true;
    resumeProgress.value = null;
  }
}

/** 把续传记录填进会话输入框，由用户重新选择同一个文件后继续。 */
function useResumeRecord(): void {
  if (!resumeRecord.value) {
    return;
  }
  resumeUploadId.value = resumeRecord.value.uploadId;
  importMode.value = 'chunk';
  ElMessage.info('会话已填入，请选择同一个仓库包文件后开始导入');
}

/** 忽略续传记录：只清理本地记录，服务端分片等待过期清理。 */
function dismissResumeRecord(): void {
  if (registryCode.value) {
    clearUploadResume(cargoUploadResumeScope(registryCode.value));
  }
  resumeRecord.value = null;
  resumeProgress.value = null;
  resumeStale.value = false;
}

/** 选择导入文件：重置上一轮的上传进度与提示。 */
function onImportFile(files: File[]): void {
  selectedFile.value = files[0] ?? null;
  uploadPercent.value = 0;
  uploadHint.value = '';
  importJob.value = null;
  importResult.value = null;
}

/** 选择多卷导入的卷清单。 */
function onManifestFile(files: File[]): void {
  manifestFile.value = files[0] ?? null;
  importResult.value = null;
}

/** 选择多卷导入的卷文件：按文件名里的 volume 序号排序，避免用户多选顺序错乱。 */
function onVolumeFiles(files: File[]): void {
  volumeFiles.value = [...files].sort((left, right) => left.name.localeCompare(right.name, undefined, { numeric: true }));
  importResult.value = null;
}

/** 选择待打包文件。 */
function onPackFiles(files: File[]): void {
  packFiles.value = files;
  packDirectory.value = '';
  packDirectorySkipped.value = null;
  packReport.value = null;
}

/**
 * 选择 crate 目录：浏览器递归给出目录下全部文件，路径会被拍平，
 * 因此这里按后缀过滤掉 README、索引等噪声文件，只留 .crate。
 */
function onPackDirectory(files: File[]): void {
  const crates = files.filter((file) => file.name.toLowerCase().endsWith('.crate'));
  packDirectory.value = directoryOf(crates[0]);
  packDirectorySkipped.value = { total: files.length, kept: crates.length };
  packFiles.value = crates;
  packReport.value = null;
}

/** 从 webkitRelativePath 里取出顶层目录名，仅用于展示。 */
function directoryOf(file: File | undefined): string {
  const relative = (file as File & { webkitRelativePath?: string })?.webkitRelativePath ?? '';
  if (!relative) {
    return '';
  }
  return relative.split('/')[0] || '';
}

/** 导入仓库包。 */
async function importBundle(): Promise<void> {
  if (!registryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  if (importSource.value === 'multi') {
    await importMultiVolume();
    return;
  }
  if (!selectedFile.value) {
    ElMessage.warning('请选择仓库包文件');
    return;
  }
  if (!willUseChunkUpload.value && selectedFile.value.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
    ElMessage.warning('文件超过 64 MiB 且选择了直传，弱网下单次请求失败无法续传');
  }
  importing.value = true;
  try {
    if (willUseChunkUpload.value) {
      await importViaChunks(selectedFile.value);
    } else {
      importResult.value = await importCargoBundle(registryCode.value, selectedFile.value);
      ElMessage.success('导入完成');
    }
    selectedFile.value = null;
  } finally {
    importing.value = false;
    uploading.value = false;
  }
}

/** 导入多卷离线包：卷清单与全部卷一次性提交，服务端按清单校验字节数与摘要。 */
async function importMultiVolume(): Promise<void> {
  if (!manifestFile.value) {
    ElMessage.warning('请选择卷清单');
    return;
  }
  if (!volumeFiles.value.length) {
    ElMessage.warning('请选择卷文件');
    return;
  }
  importing.value = true;
  uploadPercent.value = 0;
  uploadHint.value = '';
  try {
    importResult.value = await importCargoMultiVolume(registryCode.value, manifestFile.value, volumeFiles.value);
    ElMessage.success('多卷导入完成');
    manifestFile.value = null;
    volumeFiles.value = [];
  } finally {
    importing.value = false;
  }
}

/** 分片上传并触发后台导入任务。 */
async function importViaChunks(file: File): Promise<void> {
  uploading.value = true;
  uploadPercent.value = 0;
  uploadHint.value = '';
  const controller = new AbortController();
  uploadAbort.value = controller;
  const sha256 = await computeFileSha256(file);
  try {
    importJob.value = await uploadFileInChunks(
      file,
      {
        uploadType: 5,
        fileName: file.name,
        totalSize: file.size,
        sha256,
        repositoryKind: 1,
        registryCode: registryCode.value
      },
      {
        existingUploadId: resumeUploadId.value || undefined,
        signal: controller.signal,
        onSession: (session) => {
          if (registryCode.value) {
            saveUploadResume(cargoUploadResumeScope(registryCode.value), {
              uploadId: session.uploadId,
              fileName: session.fileName,
              totalSize: session.totalSize
            });
          }
          resumeUploadId.value = session.uploadId;
        },
        onProgress: (uploadedBytes, totalBytes) => {
          uploadPercent.value = totalBytes > 0 ? Math.round((uploadedBytes / totalBytes) * 100) : 0;
        },
        onRetry: (chunkIndex, attempt) => {
          uploadHintType.value = 'warning';
          uploadHint.value = `第 ${chunkIndex + 1} 个分片上传失败，正在进行第 ${attempt} 次重试…`;
        }
      }
    );
    uploadHint.value = '';
    // 合并已经触发，续传记录不再有用，成功后立即清除。
    if (registryCode.value) {
      clearUploadResume(cargoUploadResumeScope(registryCode.value));
    }
    resumeRecord.value = null;
    resumeProgress.value = null;
    resumeStale.value = false;
    ElMessage.success(`分片上传完成，导入任务 #${importJob.value.id} 已入队`);
  } catch (error) {
    const message = (error as Error)?.message ?? '分片上传失败';
    uploadHintType.value = 'warning';
    uploadHint.value = message;
    ElMessage.error(message);
    throw error;
  } finally {
    uploadAbort.value = null;
  }
}

/** 取消分片上传：已上传分片保留，可用同一会话续传。 */
function cancelUpload(): void {
  uploadAbort.value?.abort();
  uploadHintType.value = 'info';
  uploadHint.value = '上传已取消，已上传的分片仍保留在服务端，可用同一会话继续。';
}

/** 刷新分片导入任务状态。 */
async function refreshImportJob(): Promise<void> {
  if (!importJob.value) {
    return;
  }
  importJob.value = await fetchJob(importJob.value.id);
}

/** 打包本地 crate；服务端跳过的文件在结果区列出。 */
async function pack(): Promise<void> {
  packing.value = true;
  packReport.value = null;
  try {
    const report = await packCargoBundle(packFiles.value);
    packReport.value = report;
    if (report) {
      ElMessage.warning(`打包完成，已跳过 ${report.count} 个文件，已开始下载`);
    } else {
      ElMessage.success('打包完成，已开始下载');
    }
  } finally {
    packing.value = false;
  }
}

watch(registryCode, () => {
  resumeUploadId.value = '';
  void refreshResumeRecord();
});

onMounted(async () => {
  await loadRepositories();
  await refreshResumeRecord();
});
</script>
