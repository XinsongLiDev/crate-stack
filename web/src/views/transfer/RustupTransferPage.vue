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
          <el-select v-model="repositoryCode" filterable allow-create :placeholder="t('transfer.rustup.repositoryPlaceholder')" class="w-[240px]">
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
              <h2>{{ t('transfer.rustup.export.section') }}</h2>
              <p>{{ t('transfer.rustup.export.hint') }}</p>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.export.mode')">
              <el-select v-model="exportSelection.mode" class="w-[180px]">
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
                class="w-[320px]"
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
            <el-form-item :label="t('transfer.rustup.export.archiveFormats')">
              <el-select v-model="exportSelection.archiveFormats" multiple collapse-tags class="w-[200px]">
                <el-option
                  v-for="item in archiveFormatOptions"
                  :key="item.value"
                  :label="item.label"
                  :value="item.value"
                />
              </el-select>
            </el-form-item>
          </el-form>
          <el-collapse v-model="exportAdvancedOpen" class="mt-2">
            <el-collapse-item name="advanced" :title="t('transfer.rustup.export.advanced')">
              <el-form :inline="true" label-width="auto" class="query-form">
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
                    v-model="componentGroups"
                    multiple
                    collapse-tags
                    collapse-tags-tooltip
                    :disabled="exportSelection.mode !== 2"
                    :placeholder="t('transfer.rustup.export.componentPlaceholder')"
                    class="w-[220px]"
                  >
                    <el-option
                      v-for="item in componentGroupOptions"
                      :key="item.value"
                      :label="item.label"
                      :value="item.value"
                    />
                  </el-select>
                </el-form-item>
                <el-form-item :label="t('transfer.rustup.export.maxVolumeSize')">
                  <el-input-number v-model="maxVolumeSizeMb" :min="1" :max="102400" controls-position="right" class="w-[160px]" />
                  <span class="field-unit">MB</span>
                </el-form-item>
                    </el-form>
            </el-collapse-item>
          </el-collapse>

          <div class="form-actions">
            <el-button
              type="primary"
              :icon="'Download'"
              :loading="exportingSelection"
              :disabled="exportActionBusy"
              :title="exportActionBusy && !exportingSelection ? t('transfer.rustup.export.busyHint') : undefined"
              @click="exportBySelection"
            >
              {{ t('transfer.rustup.export.exportBySelection') }}
            </el-button>
            <el-dropdown
              trigger="click"
              :disabled="exportActionBusy"
              :title="exportActionBusy ? t('transfer.rustup.export.busyHint') : undefined"
              @command="handleExportCommand"
            >
              <el-button :disabled="exportActionBusy">
                {{ t('transfer.rustup.export.moreActions') }}
                <el-icon class="ml-1"><ArrowDown /></el-icon>
              </el-button>
              <template #dropdown>
                <el-dropdown-menu>
                  <el-dropdown-item command="task" :disabled="taskCreating">{{ t('transfer.rustup.export.createTask') }}</el-dropdown-item>
                  <el-dropdown-item command="precheck" :disabled="prechecking" divided>{{ t('transfer.rustup.export.precheck') }}</el-dropdown-item>
                  <el-dropdown-item command="multi" :disabled="voluming">{{ t('transfer.rustup.export.multiVolume') }}</el-dropdown-item>
                  <el-dropdown-item command="direct" :disabled="exporting" divided>{{ t('transfer.rustup.export.downloadTar') }}</el-dropdown-item>
                </el-dropdown-menu>
              </template>
            </el-dropdown>
          </div>

          <template v-if="precheckResult">
            <div class="section-bar result-block">
              <div class="section-text">
                <h2>{{ t('transfer.rustup.precheck.section') }}</h2>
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
                <h2>{{ t('transfer.rustup.volumes.section') }}</h2>
                <p>{{ t('transfer.rustup.volumes.hint') }}</p>
              </div>
              <div class="toolbar-actions">
                <el-button size="small" :icon="'Document'" @click="downloadExportFile(volumeResult.manifestFileName)">{{ t('transfer.rustup.volumes.downloadManifest') }}</el-button>
              </div>
            </div>
            <el-descriptions :column="3" border size="small">
              <el-descriptions-item :label="t('transfer.rustup.volumes.snapshots')">{{ volumeResult.snapshotCount }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.count')">{{ volumeResult.totalVolumes }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.totalSize')">{{ formatBytes(volumeResult.totalSizeBytes) }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.manifest')" :span="2">{{ volumeResult.manifestFileName }}</el-descriptions-item>
              <el-descriptions-item :label="t('transfer.rustup.volumes.versions')">{{ volumeResult.versions?.join(', ') || '-' }}</el-descriptions-item>
            </el-descriptions>
            <el-table v-if="volumeArtifacts.length" :data="volumeArtifacts" border stripe size="small" class="result-block">
              <el-table-column prop="name" :label="t('transfer.rustup.volumes.file')" min-width="220" show-overflow-tooltip />
              <el-table-column :label="t('common.actions')" width="120" :fixed="appStore.mobile ? false : 'right'">
                <template #default="{ row }">
                  <div class="row-actions">
                    <el-button link type="primary" @click="downloadExportFile(row.name)">{{ t('transfer.rustup.task.download') }}</el-button>
                  </div>
                </template>
              </el-table-column>
            </el-table>
          </template>
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.rustup.tab.task')" name="task">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.rustup.task.section') }}</h2>
              <p>{{ t('transfer.rustup.task.hint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button
                type="primary"
                :icon="'Download'"
                :disabled="exportTask?.status !== 3"
                :title="exportTask?.status !== 3 ? t('transfer.rustup.task.downloadUnavailable') : undefined"
                @click="downloadTaskBundle"
              >
                {{ t('transfer.rustup.task.downloadBundle') }}
              </el-button>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.task.id')">
              <el-input v-model="exportTaskId" :placeholder="t('transfer.rustup.task.idPlaceholder')" class="w-[240px]" clearable />
            </el-form-item>
            <el-form-item :label="t('transfer.rustup.task.autoRefresh')">
              <el-switch v-model="taskAutoRefresh" />
            </el-form-item>
          </el-form>
          <div class="form-actions">
            <el-button :icon="'Refresh'" :loading="taskLoading" @click="refreshExportTask">{{ t('common.refresh') }}</el-button>
          </div>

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
            <el-table-column :label="t('common.actions')" width="120" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" @click="downloadTaskArtifact(row.fileName)">{{ t('transfer.rustup.task.download') }}</el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('transfer.rustup.task.empty')" :image-size="70" />
        </el-tab-pane>

        <el-tab-pane :label="t('transfer.rustup.tab.import')" name="import">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('transfer.rustup.import.section') }}</h2>
              <p>{{ t('transfer.rustup.import.hint') }}</p>
            </div>
          </div>
          <el-alert v-if="formError" type="error" :closable="false" show-icon :title="formError" class="result-block" />
          <el-form :inline="true" label-width="auto" class="query-form">
            <el-form-item :label="t('transfer.rustup.import.mode')">
              <el-select v-model="importMode" class="w-[180px]">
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
                class="w-[320px]"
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
                class="w-[220px]"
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
              <el-button
                type="primary"
                :icon="'Upload'"
                :loading="importing"
                :disabled="!singleFile"
                :title="!singleFile ? t('transfer.rustup.import.selectSingleFirst') : undefined"
                @click="importSingle"
              >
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
                :title="!manifestFile || !multiVolumeFiles.length ? t('transfer.rustup.import.selectMultiFirst') : undefined"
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
            <template v-if="!sessionId">
              <div class="section-bar result-block">
                <div class="section-text">
                  <h2>{{ t('transfer.rustup.import.stepSession') }}</h2>
                  <p>{{ t('transfer.rustup.import.stepSessionHint') }}</p>
                </div>
              </div>
              <div class="picker-stack">
                <span class="picker-label">{{ t('transfer.rustup.import.volumeManifest') }}</span>
                <FilePicker
                  accept=".json"
                  :label="t('transfer.rustup.import.pickManifest')"
                  :placeholder="t('transfer.rustup.import.sessionManifestPlaceholder')"
                  :summary="sessionManifestSummary"
                  @change="onSessionManifestFiles"
                />
              </div>
              <div class="form-actions">
                <el-button
                  type="primary"
                  :icon="'Plus'"
                  :loading="sessionCreating"
                  :disabled="!sessionManifestFile"
                  :title="!sessionManifestFile ? t('transfer.rustup.import.selectManifestFirst') : undefined"
                  @click="createSession"
                >
                  {{ t('transfer.rustup.import.createSession') }}
                </el-button>
              </div>
              <el-collapse class="mt-3">
                <el-collapse-item name="resume" :title="t('transfer.rustup.import.resumeExisting')">
                  <div class="session-bar">
                    <el-input v-model="resumeUploadId" :placeholder="t('transfer.rustup.import.resumeIdPlaceholder')" class="w-[240px]" clearable />
                    <el-button
                      :loading="sessionResuming"
                      :disabled="!resumeUploadId"
                      :title="!resumeUploadId ? t('transfer.rustup.import.enterSessionId') : undefined"
                      @click="resumeSession"
                    >{{ t('transfer.rustup.import.resumeSession') }}</el-button>
                  </div>
                </el-collapse-item>
              </el-collapse>
            </template>

            <div class="section-bar result-block">
              <div class="section-text">
                <h2>{{ t('transfer.rustup.import.stepUpload') }}</h2>
                <p>{{ t('transfer.rustup.import.stepUploadHint') }}</p>
              </div>
              <div v-if="sessionId" class="toolbar-actions">
                <el-tag type="success" effect="plain">{{ t('transfer.rustup.import.sessionTag', { id: sessionId }) }}</el-tag>
              </div>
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
            <p v-if="!sessionId" class="field-hint">{{ t('transfer.rustup.import.createSessionFirst') }}</p>
            <div class="session-bar">
              <span class="field-hint">{{ t('transfer.rustup.import.uploadedVolumesLabel', { volumes: uploadedVolumes.join(', ') || t('common.none') }) }}</span>
              <el-button
                :icon="'Upload'"
                :loading="uploadingVolumes"
                :disabled="!sessionId || !volumeFiles.length"
                :title="!sessionId ? t('transfer.rustup.import.createSessionFirst') : (!volumeFiles.length ? t('transfer.rustup.import.selectVolumesFirst') : undefined)"
                @click="uploadVolumes"
              >
                {{ t('transfer.rustup.import.uploadVolumes', { n: volumeFiles.length }) }}
              </el-button>
              <el-button v-if="uploadingVolumes" :icon="'Close'" @click="cancelVolumeUpload">{{ t('transfer.rustup.import.cancelUpload') }}</el-button>
            </div>
            <div class="form-actions">
              <el-button
                type="primary"
                :loading="completing"
                :disabled="!sessionId"
                :title="!sessionId ? t('transfer.rustup.import.createSessionFirst') : undefined"
                @click="completeSession"
              >{{ t('transfer.rustup.import.complete') }}</el-button>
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
            <el-table-column :label="t('common.actions')" width="120" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button
                    link
                    type="primary"
                    :disabled="!row.snapshotId"
                    :title="!row.snapshotId ? t('transfer.rustup.result.noSnapshot') : undefined"
                    @click="openSupplement(row.snapshotId)"
                  >
                    {{ t('transfer.rustup.result.supplement') }}
                  </el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
        </el-tab-pane>
      </el-tabs>
    </el-card>

    <RustupSyncTaskCreateDialog
      v-model="supplementVisible"
      :source-snapshot-id="supplementSnapshotId"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useAppStore } from '@/store/app';
import PanelHeading from '@/components/PanelHeading.vue';
import FilePicker from '@/components/FilePicker.vue';
import PlatformPicker from '@/components/PlatformPicker.vue';
import RustupSyncTaskCreateDialog from '@/views/rustup/components/RustupSyncTaskCreateDialog.vue';
import {
  JobStatusOptions,
  RustupExportArtifactKindOptions,
  RustupExportSelectionModeOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import { formatBytes, formatDateTime } from '@/utils/format';
import { useRustupTransfer } from './useRustupTransfer';

defineOptions({ name: 'RustupTransferPage' });

const appStore = useAppStore();
const supplementVisible = ref(false);
const supplementSnapshotId = ref<number | null>(null);
const exportAdvancedOpen = ref(false);

/** 打开导入结果快照的补拉对话框。 */
function openSupplement(snapshotId: number | null | undefined): void {
  if (!snapshotId) {
    return;
  }
  supplementSnapshotId.value = snapshotId;
  supplementVisible.value = true;
}

const {
  t,
  platformOptions,
  catalogLoading,
  componentGroupOptions,
  archiveFormatOptions,
  promoteChannelOptions,
  activeTab,
  formError,
  rustupRepositories,
  repositoryCode,
  exporting,
  exportingSelection,
  voluming,
  importing,
  multiImporting,
  sessionCreating,
  sessionResuming,
  uploadingVolumes,
  completing,
  taskCreating,
  taskLoading,
  maxVolumeSizeMb,
  volumeResult,
  importResults,
  singleFile,
  manifestFile,
  multiVolumeFiles,
  sessionId,
  sessionManifestFile,
  resumeUploadId,
  uploadedVolumes,
  volumeFiles,
  volumeUploadMode,
  volumeUploadPercent,
  volumeUploadHint,
  volumeUploadHintType,
  resumeRecord,
  resumeUploadedVolumes,
  resumeStale,
  exportTaskId,
  exportTask,
  importTask,
  exportArtifacts,
  taskAutoRefresh,
  exportSelection,
  exportPlatforms,
  componentGroups,
  prechecking,
  precheckResult,
  promoteChannels,
  versionOptions,
  versionsLoading,
  importMode,
  importVersions,
  importSource,
  singleFileSummary,
  manifestFileSummary,
  multiVolumeSummary,
  volumeFilesSummary,
  sessionManifestSummary,
  taskProgressStatus,
  refreshAll,
  resumeFromRecord,
  dismissResumeRecord,
  runPrecheck,
  exportDirect,
  exportBySelection,
  exportMultiVolume,
  downloadExportFile,
  refreshExportTask,
  createExportTask,
  downloadTaskBundle,
  downloadTaskArtifact,
  onSingleFiles,
  onManifestFiles,
  onMultiVolumeFiles,
  importSingle,
  importMultiVolume,
  createSession,
  resumeSession,
  onSessionManifestFiles,
  onVolumeFiles,
  uploadVolumes,
  cancelVolumeUpload,
  importTaskRunning,
  completeSession,
} = useRustupTransfer();

/** 多卷导出结果中的卷文件列表。 */
const volumeArtifacts = computed(() => (volumeResult.value?.volumeFileNames ?? []).map((name) => ({ name })));

/** 导出动作执行中：避免同时触发多个导出请求。 */
const exportActionBusy = computed(
  () => prechecking.value || exporting.value || exportingSelection.value || voluming.value || taskCreating.value
);

/** 导出更多动作；创建任务成功后切到任务跟踪页签。 */
watch(activeTab, () => {
  formError.value = '';
});

async function handleExportCommand(command: string): Promise<void> {
  if (command === 'task') {
    const previousTaskId = exportTaskId.value;
    await createExportTask();
    if (exportTaskId.value && exportTaskId.value !== previousTaskId) {
      activeTab.value = 'task';
    }
    return;
  }
  if (command === 'precheck') {
    await runPrecheck();
    return;
  }
  if (command === 'multi') {
    await exportMultiVolume();
    return;
  }
  if (command === 'direct') {
    await exportDirect();
  }
}
</script>
