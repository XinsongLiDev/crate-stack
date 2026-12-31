<template>
  <el-dialog
    :model-value="modelValue"
    :title="dialogTitle"
    width="640px"
    :close-on-click-modal="false"
    @update:model-value="onVisibleChange"
  >
    <el-alert
      v-if="supplementMode"
      type="info"
      :closable="false"
      show-icon
      class="mb-3"
      :title="t('rustup.sync.supplementHint')"
    />
    <el-alert
      v-if="supplementMode && supplementLoading"
      type="info"
      :closable="false"
      show-icon
      class="mb-3"
      :title="t('rustup.sync.supplementLoadingSource')"
    />
    <el-alert
      v-if="supplementMode && supplementLoadError"
      type="error"
      :closable="false"
      show-icon
      class="mb-3"
      :title="t('rustup.sync.supplementSourceLoadFailed')"
    />
    <el-alert v-if="openError" type="error" :closable="false" show-icon class="mb-3" :title="openError" />
    <el-alert v-if="submitError" type="error" :closable="false" show-icon class="mb-3" :title="submitError" />
    <el-form :model="form" label-width="auto">
      <el-form-item v-if="!supplementMode" :label="t('rustup.sync.channel')">
        <el-select v-model="form.channel" class="w-full">
          <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.version')">
        <el-input v-if="supplementMode" :model-value="form.version" disabled />
        <el-select
          v-else
          v-model="form.version"
          filterable
          clearable
          :loading="versionsLoading"
          :placeholder="t('rustup.sync.versionPlaceholder')"
          class="w-full"
        >
          <el-option v-for="item in versionOptions" :key="item.version" :label="item.version" :value="item.version">
            <span>{{ item.version }}</span>
            <span class="version-hint">{{ item.hint }}</span>
          </el-option>
          <template #empty>
            <span class="version-empty">{{ versionsLoading ? t('rustup.sync.versionLoading') : t('rustup.sync.versionEmpty') }}</span>
          </template>
        </el-select>
        <span class="field-hint">{{ supplementMode ? t('rustup.sync.supplementVersionHint') : t('rustup.sync.versionHint') }}</span>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.syncMode')">
        <el-select v-model="form.mode" :disabled="supplementMode && sourceSyncMode === 3" class="w-full">
          <el-option v-for="item in syncModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
        </el-select>
        <span v-if="supplementMode" class="field-hint">{{ t('rustup.sync.supplementModeHint') }}</span>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.targetPlatforms')" :error="platformCatalogError">
        <PlatformPicker
          v-model="platformSelection"
          :platforms="platformOptions"
          :loading="catalogLoading || versionPlatformsLoading"
          :disabled="platformPickerDisabled"
          :placeholder="t('platformPicker.placeholder')"
        />
        <span class="field-hint">
          {{ form.mode === 2 ? t('rustup.sync.platformHint') : t('rustup.sync.platformModeHint') }}
        </span>
        <span v-if="form.mode === 2 && versionPlatformsReady && versionPlatformsResolved" class="field-hint">
          {{ t('rustup.sync.platformCatalogSource', { version: versionPlatformsResolved, source: platformSourceLabel(versionPlatformsSource) }) }}
        </span>
        <span v-if="form.mode === 2 && targetOnlySelection" class="field-hint">
          {{ t('rustup.sync.platformTargetOnlyHint') }}
        </span>
        <el-alert
          v-if="form.mode === 2 && (versionPlatformsError || (versionPlatformsReady && platformOptions.length === 0))"
          type="error"
          :closable="false"
          show-icon
          class="mt-2"
          :title="t('rustup.sync.platformCatalogLoadFailed')"
        />
        <el-alert
          v-for="(warning, index) in versionPlatformsWarnings"
          :key="index"
          type="warning"
          :closable="false"
          show-icon
          class="mt-2"
          :title="warning"
        />
      </el-form-item>
      <el-form-item :label="t('rustup.sync.includeRustup')">
        <el-switch v-model="form.includeRustup" />
        <span class="field-hint">{{ t('rustup.sync.includeRustupHint') }}</span>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.componentScope')" :error="componentScopeError">
        <el-select
          v-model="componentScope"
          :loading="catalogLoading"
          :placeholder="t('rustup.sync.componentScopePlaceholder')"
          class="w-full"
        >
          <el-option
            v-for="item in componentScopeOptions"
            :key="item.value"
            :label="item.label"
            :value="item.value"
          />
        </el-select>
        <span class="field-hint">{{ supplementMode ? t('rustup.sync.supplementComponentHint') : t('rustup.sync.componentScopeHint') }}</span>
      </el-form-item>
      <el-form-item v-if="componentScope === CUSTOM_COMPONENT_SCOPE" :label="t('rustup.sync.componentList')">
        <el-select
          v-model="form.components"
          multiple
          filterable
          allow-create
          default-first-option
          collapse-tags
          collapse-tags-tooltip
          :loading="catalogLoading"
          :placeholder="t('rustup.sync.componentsPlaceholder')"
          class="w-full"
        >
          <el-option v-for="item in componentOptions" :key="item" :label="item" :value="item" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.proxySelection')">
        <el-select v-model="form.proxySelectionMode" class="w-full">
          <el-option v-for="item in RustupProxySelectionModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
        </el-select>
        <span class="field-hint">{{ t('rustup.sync.proxySelectionHint') }}</span>
      </el-form-item>
      <el-form-item v-if="form.proxySelectionMode === 2" :label="t('rustup.sync.proxyRepositories')" :error="proxyRepositoriesError">
        <el-select
          v-model="form.proxyRepositoryIds"
          multiple
          filterable
          collapse-tags
          collapse-tags-tooltip
          :loading="proxyLoading"
          :placeholder="proxyOptions.length ? t('rustup.sync.proxyRepositoriesPlaceholder') : t('rustup.sync.proxyRepositoriesEmpty')"
          class="w-full"
        >
          <el-option v-for="item in proxyOptions" :key="item.id" :label="proxyLabel(item)" :value="item.id" />
        </el-select>
      </el-form-item>
    </el-form>

    <template v-if="isSnapshotSupplement">
      <div class="section-bar mt-3">
        <div class="section-text">
          <h2>{{ t('rustup.sync.supplementPreviewTitle') }}</h2>
          <p>{{ t('rustup.sync.supplementPreviewHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :loading="snapshotPreviewing" :icon="'Connection'" @click="runSnapshotPreview">
            {{ t('rustup.sync.supplementPreviewAction') }}
          </el-button>
        </div>
      </div>
      <el-alert
        v-if="snapshotPreview"
        class="result-block"
        type="info"
        :closable="false"
        show-icon
        :title="t('rustup.sync.supplementPreviewSummary', {
          existing: snapshotPreview.existingFileCount,
          added: snapshotPreview.newFileCount,
          cached: snapshotPreview.alreadyCachedCount,
          skipped: snapshotPreview.skippedCount,
          bytes: formatBytes(snapshotPreview.estimatedDownloadBytes)
        })"
      />
      <el-alert
        v-for="(warning, index) in snapshotPreview?.warnings ?? []"
        :key="index"
        class="result-block"
        type="warning"
        :closable="false"
        show-icon
        :title="warning"
      />
      <el-table v-if="snapshotPreview" class="result-block" :data="snapshotPreview.newFiles" border stripe size="small">
        <el-table-column prop="packageName" :label="t('rustup.snapshots.column.package')" min-width="140" show-overflow-tooltip />
        <el-table-column prop="componentKind" :label="t('rustup.snapshots.column.component')" width="120" />
        <el-table-column prop="hostTriple" :label="t('common.kicker.host')" min-width="150" show-overflow-tooltip />
        <el-table-column prop="targetTriple" :label="t('rustup.snapshots.target')" min-width="150" show-overflow-tooltip />
        <el-table-column prop="fileName" :label="t('rustup.snapshots.column.file')" min-width="200" show-overflow-tooltip />
        <el-table-column :label="t('common.size')" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('rustup.cache.cached')" width="100">
          <template #default="{ row }">{{ cacheStateLabel(row.cacheState) }}</template>
        </el-table-column>
      </el-table>
    </template>

    <div class="section-bar mt-3">
      <div class="section-text">
        <h2>{{ t('rustup.sync.precheckTitle') }}</h2>
        <p>{{ t('rustup.sync.precheckHint') }}</p>
      </div>
      <div class="toolbar-actions">
        <el-button :loading="prechecking" :icon="'Connection'" @click="runPrecheck">{{ t('rustup.sync.precheckAction') }}</el-button>
      </div>
    </div>
    <el-alert
      v-if="precheck"
      class="result-block"
      :type="precheck.anySuccess ? 'success' : 'error'"
      :closable="false"
      show-icon
      :title="precheck.anySuccess ? t('rustup.sync.precheckPassed') : t('rustup.sync.precheckFailed')"
      :description="t('rustup.sync.precheckSummary', { version: precheck.requestedVersion, path: precheck.manifestPath, count: precheck.items.length })"
    />
    <el-table v-if="precheck" class="result-block" :data="precheck.items" border stripe size="small">
      <el-table-column :label="t('rustup.sync.precheckProxy')" min-width="160" show-overflow-tooltip>
        <template #default="{ row }">{{ row.proxyCode || row.proxyRepositoryId || '-' }}</template>
      </el-table-column>
      <el-table-column :label="t('common.status')" width="90">
        <template #default="{ row }">
          <el-tag :type="row.success ? 'success' : 'danger'" effect="plain">{{ row.success ? t('common.yes') : t('common.no') }}</el-tag>
        </template>
      </el-table-column>
      <el-table-column :label="t('rustup.sync.precheckStatusCode')" width="90">
        <template #default="{ row }">{{ row.statusCode ?? '-' }}</template>
      </el-table-column>
      <el-table-column :label="t('rustup.sync.precheckElapsed')" width="100">
        <template #default="{ row }">{{ row.elapsedMillis }} ms</template>
      </el-table-column>
      <el-table-column :label="t('rustup.sync.precheckVersion')" width="120">
        <template #default="{ row }">{{ row.version ?? '-' }}</template>
      </el-table-column>
      <el-table-column :label="t('rustup.sync.precheckFiles')" width="110">
        <template #default="{ row }">{{ row.fileCount }} / {{ row.matrixEntryCount }}</template>
      </el-table-column>
      <el-table-column :label="t('rustup.sync.precheckMessage')" min-width="200" show-overflow-tooltip>
        <template #default="{ row }">{{ row.message || '-' }}</template>
      </el-table-column>
    </el-table>

    <template #footer>
      <el-button @click="onVisibleChange(false)">{{ t('common.cancel') }}</el-button>
      <el-button
        type="primary"
        :loading="creating"
        :disabled="supplementMode && (supplementLoading || supplementLoadError)"
        @click="submitCreate"
      >
        {{ supplementMode ? t('rustup.sync.supplementSubmit') : t('common.create') }}
      </el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import PlatformPicker from '@/components/PlatformPicker.vue';
import { RUSTUP_CHANNELS } from '@/api/rustup';
import { RustupProxySelectionModeOptions, textOf } from '@/api/enums';
import { formatBytes } from '@/utils/format';
import { CUSTOM_COMPONENT_SCOPE } from '../componentScope';
import { useSyncTaskCreateDialog } from '../useSyncTaskCreateDialog';

defineOptions({ name: 'RustupSyncTaskCreateDialog' });

const props = defineProps<{
  /** 对话框是否可见。 */
  modelValue: boolean;
  /** 补拉源任务 id；为空表示创建全新同步任务。 */
  sourceTaskId?: number | null;
  /** 补拉源快照 id；为空表示非快照补拉。与 sourceTaskId 互斥，优先使用快照。 */
  sourceSnapshotId?: number | null;
}>();

const emit = defineEmits<{
  /** 更新对话框可见性。 */
  (e: 'update:modelValue', value: boolean): void;
  /** 任务创建成功后通知父页刷新列表。 */
  (e: 'created'): void;
}>();

const {
  t,
  creating,
  submitError,
  proxyRepositoriesError,
  componentScopeError,
  platformCatalogError,
  isSnapshotSupplement,
  supplementMode,
  supplementLoading,
  supplementLoadError,
  openError,
  sourceSyncMode,
  snapshotPreview,
  snapshotPreviewing,
  dialogTitle,
  versionOptions,
  versionsLoading,
  catalogLoading,
  platformOptions,
  componentOptions,
  componentScope,
  componentScopeOptions,
  syncModeOptions,
  versionPlatformsLoading,
  versionPlatformsReady,
  versionPlatformsError,
  versionPlatformsSource,
  versionPlatformsResolved,
  versionPlatformsWarnings,
  proxyOptions,
  proxyLoading,
  platformSelection,
  precheck,
  prechecking,
  form,
  platformPickerDisabled,
  targetOnlySelection,
  platformSourceLabel,
  cacheStateLabel,
  proxyLabel,
  onVisibleChange,
  runPrecheck,
  runSnapshotPreview,
  submitCreate
} = useSyncTaskCreateDialog({
  props,
  onVisibleChange: (value) => emit('update:modelValue', value),
  onCreated: () => emit('created')
});
</script>
