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
import { computed, reactive, ref, watch } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PlatformPicker from '@/components/PlatformPicker.vue';
import {
  checkRustupMetadata,
  createRustupSyncTask,
  fetchRustupCatalog,
  fetchRustupSnapshot,
  fetchRustupSyncTaskLive,
  fetchRustupSyncVersionOptions,
  fetchRustupVersionPlatforms,
  previewRustupSnapshotSupplement,
  supplementRustupSnapshot,
  supplementRustupSyncTask,
  RUSTUP_CHANNELS,
  type RustupSyncVersionOption
} from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import { RustupProxySelectionModeOptions, RustupSnapshotModeOptions, textOf } from '@/api/enums';
import type {
  CreateRustupSyncRequest,
  ProxyRepositoryResponse,
  RustupGroupResponse,
  RustupMetadataCheckResponse,
  RustupPlatformResponse,
  RustupSnapshotResponse,
  RustupSnapshotSupplementPreviewView,
  RustupSyncTaskLiveResponse,
  RustupVersionPlatformsResponse
} from '@/api/types';
import { formatBytes } from '@/utils/format';
import { CUSTOM_COMPONENT_SCOPE, resolveComponentScope } from '../componentScope';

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

/** rustup 协议 code，用于筛掉只支持 Cargo 的代理仓库。 */
const RUSTUP_PROTOCOL_CODE = 2;
/** 代理仓库分页拉取的单页大小，等于后端 `DEFAULT_MAX_SIZE`。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 `total` 异常导致死循环。 */
const MAX_PROXY_PAGES = 50;

const { t } = useI18n();

const creating = ref(false);
/** 字段级校验提示：代理仓库、组件范围与平台目录；就近展示在对应表单项下方。 */
const proxyRepositoriesError = ref('');
const componentScopeError = ref('');
const platformCatalogError = ref('');
/** 是否为按快照补拉模式。 */
const isSnapshotSupplement = computed(() => Boolean(props.sourceSnapshotId));
/** 是否处于补拉模式。 */
const supplementMode = computed(() => Boolean(props.sourceSnapshotId || props.sourceTaskId));
/** 补拉源任务读取状态。 */
const supplementLoading = ref(false);
const supplementLoadError = ref(false);
/** 补拉源任务的同步模式，用于锁定下拉范围。 */
const sourceSyncMode = ref<number | null>(null);
/** 快照补拉范围预检结果。 */
const snapshotPreview = ref<RustupSnapshotSupplementPreviewView | null>(null);
const snapshotPreviewing = ref(false);
/** 对话框标题。 */
const dialogTitle = computed(() =>
  isSnapshotSupplement.value && props.sourceSnapshotId
    ? t('rustup.sync.supplementSnapshotTitleWithId', { id: props.sourceSnapshotId })
    : supplementMode.value && props.sourceTaskId
    ? t('rustup.sync.supplementTitleWithId', { id: props.sourceTaskId })
    : t('rustup.sync.createTitle')
);
/** 版本候选，来自版本目录。 */
const versionOptions = ref<RustupSyncVersionOption[]>([]);
const versionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let versionsLoaded = false;
/** 候选值目录（platform/component），首次开对话框时拉取一次。 */
const catalogLoading = ref(false);
const platformOptions = ref<RustupPlatformResponse[]>([]);
/** 全局目录里的平台展示明细索引，用于补全版本平台目录的三维标签。 */
let catalogPlatformIndex = new Map<string, RustupPlatformResponse>();
const componentOptions = ref<string[]>([]);
/** 后端下发的组件组（minimal / standard / full），用于把范围展开成具体组件。 */
const componentGroups = ref<RustupGroupResponse[]>([]);
/** 组件范围：默认最小工具链，避免选平台后顺手把全部组件拖下来。 */
const componentScope = ref('minimal');
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
/** 版本平台目录加载状态。 */
const versionPlatformsLoading = ref(false);
const versionPlatformsReady = ref(false);
const versionPlatformsError = ref(false);
const versionPlatformsSource = ref('');
const versionPlatformsResolved = ref('');
const versionPlatformsWarnings = ref<string[]>([]);
/** 已完成加载的版本平台键（版本或通道）。 */
let loadedPlatformKey = '';
/** 正在加载的版本平台键。 */
let loadingPlatformKey = '';
/** 在途版本平台请求，供并发调用方复用并等待同一结果。 */
let platformLoadPromise: Promise<void> | null = null;
let platformLoadPromiseKey = '';
/** 版本平台目录请求序号，防止旧响应覆盖新版本。 */
let versionPlatformsSequence = 0;
/** 可作为 rustup 代理的仓库，只保留启用且声明了 rustup 协议的项。 */
const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
const proxyLoading = ref(false);
/** 代理候选是否已拉取过。 */
let proxyLoaded = false;
/** 平台选择：单一列表只选一次，提交时按版本平台目录角色拆分为 Host 与 Target。 */
const platformSelection = ref<string[]>([]);
/** 元数据预检结果。 */
const precheck = ref<RustupMetadataCheckResponse | null>(null);
const prechecking = ref(false);
const form = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  includeRustup: true,
  components: [],
  proxySelectionMode: 1,
  proxyRepositoryIds: []
});

/** 组件范围下拉项：后端组件组 + 自定义。 */
const componentScopeOptions = computed(() => [
  ...componentGroups.value.map((group) => ({
    value: group.name,
    label: componentScopeLabel(group)
  })),
  { value: CUSTOM_COMPONENT_SCOPE, label: t('rustup.sync.componentScope.custom') }
]);

/** 补拉时可选同步模式：完整模式源保持完整，其余只允许选择范围或完整。 */
const syncModeOptions = computed(() => {
  if (supplementMode.value && sourceSyncMode.value !== 3) {
    return RustupSnapshotModeOptions.filter((item) => item.code === 2 || item.code === 3);
  }
  return RustupSnapshotModeOptions;
});

/** 组件组展示名：已知组走界面语言，未知组回退后端 label / name。 */
function componentScopeLabel(group: RustupGroupResponse): string {
  const key = `rustup.sync.componentScope.${group.name}`;
  const translated = t(key);
  return translated === key ? group.label || group.name : translated;
}

/** 对话框可见性变化。 */
function onVisibleChange(value: boolean): void {
  emit('update:modelValue', value);
}

/** 加载组件与平台展示明细目录。平台候选本身由版本平台目录接口提供。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    const catalog = await fetchRustupCatalog();
    catalogPlatformIndex = new Map(catalog.platforms.map((item) => [item.triple, item]));
    componentOptions.value = [...new Set([...catalog.components, ...catalog.packages])].sort();
    componentGroups.value = catalog.componentGroups ?? [];
    // 目录缺组件组时保留默认 minimal，提交时解析为 null 并被拦截，不能退回 custom + 空数组。
    if (componentGroups.value.length > 0 && !componentGroups.value.some((item) => item.name === componentScope.value)) {
      componentScope.value = componentGroups.value[0].name;
    }
    catalogLoaded = true;
  } catch {
    // 目录不可用时保留 allow-create 手填能力，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/** 构造全局目录缺失时的平台展示兜底（退化为 triple 拆解）。 */
function fallbackPlatform(triple: string): RustupPlatformResponse {
  const parts = triple.split('-');
  const arch = parts[0] || triple;
  const system = parts[1] || 'unknown';
  const environment = parts.slice(2).join('-') || 'unknown';
  return {
    triple,
    arch,
    system,
    systemLabel: system,
    environment,
    environmentLabel: environment,
    rustupInit: false
  };
}

/** 把版本平台目录响应合并成带 host/target 角色的平台候选项。 */
function buildVersionPlatformOptions(view: RustupVersionPlatformsResponse): RustupPlatformResponse[] {
  const hosts = new Map(view.hostPlatforms.filter((item) => item.available !== false).map((item) => [item.triple, item]));
  const targets = new Map(view.targetPlatforms.filter((item) => item.available !== false).map((item) => [item.triple, item]));
  const triples = [...new Set([...targets.keys(), ...hosts.keys()])].sort();
  return triples.map((triple) => {
    const base = catalogPlatformIndex.get(triple) ?? fallbackPlatform(triple);
    const host = hosts.get(triple);
    const target = targets.get(triple);
    return {
      ...base,
      hostAvailable: Boolean(host),
      targetAvailable: Boolean(target) || Boolean(host),
      components: [...new Set([...(host?.components ?? []), ...(target?.components ?? [])])].sort()
    };
  });
}

/** 重置版本平台目录状态，并让在途的旧请求失效。 */
function resetVersionPlatforms(): void {
  versionPlatformsSequence += 1;
  versionPlatformsLoading.value = false;
  versionPlatformsReady.value = false;
  versionPlatformsError.value = false;
  versionPlatformsSource.value = '';
  versionPlatformsResolved.value = '';
  versionPlatformsWarnings.value = [];
  platformOptions.value = [];
  loadedPlatformKey = '';
  loadingPlatformKey = '';
  platformLoadPromise = null;
  platformLoadPromiseKey = '';
}

/** 当前平台目录应解析的版本键：补拉固定版本；新建任务优先指定版本，否则按通道解析。 */
function versionPlatformKey(): string {
  return supplementMode.value ? form.version.trim() : form.version.trim() || form.channel.trim();
}

/**
 * 按目标版本加载平台目录。
 *
 * 加载成功后用可用平台过滤当前选择；同一版本/通道的并发或重复请求会被复用。
 */
async function requestVersionPlatforms(force = false): Promise<void> {
  if (!props.modelValue) {
    return;
  }
  if (form.mode !== 2) {
    versionPlatformsSequence += 1;
    versionPlatformsLoading.value = false;
    versionPlatformsReady.value = false;
    versionPlatformsError.value = false;
    versionPlatformsWarnings.value = [];
    loadingPlatformKey = '';
    return;
  }
  const key = versionPlatformKey();
  if (!key) {
    resetVersionPlatforms();
    return;
  }
  if (!force && versionPlatformsReady.value && loadedPlatformKey === key) {
    return;
  }
  if (!force && versionPlatformsLoading.value && loadingPlatformKey === key) {
    return;
  }
  const sequence = ++versionPlatformsSequence;
  loadingPlatformKey = key;
  versionPlatformsLoading.value = true;
  versionPlatformsReady.value = false;
  versionPlatformsError.value = false;
  try {
    const view = await fetchRustupVersionPlatforms(key);
    if (sequence !== versionPlatformsSequence) {
      return;
    }
    versionPlatformsSource.value = view.source;
    versionPlatformsResolved.value = view.resolvedVersion;
    versionPlatformsWarnings.value = [...(view.warnings ?? [])];
    const options = buildVersionPlatformOptions(view);
    platformOptions.value = options;
    const allowed = new Set(options.map((item) => item.triple));
    platformSelection.value = platformSelection.value.filter((triple) => allowed.has(triple));
    loadedPlatformKey = key;
    versionPlatformsReady.value = true;
  } catch {
    if (sequence !== versionPlatformsSequence) {
      return;
    }
    versionPlatformsError.value = true;
    versionPlatformsReady.value = false;
    versionPlatformsSource.value = '';
    versionPlatformsResolved.value = '';
    versionPlatformsWarnings.value = [];
    platformOptions.value = [];
    loadedPlatformKey = '';
  } finally {
    if (sequence === versionPlatformsSequence) {
      versionPlatformsLoading.value = false;
      if (loadingPlatformKey === key) loadingPlatformKey = '';
    }
  }
}

/** 加载版本平台目录；同一键的在途请求会被调用方共同等待。 */
function loadVersionPlatforms(force = false): Promise<void> {
  const key = versionPlatformKey();
  if (!force && platformLoadPromise && platformLoadPromiseKey === key) {
    return platformLoadPromise;
  }
  const promise = requestVersionPlatforms(force);
  platformLoadPromise = promise;
  platformLoadPromiseKey = key;
  void promise.finally(() => {
    if (platformLoadPromise === promise) {
      platformLoadPromise = null;
      platformLoadPromiseKey = '';
    }
  });
  return promise;
}

/** 平台目录来源文案：未知来源回退原始标识。 */
function platformSourceLabel(source: string): string {
  const key = `rustup.sync.platformCatalogSource.${source}`;
  const translated = t(key);
  return translated === key ? source : translated;
}

/** 平台选择器是否禁用：仅「选定范围」模式可用，目录加载中/失败时禁用。 */
const platformPickerDisabled = computed(
  () => form.mode !== 2 || versionPlatformsLoading.value || versionPlatformsError.value || !versionPlatformsReady.value
);

/** 按平台角色拆分当前选择：主机同时计入 target，交叉目标只计入 target。 */
const platformScope = computed(() => {
  const index = new Map(platformOptions.value.map((item) => [item.triple, item]));
  const hosts: string[] = [];
  const targets: string[] = [];
  for (const triple of platformSelection.value) {
    const item = index.get(triple);
    if (!item) continue;
    if (item.hostAvailable) hosts.push(triple);
    if (item.targetAvailable || item.hostAvailable) targets.push(triple);
  }
  return { hosts, targets };
});

/** 当前只选了交叉目标平台、没有选择主机平台。 */
const targetOnlySelection = computed(() => {
  if (platformSelection.value.length === 0) {
    return false;
  }
  const index = new Map(platformOptions.value.map((item) => [item.triple, item]));
  return !platformSelection.value.some((triple) => index.get(triple)?.hostAvailable === true);
});

/** 「选定范围」模式提交/预检前确认版本平台目录已成功加载。 */
function ensurePlatformCatalogReady(): boolean {
  if (form.mode !== 2) {
    platformCatalogError.value = '';
    return true;
  }
  if (
    versionPlatformsLoading.value ||
    versionPlatformsError.value ||
    !versionPlatformsReady.value ||
    platformOptions.value.length === 0
  ) {
    platformCatalogError.value = t('rustup.sync.platformCatalogRequired');
    return false;
  }
  platformCatalogError.value = '';
  return true;
}

/**
 * 加载可作为 rustup 代理的仓库。
 *
 * 只保留启用且协议包含 rustup 的项：Cargo 专用代理出现在这里会让用户选到必然失败的目标。
 */
async function loadProxyOptions(): Promise<void> {
  if (proxyLoaded || proxyLoading.value) {
    return;
  }
  proxyLoading.value = true;
  const collected: ProxyRepositoryResponse[] = [];
  try {
    for (let current = 1; current <= MAX_PROXY_PAGES; current += 1) {
      const result = await fetchProxyRepositories(current, PROXY_PAGE_SIZE);
      const items = result.items ?? [];
      collected.push(...items);
      if (items.length < PROXY_PAGE_SIZE || collected.length >= Number(result.total ?? 0)) {
        break;
      }
    }
    proxyLoaded = true;
  } finally {
    proxyOptions.value = collected.filter((item) => item.enabled && item.protocolTypes.includes(RUSTUP_PROTOCOL_CODE));
    proxyLoading.value = false;
  }
}

/** 代理仓库下拉的展示文案：名称 + 编码。 */
function proxyLabel(item: ProxyRepositoryResponse): string {
  return `${item.name} · ${item.code}`;
}

/** 重置对话框表单与补拉状态。 */
function resetForm(): void {
  form.channel = 'stable';
  form.version = '';
  form.mode = 2;
  form.includeRustup = true;
  form.components = [];
  form.proxySelectionMode = 1;
  form.proxyRepositoryIds = [];
  platformSelection.value = [];
  componentScope.value = 'minimal';
  if (componentGroups.value.length > 0 && !componentGroups.value.some((item) => item.name === componentScope.value)) {
    componentScope.value = componentGroups.value[0].name;
  }
  precheck.value = null;
  snapshotPreview.value = null;
  sourceSyncMode.value = null;
  supplementLoading.value = false;
  supplementLoadError.value = false;
  resetVersionPlatforms();
  clearValidationErrors();
}

/** 清空所有字段级校验提示。 */
function clearValidationErrors(): void {
  proxyRepositoriesError.value = '';
  componentScopeError.value = '';
  platformCatalogError.value = '';
}

/** 缓存状态文案。 */
function cacheStateLabel(state: number): string {
  const keys: Record<number, string> = {
    0: 'rustup.snapshots.cacheState.unknown',
    1: 'rustup.snapshots.cacheState.verified',
    2: 'rustup.snapshots.cacheState.missing',
    3: 'rustup.snapshots.cacheState.mismatched',
    4: 'rustup.snapshots.cacheState.failed'
  };
  return t(keys[state] ?? 'rustup.snapshots.cacheState.unknown');
}

/** 用源快照回填补拉表单；快照范围由后端合并，这里只展示版本与模式。 */
function applySnapshotSource(snapshot: RustupSnapshotResponse): void {
  sourceSyncMode.value = Number(snapshot.syncMode ?? 2);
  form.version = snapshot.version ?? '';
  form.mode = sourceSyncMode.value === 3 ? 3 : 2;
  form.includeRustup = false;
  platformSelection.value = [];
  componentScope.value = 'minimal';
  form.components = [];
  form.proxySelectionMode = 1;
  form.proxyRepositoryIds = [];
}

/** 比较两组组件（忽略空值、顺序与重复项）。 */
function sameComponentSet(left: string[], right: string[]): boolean {
  const a = [...new Set(left.map((item) => item.trim()).filter(Boolean))].sort();
  const b = [...new Set(right.map((item) => item.trim()).filter(Boolean))].sort();
  return a.length === b.length && a.every((item, index) => item === b[index]);
}

/** 用源任务范围回填补拉表单。 */
function applySupplementSource(live: RustupSyncTaskLiveResponse): void {
  const task = live.task;
  sourceSyncMode.value = Number(task.syncMode);
  form.version = task.resolvedVersion ?? task.requestedVersion ?? '';
  form.mode = sourceSyncMode.value === 3 ? 3 : 2;
  form.includeRustup = Boolean(task.includeRustup);
  platformSelection.value = [...new Set([...(live.hostTriples ?? []), ...(live.targetTriples ?? [])])];
  const components = [...(live.components ?? [])];
  const matchedGroup = componentGroups.value.find((group) => sameComponentSet(group.values ?? [], components));
  if (matchedGroup) {
    componentScope.value = matchedGroup.name;
    form.components = [];
  } else {
    componentScope.value = CUSTOM_COMPONENT_SCOPE;
    form.components = components;
  }
  form.proxySelectionMode = Number(task.proxySelectionMode ?? 1);
  form.proxyRepositoryIds = [...(live.proxyRepositoryIds ?? [])];
}

/** 打开序号，防止快速切换对话框时旧请求结果覆盖新表单。 */
let openSequence = 0;
/** 上一次打开是否为补拉模式，用于避免补拉数据残留到新建表单。 */
let previousSupplementMode = false;

/** 打开对话框时按需加载候选；补拉模式读取源任务后回填。 */
async function openDialog(): Promise<void> {
  const sequence = ++openSequence;
  clearValidationErrors();
  const isSnapshot = Boolean(props.sourceSnapshotId);
  const isTaskSupplement = !isSnapshot && Boolean(props.sourceTaskId);
  const isSupplement = isSnapshot || isTaskSupplement;
  if (isSupplement || previousSupplementMode) {
    resetForm();
  }
  previousSupplementMode = isSupplement;
  const catalogPromise = loadCatalog();
  void loadProxyOptions().catch(() => undefined);
  if (isSnapshot && props.sourceSnapshotId) {
    let snapshot: RustupSnapshotResponse | null = null;
    supplementLoading.value = true;
    supplementLoadError.value = false;
    try {
      const [loaded] = await Promise.all([
        fetchRustupSnapshot(props.sourceSnapshotId),
        catalogPromise
      ]);
      if (sequence !== openSequence) {
        return;
      }
      snapshot = loaded;
      applySnapshotSource(loaded);
    } catch {
      if (sequence !== openSequence) {
        return;
      }
      supplementLoadError.value = true;
      ElMessage.error(t('rustup.sync.supplementSourceLoadFailed'));
    } finally {
      if (sequence === openSequence) {
        supplementLoading.value = false;
      }
    }
    if (snapshot && sequence === openSequence) {
      await loadVersionPlatforms();
      if (sequence === openSequence) {
        runSnapshotPreview().catch(() => undefined);
      }
    }
    return;
  }
  if (isTaskSupplement && props.sourceTaskId) {
    supplementLoading.value = true;
    supplementLoadError.value = false;
    try {
      const [live] = await Promise.all([
        fetchRustupSyncTaskLive(props.sourceTaskId, { filePage: 1, fileSize: 1 }),
        catalogPromise
      ]);
      if (sequence !== openSequence) {
        return;
      }
      applySupplementSource(live);
      void loadVersionPlatforms();
    } catch {
      if (sequence !== openSequence) {
        return;
      }
      supplementLoadError.value = true;
      ElMessage.error(t('rustup.sync.supplementSourceLoadFailed'));
    } finally {
      if (sequence === openSequence) {
        supplementLoading.value = false;
      }
    }
    return;
  }
  if (!versionsLoaded && !versionsLoading.value) {
    versionsLoading.value = true;
    try {
      versionOptions.value = await fetchRustupSyncVersionOptions();
      versionsLoaded = true;
    } finally {
      versionsLoading.value = false;
    }
  }
  await catalogPromise;
  if (sequence === openSequence) {
    await loadVersionPlatforms();
  }
}

/** 切回自动模式时清空已指定的代理，避免提交无意义的 id 列表。 */
watch(
  () => form.proxySelectionMode,
  (mode) => {
    if (mode !== 2) {
      form.proxyRepositoryIds = [];
    }
    proxyRepositoriesError.value = '';
    precheck.value = null;
    snapshotPreview.value = null;
  }
);

/** 预检结果对应一组固定的通道 / 版本 / 代理，任一项变化即视为过期。 */
watch(
  () => [form.channel, form.version, form.proxyRepositoryIds.join(',')],
  () => {
    precheck.value = null;
  }
);

/** 平台 / 组件 / 模式或代理变化后，旧的快照补拉预检结果不再可信。 */
watch(
  () => [
    form.mode,
    form.includeRustup,
    form.proxySelectionMode,
    form.proxyRepositoryIds.join(','),
    platformSelection.value.join(','),
    componentScope.value,
    (form.components ?? []).join(',')
  ],
  () => {
    snapshotPreview.value = null;
  }
);

watch(
  () => props.modelValue,
  (visible) => {
    if (!visible) {
      return;
    }
    void openDialog();
  }
);

/** 代理、组件或平台目录变化后清除对应字段的就近校验提示。 */
watch(
  () => (form.proxyRepositoryIds ?? []).join(','),
  () => {
    proxyRepositoriesError.value = '';
  }
);
watch(
  () => [componentScope.value, (form.components ?? []).join(',')],
  () => {
    componentScopeError.value = '';
  }
);
watch(
  () => [
    form.version,
    form.channel,
    form.mode,
    versionPlatformsReady.value,
    versionPlatformsError.value,
    platformOptions.value.length
  ],
  () => {
    platformCatalogError.value = '';
  }
);

/** 版本/通道或同步模式变化时重载版本平台目录，并移除不可用平台。 */
watch(
  () => [props.modelValue, form.version, form.channel, form.mode] as const,
  ([visible, , , mode]) => {
    if (!visible) {
      return;
    }
    if (mode !== 2) {
      versionPlatformsSequence += 1;
      versionPlatformsLoading.value = false;
      versionPlatformsReady.value = false;
      versionPlatformsError.value = false;
      versionPlatformsWarnings.value = [];
      loadingPlatformKey = '';
      return;
    }
    if (!catalogLoaded) {
      return;
    }
    void loadVersionPlatforms();
  }
);

/**
 * 按当前表单的通道 / 版本与代理选择预检元数据。
 *
 * 只发探测请求，不写库；代理顺序与真实拉取一致，用来在正式建任务前确认平台可用。
 */
async function runPrecheck(): Promise<void> {
  if (form.proxySelectionMode === 2 && (form.proxyRepositoryIds ?? []).length === 0) {
    proxyRepositoriesError.value = t('rustup.sync.proxyRepositoriesRequired');
    return;
  }
  proxyRepositoriesError.value = '';
  prechecking.value = true;
  try {
    precheck.value = await checkRustupMetadata({
      ...(supplementMode.value ? {} : { channel: form.channel }),
      version: form.version || undefined,
      proxySelectionMode: form.proxySelectionMode,
      proxyRepositoryIds: form.proxySelectionMode === 2 ? form.proxyRepositoryIds : []
    });
  } finally {
    prechecking.value = false;
  }
}

/** 组装补拉请求体；快照补拉与任务补拉共用同一协议形状。 */
function buildSupplementRequest(components: string[]): CreateRustupSyncRequest {
  const proxyIds = form.proxyRepositoryIds ?? [];
  const scope = platformScope.value;
  return {
    version: form.version || undefined,
    mode: form.mode,
    includeRustup: form.includeRustup,
    components,
    hostTriples: scope.hosts,
    targetTriples: scope.targets,
    proxySelectionMode: form.proxySelectionMode,
    proxyRepositoryIds: form.proxySelectionMode === 2 ? proxyIds : []
  };
}

/** 快照补拉前预检合并范围、已缓存与跳过数量。 */
async function runSnapshotPreview(): Promise<void> {
  if (!props.sourceSnapshotId || snapshotPreviewing.value) {
    return;
  }
  const components = resolveComponentScope(componentScope.value, componentGroups.value, form.components ?? []);
  if (components === null) {
    componentScopeError.value = t('rustup.sync.componentScopeMissing');
    return;
  }
  componentScopeError.value = '';
  if (!ensurePlatformCatalogReady()) {
    return;
  }
  snapshotPreviewing.value = true;
  try {
    snapshotPreview.value = await previewRustupSnapshotSupplement(
      props.sourceSnapshotId,
      buildSupplementRequest(components)
    );
  } finally {
    snapshotPreviewing.value = false;
  }
}

/** 创建同步任务或补拉任务。 */
async function submitCreate(): Promise<void> {
  const proxyIds = form.proxyRepositoryIds ?? [];
  const proxyInvalid = form.proxySelectionMode === 2 && proxyIds.length === 0;
  proxyRepositoriesError.value = proxyInvalid ? t('rustup.sync.proxyRepositoriesRequired') : '';
  // 组件组未加载时不能把空数组当默认值提交，否则会被后端解释为“全部组件”。
  const components = resolveComponentScope(componentScope.value, componentGroups.value, form.components ?? []);
  componentScopeError.value = components === null ? t('rustup.sync.componentScopeMissing') : '';
  if (proxyInvalid || components === null) {
    return;
  }
  if (!ensurePlatformCatalogReady()) {
    return;
  }
  const supplementSourceId = props.sourceSnapshotId ?? props.sourceTaskId;
  if (supplementMode.value && (!supplementSourceId || supplementLoading.value || supplementLoadError.value)) {
    return;
  }
  creating.value = true;
  try {
    if (isSnapshotSupplement.value && props.sourceSnapshotId) {
      const task = await supplementRustupSnapshot(
        props.sourceSnapshotId,
        buildSupplementRequest(components)
      );
      emit('update:modelValue', false);
      ElMessage.success(t('rustup.sync.supplementCreated', { id: task.id }));
      emit('created');
      return;
    }
    if (supplementMode.value && props.sourceTaskId) {
      const task = await supplementRustupSyncTask(
        props.sourceTaskId,
        buildSupplementRequest(components)
      );
      emit('update:modelValue', false);
      ElMessage.success(t('rustup.sync.supplementCreated', { id: task.id }));
      emit('created');
      return;
    }
    const task = await createRustupSyncTask({
      ...form,
      components,
      // 单一选择按版本平台角色拆分：主机平台同时计入 Host 与 Target，交叉目标只计入 Target。
      hostTriples: platformScope.value.hosts,
      targetTriples: platformScope.value.targets,
      proxyRepositoryIds: form.proxySelectionMode === 2 ? proxyIds : []
    });
    emit('update:modelValue', false);
    ElMessage.success(t('rustup.sync.taskCreated', { id: task.id }));
    emit('created');
  } finally {
    creating.value = false;
  }
}
</script>
