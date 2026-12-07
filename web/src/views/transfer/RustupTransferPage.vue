<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Transfer"
        title="Rustup 仓库导入导出"
        description="导出 tar、生成多卷包或提交导出任务；导入支持单文件、多卷包与多卷上传会话。"
      >
        <span class="field-inline">
          <span class="field-label">当前仓库</span>
          <el-select v-model="repositoryCode" filterable allow-create placeholder="选择或输入仓库编码" style="width: 240px">
            <el-option
              v-for="item in rustupRepositories"
              :key="item.code"
              :label="`${item.name} (${item.code})`"
              :value="item.code"
            />
          </el-select>
        </span>
        <el-button :icon="'Refresh'" @click="refreshAll">刷新仓库</el-button>
      </PanelHeading>

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane label="导出" name="export">
          <div class="section-bar">
            <div class="section-text">
              <h4>导出范围</h4>
              <p>全量导出忽略版本列表；指定版本模式只导出选中的版本链，版本来自已同步的快照，可多选。平台组与组件组按版本链生效，需先切到「指定版本」。单卷上限仅对多卷导出与导出任务生效。</p>
            </div>
          </div>
          <el-form :inline="true" label-width="110px" class="query-form">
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
                collapse-tags
                collapse-tags-tooltip
                :loading="versionsLoading"
                :disabled="exportSelection.mode !== 2"
                :placeholder="versionsLoading ? '正在加载已同步版本…' : '从已同步快照中选择版本'"
                style="width: 320px"
              >
                <el-option
                  v-for="item in versionOptions"
                  :key="item.version"
                  :label="item.version"
                  :value="item.version"
                >
                  <span>{{ item.version }}</span>
                  <span class="version-hint">{{ item.hint }}</span>
                </el-option>
                <template #empty>
                  <div class="version-empty">没有已同步的快照，请先在「Rustup 快照」页同步版本</div>
                </template>
              </el-select>
              <span class="field-hint">共 {{ versionOptions.length }} 个已同步版本</span>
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
            <el-form-item label="平台组">
              <el-select
                v-model="platformPresets"
                multiple
                collapse-tags
                collapse-tags-tooltip
                :disabled="exportSelection.mode !== 2"
                placeholder="不选表示全部平台"
                style="width: 260px"
              >
                <el-option
                  v-for="item in platformPresetOptions"
                  :key="item.value"
                  :label="item.label"
                  :value="item.value"
                />
              </el-select>
            </el-form-item>
            <el-form-item label="组件组">
              <el-select
                v-model="componentPresets"
                multiple
                collapse-tags
                collapse-tags-tooltip
                :disabled="exportSelection.mode !== 2"
                placeholder="不选表示全部组件"
                style="width: 220px"
              >
                <el-option
                  v-for="item in componentPresetOptions"
                  :key="item.value"
                  :label="item.label"
                  :value="item.value"
                />
              </el-select>
            </el-form-item>
            <el-form-item label="压缩格式">
              <el-select v-model="exportSelection.archiveFormats" multiple collapse-tags style="width: 200px">
                <el-option
                  v-for="item in archiveFormatOptions"
                  :key="item.value"
                  :label="item.label"
                  :value="item.value"
                />
              </el-select>
            </el-form-item>
            <el-form-item label="单卷上限">
              <el-input-number v-model="maxVolumeSizeMb" :min="1" :max="102400" controls-position="right" style="width: 160px" />
              <span class="field-hint">MB</span>
            </el-form-item>
          </el-form>

          <div class="form-actions">
            <el-button :loading="prechecking" @click="runPrecheck">预检体积</el-button>
            <el-button :icon="'Download'" :loading="exporting" @click="exportDirect">直接下载 tar</el-button>
            <el-button :loading="exportingSelection" @click="exportBySelection">按选择导出</el-button>
            <el-button :loading="voluming" @click="exportMultiVolume">生成多卷</el-button>
            <el-button type="primary" :icon="'Plus'" :loading="taskCreating" @click="createExportTask">创建导出任务</el-button>
          </div>

          <template v-if="precheckResult">
            <div class="section-bar result-block">
              <div class="section-text">
                <h4>预检结果</h4>
                <p>按当前选择统计的文件数与体积，未生成任何制品；预估卷数按单卷上限折算。</p>
              </div>
            </div>
            <el-descriptions :column="3" border size="small">
              <el-descriptions-item label="快照数">{{ precheckResult.snapshotCount }}</el-descriptions-item>
              <el-descriptions-item label="包文件数">{{ precheckResult.packageFiles }}</el-descriptions-item>
              <el-descriptions-item label="blob 数">{{ precheckResult.blobFiles }}</el-descriptions-item>
              <el-descriptions-item label="仅元数据">{{ precheckResult.metadataOnlyFiles }}</el-descriptions-item>
              <el-descriptions-item label="blob 体积">{{ formatBytes(precheckResult.blobBytes) }}</el-descriptions-item>
              <el-descriptions-item label="预估值">{{ formatBytes(precheckResult.estimatedBytes) }}</el-descriptions-item>
              <el-descriptions-item label="预估卷数">{{ precheckResult.estimatedVolumes ?? '单卷' }}</el-descriptions-item>
              <el-descriptions-item label="版本" :span="2">
                {{ precheckResult.versions.join(', ') || '-' }}
              </el-descriptions-item>
            </el-descriptions>
          </template>

          <template v-if="volumeResult">
            <div class="section-bar result-block">
              <div class="section-text">
                <h4>多卷导出结果</h4>
                <p>清单文件记录每个卷的序号与校验值，导入时需同时提供清单与全部卷文件。</p>
              </div>
              <div class="toolbar-actions">
                <el-button size="small" :icon="'Document'" @click="downloadExportFile(volumeResult.manifestFileName)">下载清单</el-button>
                <el-button
                  v-for="name in volumeResult.volumeFileNames"
                  :key="name"
                  size="small"
                  @click="downloadExportFile(name)"
                >
                  {{ name }}
                </el-button>
              </div>
            </div>
            <el-descriptions :column="3" border size="small">
              <el-descriptions-item label="快照数">{{ volumeResult.snapshotCount }}</el-descriptions-item>
              <el-descriptions-item label="卷数">{{ volumeResult.totalVolumes }}</el-descriptions-item>
              <el-descriptions-item label="总大小">{{ formatBytes(volumeResult.totalSizeBytes) }}</el-descriptions-item>
              <el-descriptions-item label="清单文件" :span="2">{{ volumeResult.manifestFileName }}</el-descriptions-item>
              <el-descriptions-item label="版本">{{ volumeResult.versions?.join(', ') || '-' }}</el-descriptions-item>
            </el-descriptions>
          </template>
        </el-tab-pane>

        <el-tab-pane label="导出任务" name="task">
          <div class="section-bar">
            <div class="section-text">
              <h4>导出任务跟踪</h4>
              <p>任务在后台生成导出包，完成后可下载整包或按制品分卷下载。</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="taskLoading" @click="refreshExportTask">刷新</el-button>
              <el-button type="primary" :icon="'Download'" :disabled="exportTask?.status !== 3" @click="downloadTaskBundle">
                下载整包
              </el-button>
            </div>
          </div>
          <el-form :inline="true" label-width="110px" class="query-form">
            <el-form-item label="任务 ID">
              <el-input v-model="exportTaskId" placeholder="导出任务 jobId" style="width: 240px" clearable />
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
          <el-progress v-if="exportTask" :percentage="exportTask.progress" :status="taskProgressStatus" class="result-block" />

          <el-table v-if="exportArtifacts.length" :data="exportArtifacts" border stripe size="small" class="result-block">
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
        </el-tab-pane>

        <el-tab-pane label="导入" name="import">
          <div class="section-bar">
            <div class="section-text">
              <h4>导入方式</h4>
              <p>单文件适用于单卷 tar；多卷包一次性导入适合卷文件都在本机；上传会话适合分批上传超大包。</p>
            </div>
          </div>
          <el-form :inline="true" label-width="110px" class="query-form">
            <el-form-item label="导入模式">
              <el-select v-model="importMode" style="width: 180px">
                <el-option v-for="item in RustupExportSelectionModeOptions" :key="item.code" :label="item.label" :value="item.code" />
              </el-select>
            </el-form-item>
            <el-form-item v-if="importMode !== 1" label="导入版本">
              <el-select
                v-model="importVersions"
                multiple
                filterable
                allow-create
                default-first-option
                :loading="versionsLoading"
                :placeholder="versionsLoading ? '正在加载已同步版本…' : '可从已同步版本中选，也可填写包内版本号'"
                style="width: 320px"
              >
                <el-option
                  v-for="item in versionOptions"
                  :key="item.version"
                  :label="item.version"
                  :value="item.version"
                />
              </el-select>
              <span class="field-hint">导入版本可超出当前已同步版本</span>
            </el-form-item>
            <el-form-item label="导入后提升">
              <el-select
                v-model="promoteChannels"
                multiple
                clearable
                placeholder="不提升"
                style="width: 220px"
              >
                <el-option v-for="item in promoteChannelOptions" :key="item.value" :label="item.label" :value="item.value" />
              </el-select>
              <span class="field-hint">目标 channel 已存在同版本或更新版本时自动跳过，不覆盖</span>
            </el-form-item>
          </el-form>

          <el-radio-group v-model="importSource" class="import-source">
            <el-radio-button value="single">单文件</el-radio-button>
            <el-radio-button value="multi">多卷包</el-radio-button>
            <el-radio-button value="session">上传会话</el-radio-button>
          </el-radio-group>

          <template v-if="importSource === 'single'">
            <FilePicker
              accept=".tar,.tar.gz,.tgz"
              label="选择 tar 包"
              placeholder="未选择 tar 包（支持 .tar / .tar.gz / .tgz）"
              :summary="singleFileSummary"
              @change="onSingleFiles"
            />
            <div class="form-actions">
              <el-button type="primary" :icon="'Upload'" :loading="importing" :disabled="!singleFile" @click="importSingle">
                导入单文件
              </el-button>
            </div>
          </template>

          <template v-if="importSource === 'multi'">
            <div class="picker-stack">
              <span class="picker-label">清单文件</span>
              <FilePicker
                accept=".json"
                label="选择清单"
                placeholder="未选择清单（manifest .json）"
                :summary="manifestFileSummary"
                @change="onManifestFiles"
              />
            </div>
            <div class="picker-stack">
              <span class="picker-label">卷文件</span>
              <FilePicker
                multiple
                accept=".tar,.part"
                label="选择卷文件"
                placeholder="未选择卷文件（可多选）"
                :summary="multiVolumeSummary"
                @change="onMultiVolumeFiles"
              />
            </div>
            <div class="form-actions">
              <el-button
                type="primary"
                :icon="'Upload'"
                :loading="multiImporting"
                :disabled="!manifestFile || !multiVolumeFiles.length"
                @click="importMultiVolume"
              >
                导入多卷包
              </el-button>
            </div>
          </template>

          <template v-if="importSource === 'session'">
            <el-alert
              v-if="resumeRecord"
              :type="resumeStale ? 'warning' : 'info'"
              :closable="false"
              show-icon
              class="result-block"
            >
              <template #title>
                检测到本仓库未完成的多卷导入会话
                <span class="mono">{{ resumeRecord.uploadId }}</span>
                <template v-if="resumeUploadedVolumes.length"> · 已上传卷 {{ resumeUploadedVolumes.join(', ') }}</template>
              </template>
              <div class="form-actions">
                <el-button link type="primary" :disabled="resumeStale" @click="resumeFromRecord">恢复该会话</el-button>
                <el-button link @click="dismissResumeRecord">忽略</el-button>
                <span v-if="resumeStale" class="field-hint">服务端会话已失效或已过期，无法恢复，忽略即可</span>
              </div>
            </el-alert>
            <div class="picker-stack">
              <span class="picker-label">卷清单</span>
              <FilePicker
                accept=".json"
                label="选择清单"
                placeholder="未选择清单（manifest .json），创建会话必须提供"
                :summary="sessionManifestSummary"
                :disabled="!!sessionId"
                @change="onSessionManifestFiles"
              />
            </div>
            <div class="session-bar">
              <el-button :icon="'Plus'" :loading="sessionCreating" @click="createSession">创建上传会话</el-button>
              <el-input v-model="resumeUploadId" placeholder="已有会话 ID（可选）" style="width: 240px" clearable />
              <el-button :loading="sessionResuming" :disabled="!resumeUploadId" @click="resumeSession">恢复会话</el-button>
              <el-tag v-if="sessionId" type="success" effect="plain">会话 {{ sessionId }}</el-tag>
            </div>
            <div class="picker-stack">
              <span class="picker-label">卷文件</span>
              <FilePicker
                multiple
                accept=".tar,.part"
                label="选择卷文件"
                placeholder="请先创建或恢复会话，再选择要上传的卷"
                :summary="volumeFilesSummary"
                :disabled="!sessionId"
                @change="onVolumeFiles"
              />
            </div>
            <el-form :inline="true" label-width="96px" class="query-form">
              <el-form-item label="上传方式">
                <el-radio-group v-model="volumeUploadMode">
                  <el-radio-button value="auto">自动</el-radio-button>
                  <el-radio-button value="chunk">分片</el-radio-button>
                  <el-radio-button value="direct">直传</el-radio-button>
                </el-radio-group>
                <span class="field-hint">自动模式下超过 64 MiB 的卷走分片，单卷失败可断点续传；并发 3 路、单分片失败自动退避重试 3 次</span>
              </el-form-item>
            </el-form>
            <div class="session-bar">
              <span class="field-hint">已上传卷：{{ uploadedVolumes.join(', ') || '无' }}</span>
              <el-button :icon="'Upload'" :loading="uploadingVolumes" :disabled="!sessionId || !volumeFiles.length" @click="uploadVolumes">
                上传 {{ volumeFiles.length }} 个卷
              </el-button>
              <el-button v-if="uploadingVolumes" :icon="'Close'" @click="cancelVolumeUpload">取消上传</el-button>
              <el-button type="primary" :loading="completing" :disabled="!sessionId" @click="completeSession">完成导入</el-button>
            </div>
            <el-progress
              v-if="uploadingVolumes && volumeUploadPercent > 0"
              :percentage="volumeUploadPercent"
              :stroke-width="12"
              class="result-block"
            />
            <el-alert
              v-if="volumeUploadHint"
              :type="volumeUploadHintType"
              :closable="false"
              show-icon
              :title="volumeUploadHint"
              class="result-block"
            />
          </template>

          <el-table v-if="importResults.length" :data="importResults" border stripe size="small" class="result-block">
            <el-table-column prop="snapshotId" label="快照 ID" width="100" />
            <el-table-column prop="version" label="版本" min-width="130" />
            <el-table-column prop="importedFiles" label="导入" width="90" />
            <el-table-column prop="skippedFiles" label="跳过" width="90" />
            <el-table-column prop="reusedFiles" label="复用" width="90" />
            <el-table-column prop="duplicateFiles" label="重复" width="90" />
            <el-table-column label="已提升 channel" min-width="150">
              <template #default="{ row }">{{ row.promotedChannels?.join(', ') || '-' }}</template>
            </el-table-column>
          </el-table>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import FilePicker from '@/components/FilePicker.vue';
import {
  completeRustupImportSession,
  createRustupImportSession,
  createRustupMultiVolumeExport,
  downloadRustupExportFile,
  exportRustupBundle,
  exportRustupBundleBySelection,
  fetchRustupImportSession,
  fetchRustupImportSessionState,
  importRustupBundle,
  importRustupMultiVolumeBundle,
  precheckRustupExport,
  uploadRustupImportVolume,
  uploadRustupVolumeInChunks
} from '@/api/rustupBundle';
import { AUTO_CHUNK_UPLOAD_THRESHOLD } from '@/api/chunkUpload';
import {
  createRustupExportTask,
  downloadRustupExportArtifact,
  downloadRustupExportTask,
  fetchAllRustupSnapshots,
  fetchRustupCatalog,
  fetchRustupExportTask
} from '@/api/rustup';
import { fetchRepositories } from '@/api/repository';
import { fetchNetworkEnvironment } from '@/api/dashboard';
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
  RustupExportPrecheck,
  RustupExportTaskResult,
  RustupRepositoryExportSelection,
  RustupRepositoryImportSelection,
  RustupMultiVolumeManifest,
  RustupVersionChainSelection,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';
import {
  clearUploadResume,
  loadUploadResume,
  rustupUploadResumeScope,
  saveUploadResume
} from '@/utils/uploadResume';
import type { UploadResumeRecord } from '@/utils/uploadResume';

defineOptions({ name: 'RustupTransferPage' });

/** 导出任务轮询间隔（毫秒）。 */
const TASK_POLL_INTERVAL = 2000;

/**
 * 平台组预设兜底值，仅在候选值目录不可用时使用；
 * 正常情况下由 `GET /api/rustup/catalog` 下发（见 `loadCatalog`）。
 */
const FALLBACK_PLATFORM_PRESET_OPTIONS = [
  { value: 'all', label: '全部平台' },
  { value: 'linux-x86_64', label: 'Linux x86_64' },
  { value: 'linux-aarch64', label: 'Linux aarch64' },
  { value: 'linux-other', label: 'Linux 其它架构' },
  { value: 'windows-x86_64', label: 'Windows x86_64' },
  { value: 'windows-aarch64', label: 'Windows aarch64' },
  { value: 'windows-x86', label: 'Windows x86' },
  { value: 'macos', label: 'macOS' },
  { value: 'bsd-solaris', label: 'BSD / Solaris' },
  { value: 'wasm', label: 'WASM' }
];

/** 组件组预设兜底值。 */
const FALLBACK_COMPONENT_PRESET_OPTIONS = [
  { value: 'minimal', label: '最小（rustc/cargo/std）' },
  { value: 'standard', label: '标准（含 docs/fmt/clippy）' },
  { value: 'full', label: '全部组件' }
];

/** 压缩格式兜底值。 */
const FALLBACK_ARCHIVE_FORMAT_OPTIONS = [
  { value: 'xz', label: 'tar.xz' },
  { value: 'gz', label: 'tar.gz' },
  { value: 'zst', label: 'tar.zst' }
];

/** 导入后可选提升的 channel 兜底值。 */
const FALLBACK_PROMOTE_CHANNEL_OPTIONS = [
  { value: 'stable', label: 'stable' },
  { value: 'beta', label: 'beta' },
  { value: 'nightly', label: 'nightly' }
];

/** 平台组选项，优先后端下发的候选值目录。 */
const platformPresetOptions = ref(FALLBACK_PLATFORM_PRESET_OPTIONS);
/** 组件组选项。 */
const componentPresetOptions = ref(FALLBACK_COMPONENT_PRESET_OPTIONS);
/** 压缩格式选项。 */
const archiveFormatOptions = ref(FALLBACK_ARCHIVE_FORMAT_OPTIONS);
/** 提升 channel 选项。 */
const promoteChannelOptions = ref(FALLBACK_PROMOTE_CHANNEL_OPTIONS);

/** 拉取候选值目录并替换四个下拉的选项；失败时保留兜底常量。 */
async function loadCatalog(): Promise<void> {
  try {
    const catalog = await fetchRustupCatalog();
    if (catalog.platformPresets?.length) {
      platformPresetOptions.value = catalog.platformPresets.map((item) => ({ value: item.name, label: item.label }));
    }
    if (catalog.componentPresets?.length) {
      componentPresetOptions.value = catalog.componentPresets.map((item) => ({ value: item.name, label: item.label }));
    }
    if (catalog.archiveFormats?.length) {
      archiveFormatOptions.value = catalog.archiveFormats.map((item) => ({ value: item, label: `tar.${item}` }));
    }
    if (catalog.channels?.length) {
      promoteChannelOptions.value = catalog.channels.map((item) => ({ value: item, label: item }));
    }
  } catch {
    // 目录不可用时继续用兜底常量，不阻塞导入导出。
  }
}

/** 内网部署模式编码，与 DeploymentMode::Intranet 一致。 */
const DEPLOYMENT_MODE_INTRANET = 2;

/** 当前标签页。 */
const activeTab = ref('export');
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
/** 创建上传会话用的卷清单，服务端据此派生 uploadId 并校验卷。 */
const sessionManifestFile = ref<File | null>(null);
/** 已解析的卷清单，用于按清单顺序排列卷文件。 */
const sessionManifest = ref<RustupMultiVolumeManifest | null>(null);
const resumeUploadId = ref('');
const uploadedVolumes = ref<number[]>([]);
const volumeFiles = ref<File[]>([]);
/** 卷上传方式：auto 按卷大小自动选择，chunk 强制分片，direct 强制整卷直传。 */
const volumeUploadMode = ref<'auto' | 'chunk' | 'direct'>('auto');
const volumeUploadPercent = ref(0);
const volumeUploadHint = ref('');
const volumeUploadHintType = ref<'info' | 'warning'>('info');

/** 本仓库遗留的未完成多卷导入会话记录（localStorage）。 */
const resumeRecord = ref<UploadResumeRecord | null>(null);
/** 记录对应的会话已上传卷索引。 */
const resumeUploadedVolumes = ref<number[]>([]);
/** 记录对应的服务端会话是否已不可用。 */
const resumeStale = ref(false);

/** 取消分片上传用；整卷直传不支持中途取消。 */
let volumeUploadAbort: AbortController | null = null;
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
  includeChannelPointers: true,
  archiveFormats: ['xz']
});

/** 导出时勾选的平台组预设，仅「指定版本」模式下生效。 */
const platformPresets = ref<string[]>([]);
/** 导出时勾选的组件组预设，仅「指定版本」模式下生效。 */
const componentPresets = ref<string[]>([]);
/** 是否正在预检体积。 */
const prechecking = ref(false);
/** 最近一次预检结果。 */
const precheckResult = ref<RustupExportPrecheck | null>(null);

/** 导入完成后要提升的 channel。 */
const promoteChannels = ref<string[]>([]);

/** 已同步快照派生的版本候选，供导出与导入的版本下拉使用。 */
const versionOptions = ref<{ version: string; hint: string }[]>([]);
/** 版本候选是否正在加载。 */
const versionsLoading = ref(false);

/** 导入选择模式：1 全量、2 指定版本。后端导入选择只支持版本链白名单。 */
const importMode = ref(1);
const importVersions = ref<string[]>([]);

/** 导入方式：单文件、多卷包一次性导入、多卷上传会话。 */
const importSource = ref<'single' | 'multi' | 'session'>('single');

/** 单文件摘要。 */
const singleFileSummary = computed(() => (singleFile.value ? fileSummary([singleFile.value]) : ''));

/** 多卷清单摘要。 */
const manifestFileSummary = computed(() => (manifestFile.value ? fileSummary([manifestFile.value]) : ''));

/** 多卷包卷文件摘要。 */
const multiVolumeSummary = computed(() => fileSummary(multiVolumeFiles.value));

/** 上传会话待上传卷摘要。 */
const volumeFilesSummary = computed(() => fileSummary(volumeFiles.value));

/** 上传会话清单摘要。 */
const sessionManifestSummary = computed(() =>
  sessionManifestFile.value ? fileSummary([sessionManifestFile.value]) : ''
);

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

/** 文件数量与总大小摘要。 */
function fileSummary(files: File[]): string {
  if (!files.length) {
    return '';
  }
  const totalBytes = files.reduce((sum, file) => sum + file.size, 0);
  return `${files.length} 个文件 · ${formatBytes(totalBytes)}`;
}

/**
 * 加载已同步版本候选。
 *
 * 导出只能挑库里真实存在的版本链，手填的版本号会在 planner 阶段报 RustupExportVersionNotFound，
 * 因此这里直接用快照版本作为选项。
 */
async function loadVersions(): Promise<void> {
  versionsLoading.value = true;
  try {
    const snapshots = await fetchAllRustupSnapshots();
    const seen = new Set<string>();
    const options: { version: string; hint: string }[] = [];
    snapshots.forEach((snapshot) => {
      if (seen.has(snapshot.version)) {
        return;
      }
      seen.add(snapshot.version);
      options.push({
        version: snapshot.version,
        hint: [
          snapshot.promotedChannel ? `已提升 ${snapshot.promotedChannel}` : '',
          `${snapshot.downloadedFiles ?? 0}/${snapshot.totalFiles ?? 0} 文件`
        ]
          .filter(Boolean)
          .join(' · ')
      });
    });
    options.sort((left, right) => right.version.localeCompare(left.version, 'en', { numeric: true }));
    versionOptions.value = options;
  } catch {
    versionOptions.value = [];
  } finally {
    versionsLoading.value = false;
  }
}

/** 刷新仓库与版本候选。 */
async function refreshAll(): Promise<void> {
  await loadRepositories();
  await loadVersions();
}

/** 指定版本模式下必须至少选一个版本。 */
function ensureVersionsSelected(): boolean {
  if (exportSelection.mode !== 2 || exportSelection.versions?.length) {
    return true;
  }
  ElMessage.warning('请先在版本列表中选择要导出的版本');
  return false;
}

/** 加载 Rustup 仓库列表。 */
async function loadRepositories(): Promise<void> {
  const result = await fetchRepositories(1, 100);
  rustupRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 2);
  repositoryCode.value = repositoryCode.value || rustupRepositories.value[0]?.code || '';
}

/** 读取本仓库的续传记录并向服务端确认会话是否仍然有效。 */
async function refreshResumeRecord(): Promise<void> {
  resumeRecord.value = null;
  resumeUploadedVolumes.value = [];
  resumeStale.value = false;
  if (!repositoryCode.value) {
    return;
  }
  const record = loadUploadResume(rustupUploadResumeScope(repositoryCode.value));
  if (!record) {
    return;
  }
  resumeRecord.value = record;
  try {
    const state = await fetchRustupImportSessionState(repositoryCode.value, record.uploadId);
    resumeUploadedVolumes.value = state.uploadedVolumes;
  } catch {
    // 会话已导入完成、被过期清理或仓库不匹配，记录不再可用。
    resumeStale.value = true;
    resumeUploadedVolumes.value = [];
  }
}

/** 用记录里的会话恢复上传状态，后续只需选择剩余卷文件。 */
async function resumeFromRecord(): Promise<void> {
  if (!resumeRecord.value) {
    return;
  }
  resumeUploadId.value = resumeRecord.value.uploadId;
  await resumeSession();
}

/** 忽略续传记录：只清本地记录，服务端分片等待过期清理。 */
function dismissResumeRecord(): void {
  if (repositoryCode.value) {
    clearUploadResume(rustupUploadResumeScope(repositoryCode.value));
  }
  resumeRecord.value = null;
  resumeUploadedVolumes.value = [];
  resumeStale.value = false;
}

/** 按已选版本与预设构造版本链选择；未勾选预设时返回空数组表示不限制。 */
function currentVersionSelections(): RustupVersionChainSelection[] {
  if (exportSelection.mode !== 2 || !exportSelection.versions?.length) {
    return [];
  }
  if (!platformPresets.value.length && !componentPresets.value.length) {
    return [];
  }
  return exportSelection.versions.map((version) => ({
    version,
    scope: 2,
    platformPresets: [...platformPresets.value],
    componentPresets: [...componentPresets.value]
  }));
}

/** 当前导出选择：请求体只放后端声明的选择字段，单卷上限是查询参数。 */
function currentSelection(): RustupRepositoryExportSelection {
  return {
    mode: exportSelection.mode,
    versions: exportSelection.versions,
    versionSelections: currentVersionSelections(),
    downloadedOnly: exportSelection.downloadedOnly,
    includeReleaseCatalog: exportSelection.includeReleaseCatalog,
    includeChannelPointers: exportSelection.includeChannelPointers,
    archiveFormats: exportSelection.archiveFormats?.length ? [...exportSelection.archiveFormats] : ['xz']
  };
}

/** 预检导出体积：不生成制品，只统计文件数与体积。 */
async function runPrecheck(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  if (!ensureVersionsSelected()) {
    return;
  }
  prechecking.value = true;
  try {
    precheckResult.value = await precheckRustupExport(repositoryCode.value, currentSelection(), {
      downloadedOnly: exportSelection.downloadedOnly,
      maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
    });
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : '预检失败');
  } finally {
    prechecking.value = false;
  }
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
  if (!ensureVersionsSelected()) {
    return;
  }
  exportingSelection.value = true;
  try {
    await exportRustupBundleBySelection(repositoryCode.value, currentSelection(), `${repositoryCode.value}-rustup-repository.tar`);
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
  if (!ensureVersionsSelected()) {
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
  if (!ensureVersionsSelected()) {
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
function onSingleFiles(files: File[]): void {
  singleFile.value = files[0] ?? null;
}

/** 选择多卷清单。 */
function onManifestFiles(files: File[]): void {
  manifestFile.value = files[0] ?? null;
}

/** 选择多卷包的卷文件。 */
function onMultiVolumeFiles(files: File[]): void {
  multiVolumeFiles.value = files;
}

/** 当前导入选择，全部模式时不下发选择。 */
function currentImportSelection(): RustupRepositoryImportSelection | undefined {
  const promote = promoteChannels.value.length ? [...promoteChannels.value] : undefined;
  if (importMode.value === 1) {
    return promote ? { promoteChannels: promote } : undefined;
  }
  return {
    versionSelections: importVersions.value.map((version) => ({ version })),
    ...(promote ? { promoteChannels: promote } : {})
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

/** 把当前会话写入本地续传记录，刷新页面后仍能恢复。 */
function rememberSession(uploadId: string): void {
  if (!repositoryCode.value || !uploadId) {
    return;
  }
  saveUploadResume(rustupUploadResumeScope(repositoryCode.value), { uploadId });
  resumeStale.value = false;
  resumeUploadedVolumes.value = uploadedVolumes.value;
  resumeRecord.value = loadUploadResume(rustupUploadResumeScope(repositoryCode.value));
}

/** 创建多卷上传会话。 */
async function createSession(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning('请选择仓库');
    return;
  }
  if (!sessionManifestFile.value) {
    ElMessage.warning('请先选择卷清单（manifest .json），服务端据此派生会话 ID');
    return;
  }
  if (!sessionManifest.value) {
    ElMessage.error('清单尚未解析成功，请重新选择清单文件');
    return;
  }
  sessionCreating.value = true;
  try {
    const session = await createRustupImportSession(
      repositoryCode.value,
      sessionManifest.value,
      currentImportSelection()
    );
    sessionId.value = session.uploadId;
    uploadedVolumes.value = session.uploadedVolumes ?? [];
    rememberSession(session.uploadId);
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
    rememberSession(session.uploadId);
    ElMessage.success('会话已恢复');
  } finally {
    sessionResuming.value = false;
  }
}

/** 选择创建会话用的卷清单，并解析出卷顺序。 */
async function onSessionManifestFiles(files: File[]): Promise<void> {
  const file = files[0] ?? null;
  sessionManifestFile.value = file;
  sessionManifest.value = null;
  if (!file) {
    return;
  }
  try {
    const parsed = JSON.parse(await file.text()) as RustupMultiVolumeManifest;
    if (!Array.isArray(parsed?.volumes) || !parsed.volumes.length) {
      throw new Error('清单缺少 volumes');
    }
    sessionManifest.value = parsed;
  } catch (error) {
    ElMessage.error(`清单解析失败：${(error as Error).message}`);
  }
}

/** 选择卷文件；已解析清单时按清单顺序排列，避免手工选目录顺序不一致。 */
function onVolumeFiles(files: File[]): void {
  const order = sessionManifest.value?.volumes ?? [];
  if (order.length) {
    const rank = new Map(order.map((volume, index) => [volume.fileName, index]));
    volumeFiles.value = [...files].sort(
      (left, right) => (rank.get(left.name) ?? Number.MAX_SAFE_INTEGER) - (rank.get(right.name) ?? Number.MAX_SAFE_INTEGER)
    );
    return;
  }
  volumeFiles.value = files;
}

/** 该卷是否走分片上传。 */
function shouldChunkVolume(file: File): boolean {
  if (volumeUploadMode.value === 'direct') {
    return false;
  }
  if (volumeUploadMode.value === 'chunk') {
    return true;
  }
  return file.size > AUTO_CHUNK_UPLOAD_THRESHOLD;
}

/** 上传卷文件：逐卷进行，每卷按大小自选分片或直传，分片进度汇总到整轮总字节数。 */
async function uploadVolumes(): Promise<void> {
  if (!sessionId.value) {
    return;
  }
  const files = volumeFiles.value;
  const totalBytes = files.reduce((sum, file) => sum + file.size, 0);
  let finishedBytes = 0;
  uploadingVolumes.value = true;
  volumeUploadPercent.value = 0;
  volumeUploadHint.value = '';
  const controller = new AbortController();
  volumeUploadAbort = controller;
  try {
    for (let index = 0; index < files.length; index += 1) {
      const file = files[index];
      const base = finishedBytes;
      if (shouldChunkVolume(file)) {
        const session = await uploadRustupVolumeInChunks(repositoryCode.value, sessionId.value, index, file, {
          signal: controller.signal,
          onVolumeComplete: () => rememberSession(sessionId.value),
          onProgress: (uploadedBytes) => {
            volumeUploadPercent.value =
              totalBytes > 0 ? Math.round(((base + uploadedBytes) / totalBytes) * 100) : 0;
          },
          onRetry: (chunkIndex, attempt) => {
            volumeUploadHintType.value = 'warning';
            volumeUploadHint.value = `卷 ${index + 1} 第 ${chunkIndex + 1} 个分片上传失败，正在进行第 ${attempt} 次重试…`;
          }
        });
        uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
      } else {
        if (file.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
          ElMessage.warning(`卷 ${index + 1} 超过 64 MiB 且选择了直传，弱网下单次请求失败需要整卷重传`);
        }
        const session = await uploadRustupImportVolume(repositoryCode.value, sessionId.value, index, file);
        uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
        rememberSession(sessionId.value);
      }
      finishedBytes = base + file.size;
      volumeUploadPercent.value = totalBytes > 0 ? Math.round((finishedBytes / totalBytes) * 100) : 0;
    }
    volumeUploadHint.value = '';
    ElMessage.success('卷上传完成');
  } catch (error) {
    const message = (error as Error)?.message ?? '卷上传失败';
    volumeUploadHintType.value = 'warning';
    volumeUploadHint.value = message;
    ElMessage.error(message);
    throw error;
  } finally {
    uploadingVolumes.value = false;
    volumeUploadAbort = null;
  }
}

/** 取消分片上传：已上传的分片保留在服务端，可用同一会话续传。 */
function cancelVolumeUpload(): void {
  volumeUploadAbort?.abort();
  volumeUploadHintType.value = 'info';
  volumeUploadHint.value = '上传已取消，已上传的分片仍保留在服务端，可用同一会话继续。';
}

/** 完成多卷导入。 */
async function completeSession(): Promise<void> {
  completing.value = true;
  try {
    importResults.value = await completeRustupImportSession(repositoryCode.value, sessionId.value);
    ElMessage.success('导入完成');
    // 导入已结束，服务端会话目录随之删除，本地记录同步清理。
    if (repositoryCode.value) {
      clearUploadResume(rustupUploadResumeScope(repositoryCode.value));
    }
    resumeRecord.value = null;
    resumeUploadedVolumes.value = [];
    resumeStale.value = false;
    resumeUploadId.value = '';
    sessionId.value = '';
    uploadedVolumes.value = [];
    volumeFiles.value = [];
    volumeUploadPercent.value = 0;
    volumeUploadHint.value = '';
    // 会话结束后允许重新选择清单建新会话。
    sessionManifestFile.value = null;
    sessionManifest.value = null;
  } finally {
    completing.value = false;
  }
}

/** 内网部署时导入即缺少上游可回源，默认勾选提升 stable，避免 rustup 客户端拿不到 manifest。 */
async function applyEnvironmentDefaults(): Promise<void> {
  try {
    const environment = await fetchNetworkEnvironment();
    if (environment.deploymentMode === DEPLOYMENT_MODE_INTRANET) {
      promoteChannels.value = ['stable'];
    }
  } catch {
    // 网络环境探测失败不影响导入导出，保持不提升。
  }
}

watch(repositoryCode, () => {
  resumeUploadId.value = '';
  void refreshResumeRecord();
});

onMounted(async () => {
  void loadCatalog();
  await loadRepositories();
  await loadVersions();
  await refreshResumeRecord();
  await applyEnvironmentDefaults();
});
onBeforeUnmount(stopTaskPolling);
</script>

<style scoped lang="scss">
.import-source {
  margin-bottom: 12px;
}
</style>
