<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.transfer')"
        :title="t('transfer.cargo.title')"
        :description="t('transfer.cargo.description')"
      >
        <span class="field-inline">
          <span class="field-label">{{ t('transfer.cargo.repository') }}</span>
          <el-select v-model="registryCode" filterable :placeholder="t('transfer.cargo.repositoryPlaceholder')" class="w-[240px]">
            <el-option
              v-for="item in cargoRepositories"
              :key="item.code"
              :label="`${item.name} (${item.code})`"
              :value="item.code"
            />
          </el-select>
        </span>
        <el-button :icon="'Refresh'" @click="loadRepositories">{{ t('transfer.cargo.refreshRepository') }}</el-button>
      </PanelHeading>

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('transfer.cargo.tab.export')" name="export">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.cargo.export.section') }}</h2>
              <p>{{ t('transfer.cargo.export.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'Download'" :loading="exporting" @click="exportBundle">{{ t('transfer.cargo.export.submit') }}</el-button>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-alert v-if="exportCatalogError" type="error" :closable="false" show-icon :title="exportCatalogError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.cargo.field.packageName')">
              <el-select
                v-model="exportForm.packageName"
                filterable
                remote
                clearable
                :remote-method="loadExportPackages"
                :loading="exportPackageLoading"
                :placeholder="t('transfer.cargo.field.packageNamePlaceholder')"
                :no-match-text="t('transfer.cargo.msg.crateOptionsEmpty')"
                class="w-[220px]"
              >
                <el-option v-for="name in exportPackageOptions" :key="name" :label="name" :value="name" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.cargo.field.version')">
              <el-select
                v-model="exportForm.packageVersion"
                filterable
                clearable
                :disabled="!exportForm.packageName"
                :loading="exportVersionLoading"
                :placeholder="exportForm.packageName ? t('transfer.cargo.field.versionPlaceholder') : t('transfer.cargo.field.versionSelectFirst')"
                :no-match-text="t('transfer.cargo.msg.versionOptionsEmpty')"
                class="w-[160px]"
              >
                <el-option v-for="version in exportVersionOptions" :key="version" :label="version" :value="version" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.cargo.field.source')">
              <el-select v-model="exportForm.source" clearable :placeholder="t('common.all')" class="w-[160px]">
                <el-option v-for="item in CrateVersionSourceOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.cargo.field.strict')">
              <el-switch v-model="exportForm.strict" />
            </el-form-item>
          </el-form>
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.cargo.tab.task')" name="task">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.cargo.task.section') }}</h2>
              <p>{{ t('transfer.cargo.task.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'Plus'" :loading="creatingTask" @click="createTask">{{ t('transfer.cargo.task.create') }}</el-button>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-alert v-if="taskCatalogError" type="error" :closable="false" show-icon :title="taskCatalogError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.cargo.field.packageName')">
              <el-select
                v-model="taskForm.packageName"
                filterable
                remote
                clearable
                :remote-method="loadTaskPackages"
                :loading="taskPackageLoading"
                :placeholder="t('transfer.cargo.field.packageNamePlaceholder')"
                :no-match-text="t('transfer.cargo.msg.crateOptionsEmpty')"
                class="w-[220px]"
              >
                <el-option v-for="name in taskPackageOptions" :key="name" :label="name" :value="name" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.cargo.field.version')">
              <el-select
                v-model="taskForm.packageVersion"
                filterable
                clearable
                :disabled="!taskForm.packageName"
                :loading="taskVersionLoading"
                :placeholder="taskForm.packageName ? t('transfer.cargo.field.versionPlaceholder') : t('transfer.cargo.field.versionSelectFirst')"
                :no-match-text="t('transfer.cargo.msg.versionOptionsEmpty')"
                class="w-[160px]"
              >
                <el-option v-for="version in taskVersionOptions" :key="version" :label="version" :value="version" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('transfer.cargo.field.maxVolume')">
              <el-input-number v-model="taskForm.maxVolumeSizeMb" :min="0" :max="102400" :step="64" controls-position="right" class="w-[160px]" />
              <span class="field-hint">{{ t('transfer.cargo.task.maxVolumeHint') }}</span>
            </el-form-item>
          </el-form>

          <el-table v-if="taskRows.length" :data="taskRows" border stripe size="small" class="result-block">
            <el-table-column prop="id" :label="t('transfer.cargo.task.column.id')" width="100" />
            <el-table-column :label="t('common.status')" width="110">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('transfer.cargo.task.column.progress')" min-width="160">
              <template #default="{ row }"><el-progress :percentage="Number(row.progress ?? 0)" /></template>
            </el-table-column>
            <el-table-column :label="t('transfer.cargo.task.column.artifacts')" min-width="220">
              <template #default="{ row }">
                <el-tag v-for="artifact in artifactsOf(row)" :key="artifact.fileName" size="small" effect="plain" class="my-1 mr-2">
                  {{ artifact.fileName }} · {{ formatBytes(artifact.sizeBytes) }}
                </el-tag>
                <span v-if="!artifactsOf(row).length" class="text-muted">-</span>
              </template>
            </el-table-column>
            <el-table-column :label="t('common.createdAt')" width="170">
              <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button
                    link
                    type="primary"
                    :disabled="Number(row.status) !== 3"
                    :title="Number(row.status) !== 3 ? t('transfer.cargo.task.downloadUnavailable') : undefined"
                    @click="downloadTask(row)"
                  >{{ t('transfer.cargo.task.downloadBundle') }}</el-button>
                  <el-dropdown trigger="click">
                    <el-button link type="primary">
                      {{ t('common.more') }}
                      <el-icon class="ml-1"><ArrowDown /></el-icon>
                    </el-button>
                    <template #dropdown>
                      <el-dropdown-menu>
                        <el-dropdown-item
                          v-for="artifact in artifactsOf(row)"
                          :key="artifact.fileName"
                          @click="downloadArtifact(row, artifact.fileName)"
                        >
                          {{ labelOf(CargoExportArtifactKindOptions, artifact.kind) }}
                        </el-dropdown-item>
                        <el-dropdown-item :divided="artifactsOf(row).length > 0" @click="refreshTask(row)">{{ t('common.refresh') }}</el-dropdown-item>
                      </el-dropdown-menu>
                    </template>
                  </el-dropdown>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('transfer.cargo.task.empty')" :image-size="70" />

          <el-descriptions v-if="taskRows.length" :column="appStore.mobile ? 1 : 4" border size="small" class="result-block">
            <el-descriptions-item :label="t('transfer.cargo.task.total')">{{ taskRows.length }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.task.success')">{{ successTaskCount }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.task.running')">{{ runningTaskCount }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.task.failed')">{{ failedTaskCount }}</el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.cargo.tab.import')" name="import">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.cargo.import.section') }}</h2>
              <p>{{ t('transfer.cargo.import.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button v-if="uploading" :icon="'Close'" @click="cancelUpload">{{ t('transfer.cargo.import.cancelUpload') }}</el-button>
              <el-button type="primary" :icon="'Upload'" :loading="importing" @click="importBundle">{{
                importSubmitLabel
              }}</el-button>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.cargo.field.packageType')">
              <el-radio-group v-model="importSource">
                <el-radio-button value="single">{{ t('transfer.cargo.import.source.single') }}</el-radio-button>
                <el-radio-button value="multi">{{ t('transfer.cargo.import.source.multi') }}</el-radio-button>
                <el-radio-button value="crates">{{ t('transfer.cargo.import.source.crates') }}</el-radio-button>
                <el-radio-button value="set">{{ t('transfer.cargo.import.source.set') }}</el-radio-button>
              </el-radio-group>
              <span v-if="importSource === 'multi' || importSource === 'set'" class="field-hint">{{ t('transfer.cargo.import.sourceHint') }}</span>
            </el-form-item>
            <el-form-item v-if="importSource === 'single'" :label="t('transfer.cargo.field.uploadMode')">
              <el-radio-group v-model="importMode">
                <el-radio-button value="auto">{{ t('transfer.cargo.uploadMode.auto') }}</el-radio-button>
                <el-radio-button value="chunk">{{ t('transfer.cargo.uploadMode.chunk') }}</el-radio-button>
                <el-radio-button value="direct">{{ t('transfer.cargo.uploadMode.direct') }}</el-radio-button>
              </el-radio-group>
              <span class="field-hint">{{ t('transfer.cargo.uploadMode.hint') }}</span>
            </el-form-item>
            <el-form-item v-if="importSource === 'single' && importMode !== 'direct'" :label="t('transfer.cargo.field.resumeSession')">
              <el-input v-model="resumeUploadId" :placeholder="t('transfer.cargo.resumePlaceholder')" clearable class="w-[260px]" />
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
              {{ t('transfer.cargo.import.resumeDetected') }}
              <span class="mono">{{ resumeRecord.uploadId }}</span>
              <template v-if="resumeProgress">
                · {{ resumeProgress.fileName }} ·
                {{ t('transfer.cargo.import.resumeProgress', { uploaded: formatBytes(resumeProgress.uploadedBytes), total: formatBytes(resumeProgress.totalBytes) }) }}
              </template>
            </template>
            <div class="form-actions">
              <el-button link type="primary" :disabled="resumeStale" @click="useResumeRecord">{{ t('transfer.cargo.import.resumeUse') }}</el-button>
              <el-button link @click="dismissResumeRecord">{{ t('transfer.cargo.import.resumeDismiss') }}</el-button>
              <span v-if="resumeStale" class="field-hint">{{ t('transfer.cargo.import.resumeStale') }}</span>
            </div>
          </el-alert>

          <template v-if="importSource === 'crates'">
            <div class="picker-stack">
              <FilePicker
                directory
                :label="t('transfer.cargo.import.cratesDirectoryLabel')"
                :placeholder="t('transfer.cargo.import.cratesDirectoryPlaceholder')"
                :summary="crateDirectorySummary"
                @change="onCrateDirectory"
              />
              <FilePicker
                accept=".crate"
                multiple
                :label="t('transfer.cargo.import.cratesLabel')"
                :placeholder="t('transfer.cargo.import.cratesPlaceholder')"
                :summary="crateFilesSummary"
                @change="onCrateFiles"
              />
            </div>
            <p v-if="crateDirectoryFilteredNote" class="field-hint">{{ crateDirectoryFilteredNote }}</p>
          </template>
          <div v-else-if="importSource === 'set'" class="picker-stack">
            <FilePicker
              accept=".json"
              :label="t('transfer.cargo.import.setManifest')"
              :placeholder="t('transfer.cargo.import.setManifestPlaceholder')"
              :summary="setManifestSummary"
              @change="onSetManifestFile"
            />
            <FilePicker
              accept=".zip"
              multiple
              :label="t('transfer.cargo.import.setBundleLabel')"
              :placeholder="t('transfer.cargo.import.setBundlePlaceholder')"
              :summary="setBundleFilesSummary"
              @change="onSetBundleFiles"
            />
          </div>
          <FilePicker
            v-else-if="importSource === 'single'"
            accept=".zip"
            :label="t('transfer.cargo.import.pickBundle')"
            :placeholder="t('transfer.cargo.import.pickBundlePlaceholder')"
            :summary="importFileSummary"
            @change="onImportFile"
          />
          <div v-else class="picker-stack">
            <FilePicker
              accept=".json"
              :label="t('transfer.cargo.import.manifest')"
              :placeholder="t('transfer.cargo.import.manifestPlaceholder')"
              :summary="manifestSummary"
              @change="onManifestFile"
            />
            <FilePicker
              accept=".zip"
              multiple
              :label="t('transfer.cargo.import.volumeLabel')"
              :placeholder="t('transfer.cargo.import.volumePlaceholder')"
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
          <el-alert v-if="crateImportJob" type="success" :closable="false" show-icon class="result-block">
            <template #title>
              {{ t('transfer.cargo.import.cratesQueued', { id: crateImportJob.id, status: labelOf(JobStatusOptions, crateImportJob.status) }) }}
            </template>
            <el-button link type="primary" @click="refreshCrateImportJob">{{ t('transfer.cargo.import.refreshJob') }}</el-button>
          </el-alert>
          <el-alert v-if="importJob" type="success" :closable="false" show-icon class="result-block">
            <template #title>
              {{ t('transfer.cargo.import.chunkDone', { id: importJob.id, status: labelOf(JobStatusOptions, importJob.status) }) }}
            </template>
            <el-button link type="primary" @click="refreshImportJob">{{ t('transfer.cargo.import.refreshJob') }}</el-button>
          </el-alert>
          <el-descriptions v-if="importResult" :column="appStore.mobile ? 1 : 4" border class="result-block">
            <el-descriptions-item :label="t('transfer.cargo.result.imported')">{{ importResult.imported }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.result.skipped')">{{ importResult.skipped }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.result.conflicts')">{{ importResult.conflicts }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.result.missingDeps')">{{ importResult.completeness?.missingDependencyCount ?? 0 }}</el-descriptions-item>
            <el-descriptions-item :label="t('transfer.cargo.result.unresolvedDeps')">{{ importResult.completeness?.unresolvedDependencyCount ?? 0 }}</el-descriptions-item>
          </el-descriptions>
          <div v-if="importSkippedRows.length" class="result-block">
            <el-alert
              type="warning"
              :closable="false"
              show-icon
              :title="t('transfer.cargo.result.skippedNote', { n: importSkippedRows.length })"
            />
            <el-table :data="importSkippedRows" size="small" border class="mt-2">
              <el-table-column prop="path" :label="t('transfer.cargo.result.path')" min-width="240" />
              <el-table-column prop="crateName" :label="t('cargo.protocol.crateLabel')" min-width="140" />
              <el-table-column prop="crateVersion" :label="t('common.version')" width="140" />
              <el-table-column prop="reason" :label="t('transfer.cargo.result.reason')" min-width="220" />
            </el-table>
          </div>
          <div v-if="setImportResult" class="result-block">
            <el-descriptions :column="appStore.mobile ? 1 : 3" border size="small">
              <el-descriptions-item :label="t('transfer.cargo.result.imported')">{{ setImportResult.imported }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.cargo.result.skipped')">{{ setImportResult.skipped }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.cargo.result.conflicts')">{{ setImportResult.conflicts }}</el-descriptions-item>
            </el-descriptions>
            <el-table :data="setImportResult.repositories" size="small" border class="mt-2">
              <el-table-column prop="registryCode" :label="t('transfer.cargo.result.registry')" min-width="160" />
              <el-table-column prop="fileName" :label="t('transfer.cargo.result.fileName')" min-width="220" />
              <el-table-column prop="imported" :label="t('transfer.cargo.result.imported')" width="100" />
              <el-table-column prop="skipped" :label="t('transfer.cargo.result.skipped')" width="100" />
              <el-table-column prop="conflicts" :label="t('transfer.cargo.result.conflicts')" width="100" />
            </el-table>
          </div>
          <div v-if="setSkippedRows.length" class="result-block">
            <el-alert
              type="warning"
              :closable="false"
              show-icon
              :title="t('transfer.cargo.result.skippedNote', { n: setSkippedRows.length })"
            />
            <el-table :data="setSkippedRows" size="small" border class="mt-2">
              <el-table-column prop="registryCode" :label="t('transfer.cargo.result.registry')" min-width="140" />
              <el-table-column prop="path" :label="t('transfer.cargo.result.path')" min-width="240" />
              <el-table-column prop="crateName" :label="t('cargo.protocol.crateLabel')" min-width="140" />
              <el-table-column prop="crateVersion" :label="t('common.version')" width="140" />
              <el-table-column prop="reason" :label="t('transfer.cargo.result.reason')" min-width="220" />
            </el-table>
          </div>
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.cargo.tab.pack')" name="pack">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.cargo.pack.section') }}</h2>
              <p>{{ t('transfer.cargo.pack.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-dropdown
                split-button
                type="primary"
                trigger="click"
                :disabled="!packFiles.length || packing || packingTask"
                :title="packDisabledReason"
                @click="pack"
                @command="handlePackCommand"
              >
                {{ packActionLabel }}
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="background">{{ t('transfer.cargo.pack.taskSubmit', { n: packFiles.length }) }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
            </div>
          </div>
          <div class="picker-stack">
            <FilePicker
              multiple
              accept=".crate"
              :label="t('transfer.cargo.pack.files')"
              :placeholder="t('transfer.cargo.pack.filesPlaceholder')"
              :summary="packFileSummary"
              @change="onPackFiles"
            />
            <FilePicker
              directory
              :label="t('transfer.cargo.pack.directory')"
              :placeholder="t('transfer.cargo.pack.directoryPlaceholder')"
              :summary="packDirectorySummary"
              @change="onPackDirectory"
            />
          </div>
          <p v-if="packFiles.length" class="field-hint">{{ t('transfer.cargo.pack.taskHint') }}</p>
          <p v-else class="field-hint">{{ t('transfer.cargo.pack.selectFilesHint') }}</p>
          <el-alert
            v-if="packFilteredNote"
            type="info"
            :closable="false"
            show-icon
            :title="packFilteredNote"
            class="result-block"
          />
          <div v-if="packReport" class="result-block">
            <el-alert
              type="warning"
              :closable="false"
              show-icon
              :title="t('transfer.cargo.pack.skippedTitle', { n: packReport.count })"
            />
            <el-table :data="packReportRows" size="small" border class="mt-2">
              <el-table-column prop="name" :label="t('transfer.cargo.pack.column.file')" min-width="220" />
              <el-table-column prop="reason" :label="t('transfer.cargo.pack.column.reason')" min-width="220" />
            </el-table>
          </div>
          <div v-if="packTask" class="result-block">
            <el-alert
              :type="packTaskType"
              :closable="false"
              show-icon
              :title="packTaskTitle"
            />
            <div class="form-actions">
              <el-button
                link
                type="primary"
                :disabled="packTask.status === 3 || packTask.status === 4"
                :title="packTask.status === 3 || packTask.status === 4 ? t('transfer.cargo.pack.taskFinished') : undefined"
                @click="refreshPackTask"
              >
                {{ t('transfer.cargo.pack.taskRefresh') }}
              </el-button>
              <el-button
                v-if="packTask.status === 3"
                link
                type="primary"
                @click="downloadPackTask"
              >
                {{ t('transfer.cargo.pack.taskDownload') }}
              </el-button>
            </div>
            <el-table v-if="packTaskSkippedRows.length" :data="packTaskSkippedRows" size="small" border class="mt-2">
              <el-table-column prop="name" :label="t('transfer.cargo.pack.taskColumn.file')" min-width="220" />
              <el-table-column prop="reason" :label="t('transfer.cargo.pack.taskColumn.reason')" min-width="220" />
            </el-table>
          </div>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>
<script setup lang="ts">
import { computed, watch } from 'vue';
import PanelHeading from '@/components/PanelHeading.vue';
import FilePicker from '@/components/FilePicker.vue';
import {
  CargoExportArtifactKindOptions,
  CrateVersionSourceOptions,
  JobStatusOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import { formatBytes, formatDateTime } from '@/utils/format';
import { useAppStore } from '@/store/app';
import { useCargoTransfer } from './useCargoTransfer';

defineOptions({ name: 'CargoTransferPage' });

// 状态、动作与 i18n 实例都由 useCargoTransfer 提供，页面只做模板装配。
const {
  t,
  activeTab,
  formError,
  cargoRepositories,
  registryCode,
  exporting,
  importing,
  packing,
  packingTask,
  packTask,
  creatingTask,
  exportForm,
  taskForm,
  taskRows,
  importResult,
  packFiles,
  crateImportJob,
  setImportResult,
  importSource,
  importMode,
  resumeUploadId,
  uploading,
  uploadPercent,
  uploadHint,
  uploadHintType,
  importJob,
  resumeRecord,
  resumeProgress,
  resumeStale,
  successTaskCount,
  runningTaskCount,
  failedTaskCount,
  importFileSummary,
  manifestSummary,
  volumeFilesSummary,
  setManifestSummary,
  setBundleFilesSummary,
  setSkippedRows,
  importSubmitLabel,
  importSkippedRows,
  packFileSummary,
  packFilteredNote,
  packDirectorySummary,
  packReport,
  packReportRows,
  packTaskType,
  packTaskTitle,
  packTaskSkippedRows,
  artifactsOf,
  downloadArtifact,
  loadRepositories,
  exportBundle,
  createTask,
  refreshTask,
  downloadTask,
  exportCatalog,
  taskCatalog,
  useResumeRecord,
  dismissResumeRecord,
  onImportFile,
  onManifestFile,
  onVolumeFiles,
  onSetManifestFile,
  onSetBundleFiles,
  onPackFiles,
  onPackDirectory,
  crateFilesSummary,
  crateDirectorySummary,
  crateDirectoryFilteredNote,
  onCrateFiles,
  onCrateDirectory,
  refreshCrateImportJob,
  importBundle,
  cancelUpload,
  refreshImportJob,
  packInBackground,
  refreshPackTask,
  downloadPackTask,
  pack
} = useCargoTransfer();

const {
  packageOptions: exportPackageOptions,
  versionOptions: exportVersionOptions,
  packageLoading: exportPackageLoading,
  versionLoading: exportVersionLoading,
  error: exportCatalogError,
  loadPackages: loadExportPackages
} = exportCatalog;
const {
  packageOptions: taskPackageOptions,
  versionOptions: taskVersionOptions,
  packageLoading: taskPackageLoading,
  versionLoading: taskVersionLoading,
  error: taskCatalogError,
  loadPackages: loadTaskPackages
} = taskCatalog;

const appStore = useAppStore();

watch(activeTab, () => {
  formError.value = '';
  importResult.value = null;
  setImportResult.value = null;
});

const packActionLabel = computed(() =>
  packing.value ? t('transfer.cargo.pack.packing') : t('transfer.cargo.pack.submit', { n: packFiles.value.length })
);

const packDisabledReason = computed(() => {
  if (!packFiles.value.length) {
    return t('transfer.cargo.pack.selectFilesHint');
  }
  if (packing.value || packingTask.value) {
    return t('transfer.cargo.pack.busyHint');
  }
  return undefined;
});

function handlePackCommand(command: string | number | object): void {
  if (command === 'background') {
    void packInBackground();
  }
}
</script>
