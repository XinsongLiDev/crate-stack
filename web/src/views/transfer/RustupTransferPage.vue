<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Transfer"
        :title="t('transfer.rustup.title')"
        :description="t('transfer.rustup.description')"
      >
        <span class="field-inline">
          <span class="field-label">{{ t('transfer.rustup.currentRepository') }}</span>
          <el-select v-model="repositoryCode" filterable allow-create :placeholder="t('transfer.rustup.repositoryPlaceholder')" style="width: 240px">
            <el-option
              v-for="item in rustupRepositories"
              :key="item.code"
              :label="`${item.name} (${item.code})`"
              :value="item.code"
            />
          </el-select>
        </span>
        <el-button :icon="'Refresh'" @click="refreshAll">{{ t('transfer.rustup.refreshRepositories') }}</el-button>
      </PanelHeading>

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('transfer.rustup.tab.export')" name="export">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('transfer.rustup.export.section') }}</h4>
              <p>{{ t('transfer.rustup.export.hint') }}</p>
            </div>
          </div>
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.export.mode')">
              <el-select v-model="exportSelection.mode" style="width: 180px">
                <el-option v-for="item in RustupExportSelectionModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.versions')">
              <el-select
                v-model="exportSelection.versions"
                multiple
                filterable
                collapse-tags
                collapse-tags-tooltip
                :loading="versionsLoading"
                :disabled="exportSelection.mode !== 2"
                :placeholder="versionsLoading ? t('transfer.rustup.export.versionsLoading') : t('transfer.rustup.export.versionsPlaceholder')"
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
                  <div class="version-empty">{{ t('transfer.rustup.export.versionsEmpty') }}</div>
                </template>
              </el-select>
              <span class="field-hint">{{ t('transfer.rustup.export.versionCount', { n: versionOptions.length }) }}</span>
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.downloadedOnly')">
              <el-switch v-model="exportSelection.downloadedOnly" />
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.includeReleaseCatalog')">
              <el-switch v-model="exportSelection.includeReleaseCatalog" />
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.includeChannelPointers')">
              <el-switch v-model="exportSelection.includeChannelPointers" />
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.platformScope')" class="platform-field">
              <div class="platform-field-body">
                <PlatformPicker
                  v-model="exportPlatforms"
                  :platforms="platformOptions"
                  :loading="catalogLoading"
                  :disabled="exportSelection.mode !== 2"
                  :placeholder="t('transfer.rustup.export.platformPlaceholder')"
                />
                <span class="field-hint">{{ t('transfer.rustup.export.platformHint') }}</span>
              </div>
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.componentGroup')">
              <el-select
                v-model="componentPresets"
                multiple
                collapse-tags
                collapse-tags-tooltip
                :disabled="exportSelection.mode !== 2"
                :placeholder="t('transfer.rustup.export.componentPlaceholder')"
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
            <el-form-item :label="t('transfer.rustup.export.archiveFormats')">
              <el-select v-model="exportSelection.archiveFormats" multiple collapse-tags style="width: 200px">
                <el-option
                  v-for="item in archiveFormatOptions"
                  :key="item.value"
                  :label="item.label"
                  :value="item.value"
                />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.export.maxVolumeSize')">
              <el-input-number v-model="maxVolumeSizeMb" :min="1" :max="102400" controls-position="right" style="width: 160px" />
              <span class="field-unit">MB</span>
            </el-form-item>
          </el-form>

          <div class="form-actions">
            <el-button :loading="prechecking" @click="runPrecheck">{{ t('transfer.rustup.export.precheck') }}</el-button>
            <el-button :icon="'Download'" :loading="exporting" @click="exportDirect">{{ t('transfer.rustup.export.downloadTar') }}</el-button>
            <el-button :loading="exportingSelection" @click="exportBySelection">{{ t('transfer.rustup.export.exportBySelection') }}</el-button>
            <el-button :loading="voluming" @click="exportMultiVolume">{{ t('transfer.rustup.export.multiVolume') }}</el-button>
            <el-button type="primary" :icon="'Plus'" :loading="taskCreating" @click="createExportTask">{{ t('transfer.rustup.export.createTask') }}</el-button>
          </div>

          <template v-if="precheckResult">
            <div class="section-bar result-block">
              <div class="section-text">
                <h4>{{ t('transfer.rustup.precheck.section') }}</h4>
                <p>{{ t('transfer.rustup.precheck.hint') }}</p>
              </div>
            </div>
            <el-descriptions :column="3" border size="small">
              <el-descriptions-item :label="t('transfer.rustup.precheck.snapshots')">{{ precheckResult.snapshotCount }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.packageFiles')">{{ precheckResult.packageFiles }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.blobFiles')">{{ precheckResult.blobFiles }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.metadataOnly')">{{ precheckResult.metadataOnlyFiles }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.blobBytes')">{{ formatBytes(precheckResult.blobBytes) }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.estimatedBytes')">{{ formatBytes(precheckResult.estimatedBytes) }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.estimatedVolumes')">{{ precheckResult.estimatedVolumes ?? t('transfer.rustup.precheck.singleVolume') }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.precheck.versions')" :span="2">
                {{ precheckResult.versions.join(', ') || '-' }}
              </el-descriptions-item>
            </el-descriptions>
          </template>

          <template v-if="volumeResult">
            <div class="section-bar result-block">
              <div class="section-text">
                <h4>{{ t('transfer.rustup.volumes.section') }}</h4>
                <p>{{ t('transfer.rustup.volumes.hint') }}</p>
              </div>
              <div class="toolbar-actions">
                <el-button size="small" :icon="'Document'" @click="downloadExportFile(volumeResult.manifestFileName)">{{ t('transfer.rustup.volumes.downloadManifest') }}</el-button>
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
              <el-descriptions-item :label="t('transfer.rustup.volumes.snapshots')">{{ volumeResult.snapshotCount }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.count')">{{ volumeResult.totalVolumes }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.totalSize')">{{ formatBytes(volumeResult.totalSizeBytes) }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.manifest')" :span="2">{{ volumeResult.manifestFileName }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.versions')">{{ volumeResult.versions?.join(', ') || '-' }}</el-descriptions-item>
            </el-descriptions>
          </template>
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.rustup.tab.task')" name="task">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('transfer.rustup.task.section') }}</h4>
              <p>{{ t('transfer.rustup.task.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="taskLoading" @click="refreshExportTask">{{ t('common.refresh') }}</el-button>
              <el-button type="primary" :icon="'Download'" :disabled="exportTask?.status !== 3" @click="downloadTaskBundle">
                {{ t('transfer.rustup.task.downloadBundle') }}
              </el-button>
            </div>
          </div>
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.task.id')">
              <el-input v-model="exportTaskId" :placeholder="t('transfer.rustup.task.idPlaceholder')" style="width: 240px" clearable />
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.task.autoRefresh')">
              <el-switch v-model="taskAutoRefresh" />
            </el-form-item>
          </el-form>

          <el-descriptions v-if="exportTask" :column="4" border size="small">
            <el-descriptions-item :label="t('transfer.rustup.task.task')">{{ exportTask.title }}</el-descriptions-item>
            <el-descriptions-item :label="t('common.status')">
              <el-tag :type="tagTypeOf(JobStatusOptions, exportTask.status)" effect="plain">
                {{ labelOf(JobStatusOptions, exportTask.status) }}
              </el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('transfer.rustup.task.progress')">{{ exportTask.progress }}%</el-descriptions-item>
            <el-descriptions-item :label="t('common.updatedAt')">{{ formatDateTime(exportTask.updatedAt) }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.rustup.task.error')" :span="4">
              <span :class="exportTask.errorMessage ? 'danger-text' : 'text-muted'">{{ exportTask.errorMessage || t('common.none') }}</span>
            </el-descriptions-item>
          </el-descriptions>
          <el-progress v-if="exportTask" :percentage="exportTask.progress" :status="taskProgressStatus" class="result-block" />

          <el-table v-if="exportArtifacts.length" :data="exportArtifacts" border stripe size="small" class="result-block">
            <el-table-column prop="fileName" :label="t('transfer.rustup.task.artifact')" min-width="220" show-overflow-tooltip />
            <el-table-column :label="t('common.type')" width="120">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(RustupExportArtifactKindOptions, row.kind)" effect="plain">
                  {{ labelOf(RustupExportArtifactKindOptions, row.kind) }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('common.size')" width="120">
              <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
            </el-table-column>
            <el-table-column prop="sha256" label="SHA-256" min-width="200" show-overflow-tooltip />
            <el-table-column :label="t('common.actions')" width="110" fixed="right">
              <template #default="{ row }">
                <el-button link type="primary" @click="downloadTaskArtifact(row.fileName)">{{ t('transfer.rustup.task.download') }}</el-button>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('transfer.rustup.task.empty')" :image-size="70" />
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.rustup.tab.import')" name="import">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('transfer.rustup.import.section') }}</h4>
              <p>{{ t('transfer.rustup.import.hint') }}</p>
            </div>
          </div>
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.import.mode')">
              <el-select v-model="importMode" style="width: 180px">
                <el-option v-for="item in RustupExportSelectionModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
            <el-form-item v-if="importMode !== 1" :label="t('transfer.rustup.import.versions')">
              <el-select
                v-model="importVersions"
                multiple
                filterable
                allow-create
                default-first-option
                :loading="versionsLoading"
                :placeholder="versionsLoading ? t('transfer.rustup.export.versionsLoading') : t('transfer.rustup.import.versionsPlaceholder')"
                style="width: 320px"
              >
                <el-option
                  v-for="item in versionOptions"
                  :key="item.version"
                  :label="item.version"
                  :value="item.version"
                />
              </el-select>
              <span class="field-hint">{{ t('transfer.rustup.import.versionsHint') }}</span>
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.import.promote')">
              <el-select
                v-model="promoteChannels"
                multiple
                clearable
                :placeholder="t('transfer.rustup.import.promotePlaceholder')"
                style="width: 220px"
              >
                <el-option v-for="item in promoteChannelOptions" :key="item.value" :label="item.label" :value="item.value" />
              </el-select>
              <span class="field-hint">{{ t('transfer.rustup.import.promoteHint') }}</span>
            </el-form-item>
          </el-form>

          <el-radio-group v-model="importSource" class="import-source">
            <el-radio-button value="single">{{ t('transfer.rustup.import.source.single') }}</el-radio-button>
            <el-radio-button value="multi">{{ t('transfer.rustup.import.source.multi') }}</el-radio-button>
            <el-radio-button value="session">{{ t('transfer.rustup.import.source.session') }}</el-radio-button>
          </el-radio-group>

          <template v-if="importSource === 'single'">
            <FilePicker
              accept=".tar,.tar.gz,.tgz"
              :label="t('transfer.rustup.import.pickTar')"
              :placeholder="t('transfer.rustup.import.pickTarPlaceholder')"
              :summary="singleFileSummary"
              @change="onSingleFiles"
            />
            <div class="form-actions">
              <el-button type="primary" :icon="'Upload'" :loading="importing" :disabled="!singleFile" @click="importSingle">
                {{ t('transfer.rustup.import.submitSingle') }}
              </el-button>
            </div>
          </template>

          <template v-if="importSource === 'multi'">
            <div class="picker-stack">
              <span class="picker-label">{{ t('transfer.rustup.import.manifestFile') }}</span>
              <FilePicker
                accept=".json"
                :label="t('transfer.rustup.import.pickManifest')"
                :placeholder="t('transfer.rustup.import.manifestPlaceholder')"
                :summary="manifestFileSummary"
                @change="onManifestFiles"
              />
            </div>
            <div class="picker-stack">
              <span class="picker-label">{{ t('transfer.rustup.import.volumeFiles') }}</span>
              <FilePicker
                multiple
                accept=".tar,.part"
                :label="t('transfer.rustup.import.pickVolumes')"
                :placeholder="t('transfer.rustup.import.volumesPlaceholder')"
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
                {{ t('transfer.rustup.import.submitMulti') }}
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
                {{ t('transfer.rustup.import.resumeDetected') }}
                <span class="mono">{{ resumeRecord.uploadId }}</span>
                <template v-if="resumeUploadedVolumes.length"> · {{ t('transfer.rustup.import.uploadedVolumes', { volumes: resumeUploadedVolumes.join(', ') }) }}</template>
              </template>
              <div class="form-actions">
                <el-button link type="primary" :disabled="resumeStale" @click="resumeFromRecord">{{ t('transfer.rustup.import.resumeUse') }}</el-button>
                <el-button link @click="dismissResumeRecord">{{ t('transfer.rustup.import.dismiss') }}</el-button>
                <span v-if="resumeStale" class="field-hint">{{ t('transfer.rustup.import.resumeStale') }}</span>
              </div>
            </el-alert>
            <div class="picker-stack">
              <span class="picker-label">{{ t('transfer.rustup.import.volumeManifest') }}</span>
              <FilePicker
                accept=".json"
                :label="t('transfer.rustup.import.pickManifest')"
                :placeholder="t('transfer.rustup.import.sessionManifestPlaceholder')"
                :summary="sessionManifestSummary"
                :disabled="!!sessionId"
                @change="onSessionManifestFiles"
              />
            </div>
            <div class="session-bar">
              <el-button :icon="'Plus'" :loading="sessionCreating" @click="createSession">{{ t('transfer.rustup.import.createSession') }}</el-button>
              <el-input v-model="resumeUploadId" :placeholder="t('transfer.rustup.import.resumeIdPlaceholder')" style="width: 240px" clearable />
              <el-button :loading="sessionResuming" :disabled="!resumeUploadId" @click="resumeSession">{{ t('transfer.rustup.import.resumeSession') }}</el-button>
              <el-tag v-if="sessionId" type="success" effect="plain">{{ t('transfer.rustup.import.sessionTag', { id: sessionId }) }}</el-tag>
            </div>
            <div class="picker-stack">
              <span class="picker-label">{{ t('transfer.rustup.import.volumeFiles') }}</span>
              <FilePicker
                multiple
                accept=".tar,.part"
                :label="t('transfer.rustup.import.pickVolumes')"
                :placeholder="t('transfer.rustup.import.sessionVolumesPlaceholder')"
                :summary="volumeFilesSummary"
                :disabled="!sessionId"
                @change="onVolumeFiles"
              />
            </div>
            <el-form :inline="true" label-width="auto" class="query-form">
              <el-form-item :label="t('transfer.rustup.import.uploadMode')">
                <el-radio-group v-model="volumeUploadMode">
                  <el-radio-button value="auto">{{ t('transfer.rustup.import.uploadModeAuto') }}</el-radio-button>
                  <el-radio-button value="chunk">{{ t('transfer.rustup.import.uploadModeChunk') }}</el-radio-button>
                  <el-radio-button value="direct">{{ t('transfer.rustup.import.uploadModeDirect') }}</el-radio-button>
                </el-radio-group>
                <span class="field-hint">{{ t('transfer.rustup.import.uploadModeHint') }}</span>
              </el-form-item>
            </el-form>
            <div class="session-bar">
              <span class="field-hint">{{ t('transfer.rustup.import.uploadedVolumesLabel', { volumes: uploadedVolumes.join(', ') || t('common.none') }) }}</span>
              <el-button :icon="'Upload'" :loading="uploadingVolumes" :disabled="!sessionId || !volumeFiles.length" @click="uploadVolumes">
                {{ t('transfer.rustup.import.uploadVolumes', { n: volumeFiles.length }) }}
              </el-button>
              <el-button v-if="uploadingVolumes" :icon="'Close'" @click="cancelVolumeUpload">{{ t('transfer.rustup.import.cancelUpload') }}</el-button>
              <el-button type="primary" :loading="completing" :disabled="!sessionId" @click="completeSession">{{ t('transfer.rustup.import.complete') }}</el-button>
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
            <div v-if="importTask" class="result-block">
              <el-progress
                v-if="importTaskRunning"
                :percentage="importTask.progress"
                :stroke-width="12"
                :text-inside="true"
              />
              <el-alert
                v-if="importTask.status === 4"
                type="error"
                :closable="false"
                show-icon
                :title="t('transfer.rustup.import.taskFailed', { message: importTask.errorMessage || '-' })"
              />
              <el-alert
                v-else-if="importTask.status === 5"
                type="warning"
                :closable="false"
                show-icon
                :title="t('transfer.rustup.import.taskCanceled')"
              />
              <p v-else-if="importTaskRunning" class="field-hint">
                {{ t('transfer.rustup.import.taskRunning', { id: importTask.id }) }}
              </p>
            </div>
          </template>

          <el-table v-if="importResults.length" :data="importResults" border stripe size="small" class="result-block">
            <el-table-column prop="snapshotId" :label="t('transfer.rustup.result.snapshotId')" width="100" />
            <el-table-column prop="version" :label="t('transfer.rustup.result.version')" min-width="130" />
            <el-table-column prop="importedFiles" :label="t('transfer.rustup.result.imported')" width="90" />
            <el-table-column prop="skippedFiles" :label="t('transfer.rustup.result.skipped')" width="90" />
            <el-table-column prop="reusedFiles" :label="t('transfer.rustup.result.reused')" width="90" />
            <el-table-column prop="duplicateFiles" :label="t('transfer.rustup.result.duplicate')" width="90" />
            <el-table-column :label="t('transfer.rustup.result.promotedChannels')" min-width="150">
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
import { extractProblem } from '@/api/http';
import { useI18n } from 'vue-i18n';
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
import PlatformPicker from '@/components/PlatformPicker.vue';
import {
  createRustupExportTask,
  downloadRustupExportArtifact,
  downloadRustupExportTask,
  fetchAllRustupSnapshots,
  fetchRustupCatalog,
  fetchRustupExportTask
} from '@/api/rustup';
import { fetchRepositories } from '@/api/repository';
import { fetchJob } from '@/api/job';
import { fetchNetworkEnvironment } from '@/api/dashboard';
import {
  JobStatusOptions,
  RustupExportArtifactKindOptions,
  RustupExportSelectionModeOptions,
  labelOf,
  tagTypeOf,
  textOf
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
  RustupPlatformResponse,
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

const { t } = useI18n();

/** 导出任务轮询间隔（毫秒）。 */
const TASK_POLL_INTERVAL = 2000;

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

/** 平台候选明细，来自 `GET /api/rustup/catalog` 的 platforms 字段。 */
const platformOptions = ref<RustupPlatformResponse[]>([]);
/** 平台候选是否正在加载。 */
const catalogLoading = ref(false);
/** 目录下发的组件组选项；为空时回落到兜底值。 */
const catalogComponentPresets = ref<{ value: string; label: string }[]>([]);
/** 目录下发的组件组名称已知时按当前语言渲染，未知名称沿用服务端标签。 */
function localizedComponentPreset(name: string, fallback: string): string {
  if (name === 'minimal' || name === 'standard' || name === 'full') {
    return t(`transfer.rustup.componentPreset.${name}`);
  }
  return fallback;
}
/** 组件组选项：目录优先，标签按当前语言渲染（语言切换后自动更新）。 */
const componentPresetOptions = computed(() => {
  const source = catalogComponentPresets.value.length
    ? catalogComponentPresets.value
    : [
        { value: 'minimal', label: '' },
        { value: 'standard', label: '' },
        { value: 'full', label: '' }
      ];
  return source.map((item) => ({ value: item.value, label: localizedComponentPreset(item.value, item.label) }));
});

/** 压缩格式选项。 */
const archiveFormatOptions = ref(FALLBACK_ARCHIVE_FORMAT_OPTIONS);
/** 提升 channel 选项。 */
const promoteChannelOptions = ref(FALLBACK_PROMOTE_CHANNEL_OPTIONS);

/** 拉取候选值目录并替换下拉与平台树的选项；失败时保留兜底常量。 */
async function loadCatalog(): Promise<void> {
  catalogLoading.value = true;
  try {
    const catalog = await fetchRustupCatalog();
    platformOptions.value = catalog.platforms ?? [];
    if (catalog.componentPresets?.length) {
      catalogComponentPresets.value = catalog.componentPresets.map((item) => ({ value: item.name, label: item.label }));
    }
    if (catalog.archiveFormats?.length) {
      archiveFormatOptions.value = catalog.archiveFormats.map((item) => ({ value: item, label: `tar.${item}` }));
    }
    if (catalog.channels?.length) {
      promoteChannelOptions.value = catalog.channels.map((item) => ({ value: item, label: item }));
    }
  } catch {
    // 目录不可用时继续用兜底常量，不阻塞导入导出。
  } finally {
    catalogLoading.value = false;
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
/** 多卷导入后台任务；完成后 resultJson 为导入结果数组。 */
const importTask = ref<JobResponse | null>(null);
const exportArtifacts = ref<RustupExportArtifact[]>([]);
const taskAutoRefresh = ref(true);

let taskTimer: number | null = null;
let importTimer: number | null = null;
let taskPollingInFlight = false;
let importPollingInFlight = false;

const exportSelection = reactive<RustupRepositoryExportSelection>({
  mode: 1,
  versions: [],
  downloadedOnly: true,
  includeReleaseCatalog: true,
  includeChannelPointers: true,
  archiveFormats: ['xz']
});

/** 导出时勾选的平台（triple 列表），仅「指定版本」模式下生效，写入版本链的 hostTriples。 */
const exportPlatforms = ref<string[]>([]);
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
  return t('transfer.rustup.fileSummary', { n: files.length, size: formatBytes(totalBytes) });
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
          snapshot.promotedChannel ? t('transfer.rustup.hint.promoted', { channel: snapshot.promotedChannel }) : '',
          t('transfer.rustup.hint.files', {
            downloaded: snapshot.downloadedFiles ?? 0,
            total: snapshot.totalFiles ?? 0
          })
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
  ElMessage.warning(t('transfer.rustup.msg.selectVersionFirst'));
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

/** 按已选版本与平台/组件构造版本链选择；两者都未选时返回空数组表示不限制。 */
function currentVersionSelections(): RustupVersionChainSelection[] {
  if (exportSelection.mode !== 2 || !exportSelection.versions?.length) {
    return [];
  }
  if (!exportPlatforms.value.length && !componentPresets.value.length) {
    return [];
  }
  return exportSelection.versions.map((version) => ({
    version,
    scope: 2,
    hostTriples: [...exportPlatforms.value],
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
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    const problem = extractProblem(error);
    ElMessage.error(`${problem.message || t('transfer.rustup.msg.precheckFailed')}${problem.code ? ` (${problem.code}${problem.requestId ? ` / ${problem.requestId}` : ''})` : ''}`);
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
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
    return;
  }
  if (!ensureVersionsSelected()) {
    return;
  }
  exportingSelection.value = true;
  try {
    await exportRustupBundleBySelection(repositoryCode.value, currentSelection(), `${repositoryCode.value}-rustup-repository.tar`);
  } catch (error) {
    const problem = extractProblem(error);
    ElMessage.error(`${problem.message || t('transfer.rustup.msg.exportBySelectionFailed')}${problem.code ? ` (${problem.code}${problem.requestId ? ` / ${problem.requestId}` : ''})` : ''}`);
  } finally {
    exportingSelection.value = false;
  }
}

/** 生成多卷导出。 */
async function exportMultiVolume(): Promise<void> {
  if (!repositoryCode.value) {
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    ElMessage.success(t('transfer.rustup.msg.volumesBuilt', { n: volumeResult.value.totalVolumes }));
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
    ElMessage.warning(t('transfer.rustup.msg.taskIdRequired'));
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
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    ElMessage.success(t('transfer.rustup.msg.taskCreated', { id: task.id }));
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
    if (taskPollingInFlight) {
      return;
    }
    taskPollingInFlight = true;
    try {
      const task = await fetchRustupExportTask(Number(exportTaskId.value));
      applyTask(task);
    } catch {
      stopTaskPolling();
    } finally {
      taskPollingInFlight = false;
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
    ElMessage.success(t('transfer.rustup.msg.imported'));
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
    ElMessage.success(t('transfer.rustup.msg.multiImported'));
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
    ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
    return;
  }
  if (!sessionManifestFile.value) {
    ElMessage.warning(t('transfer.rustup.msg.manifestRequired'));
    return;
  }
  if (!sessionManifest.value) {
    ElMessage.error(t('transfer.rustup.msg.manifestNotParsed'));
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
    ElMessage.success(t('transfer.rustup.msg.sessionCreated'));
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
    ElMessage.success(t('transfer.rustup.msg.sessionResumed'));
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
      throw new Error(t('transfer.rustup.msg.manifestMissingVolumes'));
    }
    sessionManifest.value = parsed;
  } catch (error) {
    ElMessage.error(t('transfer.rustup.msg.manifestParseFailed', { message: (error as Error).message }));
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
            volumeUploadHint.value = t('transfer.rustup.msg.chunkRetry', {
              volume: index + 1,
              chunk: chunkIndex + 1,
              attempt
            });
          }
        });
        uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
      } else {
        if (file.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
          ElMessage.warning(t('transfer.rustup.msg.directTooLarge', { volume: index + 1 }));
        }
        const session = await uploadRustupImportVolume(repositoryCode.value, sessionId.value, index, file);
        uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
        rememberSession(sessionId.value);
      }
      finishedBytes = base + file.size;
      volumeUploadPercent.value = totalBytes > 0 ? Math.round((finishedBytes / totalBytes) * 100) : 0;
    }
    volumeUploadHint.value = '';
    ElMessage.success(t('transfer.rustup.msg.volumesUploaded'));
  } catch (error) {
    const message = (error as Error)?.message ?? t('transfer.rustup.msg.volumesUploadFailed');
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
  volumeUploadHint.value = t('transfer.rustup.msg.uploadCancelled');
}

/** 导入任务是否仍在执行。 */
const importTaskRunning = computed(() => {
  const status = importTask.value?.status;
  return status === 1 || status === 2;
});

/** 从导入任务结果中取出每个快照的导入结果。 */
function parseImportResult(task: JobResponse): RustupSnapshotImportResponse[] {
  if (!task.resultJson) {
    return [];
  }
  try {
    const parsed = JSON.parse(task.resultJson) as RustupSnapshotImportResponse[];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

/** 会话导入任务到达终态后收尾：清理会话与本地续传记录。 */
function finishSessionImport(success: boolean): void {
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
  if (success) {
    ElMessage.success(t('transfer.rustup.msg.imported'));
  }
}

/** 轮询导入任务，直到进入终态。 */
async function pollImportTask(jobId: number): Promise<void> {
  try {
    const task = await fetchJob(jobId);
    importTask.value = task;
    if (task.status === 3) {
      importResults.value = parseImportResult(task);
      stopImportPolling();
      finishSessionImport(true);
    } else if (task.status === 4 || task.status === 5) {
      stopImportPolling();
      finishSessionImport(false);
    }
  } catch {
    stopImportPolling();
  }
}

/** 启动导入任务轮询。 */
function startImportPolling(jobId: number): void {
  stopImportPolling();
  importTimer = window.setInterval(() => {
    if (importPollingInFlight) {
      return;
    }
    importPollingInFlight = true;
    void pollImportTask(jobId).finally(() => {
      importPollingInFlight = false;
    });
  }, TASK_POLL_INTERVAL);
}

/** 停止导入任务轮询。 */
function stopImportPolling(): void {
  if (importTimer !== null) {
    window.clearInterval(importTimer);
    importTimer = null;
  }
}

/**
 * 提交多卷导入会话。
 *
 * 服务端只创建 `RustupImport` 后台任务，这里拿到任务视图后转入轮询；
 * 大包导入耗时可达十几分钟，不能同步等待响应。
 */
async function completeSession(): Promise<void> {
  completing.value = true;
  try {
    const task = await completeRustupImportSession(repositoryCode.value, sessionId.value);
    importTask.value = task;
    importResults.value = [];
    stopImportPolling();
    startImportPolling(task.id);
    ElMessage.success(t('transfer.rustup.msg.importTaskCreated', { id: task.id }));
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
onBeforeUnmount(() => {
  stopTaskPolling();
  stopImportPolling();
});
</script>

<style scoped lang="scss">
.import-source {
  margin-bottom: 12px;
}

/* 平台树需要整行宽度，避免和后面的条件项挤在一起。 */
.platform-field {
  width: 100%;
}

.platform-field-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
  width: 100%;
  min-width: 520px;
}
</style>
