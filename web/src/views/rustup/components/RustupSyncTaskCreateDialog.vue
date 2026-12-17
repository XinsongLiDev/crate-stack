<template>
  <el-dialog :model-value="modelValue" :title="t('rustup.sync.createTitle')" width="640px" @update:model-value="onVisibleChange">
    <el-form :model="form" label-width="auto">
      <el-form-item :label="t('rustup.sync.channel')">
        <el-select v-model="form.channel" class="w-full">
          <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.version')">
        <el-select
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
        <span class="field-hint">{{ t('rustup.sync.versionHint') }}</span>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.syncMode')">
        <el-select v-model="form.mode" class="w-full">
          <el-option v-for="item in RustupSnapshotModeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.targetPlatforms')">
        <PlatformPicker
          v-model="platformSelection"
          :platforms="platformOptions"
          :loading="catalogLoading"
          :placeholder="t('platformPicker.placeholder')"
        />
        <span class="field-hint">
          {{ t('rustup.sync.platformHint') }}
        </span>
        <el-alert v-if="platformFallback" type="info" :closable="false" show-icon class="mt-2" :title="t('rustup.sync.platformFallback')" />
      </el-form-item>
      <el-form-item :label="t('rustup.sync.includeRustup')">
        <el-switch v-model="form.includeRustup" />
        <span class="field-hint">{{ t('rustup.sync.includeRustupHint') }}</span>
      </el-form-item>
      <el-form-item :label="t('rustup.sync.componentScope')">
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
        <span class="field-hint">{{ t('rustup.sync.componentScopeHint') }}</span>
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
      <el-form-item v-if="form.proxySelectionMode === 2" :label="t('rustup.sync.proxyRepositories')">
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

    <div class="section-bar mt-3">
      <div class="section-text">
        <h4>{{ t('rustup.sync.precheckTitle') }}</h4>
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
      <el-button type="primary" :loading="creating" @click="submitCreate">{{ t('common.create') }}</el-button>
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
  fetchRustupSyncVersionOptions,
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
  RustupPlatformResponse
} from '@/api/types';
import { CUSTOM_COMPONENT_SCOPE, resolveComponentScope } from '../componentScope';

defineOptions({ name: 'RustupSyncTaskCreateDialog' });

const props = defineProps<{
  /** 对话框是否可见。 */
  modelValue: boolean;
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
/** 版本候选，来自版本目录。 */
const versionOptions = ref<RustupSyncVersionOption[]>([]);
const versionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let versionsLoaded = false;
/** 候选值目录（platform/component），首次开对话框时拉取一次。 */
const catalogLoading = ref(false);
const platformOptions = ref<RustupPlatformResponse[]>([]);
const componentOptions = ref<string[]>([]);
/** 后端下发的组件组（minimal / standard / full），用于把范围展开成具体组件。 */
const componentGroups = ref<RustupGroupResponse[]>([]);
/** 组件范围：默认最小工具链，避免选平台后顺手把全部组件拖下来。 */
const componentScope = ref('minimal');
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
/** 平台候选是否来自内置白名单（尚未同步任何快照）。 */
const platformFallback = ref(false);
/** 可作为 rustup 代理的仓库，只保留启用且声明了 rustup 协议的项。 */
const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
const proxyLoading = ref(false);
/** 代理候选是否已拉取过。 */
let proxyLoaded = false;
/** 平台选择：Host 与 Target 共用同一份列表，提交时同时写入两个字段。 */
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

/** 加载 host / target / 组件候选；目标矩阵为空时后端回落内置白名单。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    const catalog = await fetchRustupCatalog();
    platformOptions.value = catalog.platforms;
    platformFallback.value = catalog.platformsSource === 'builtin';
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

/** 打开对话框时按需加载候选。 */
function openCreate(): void {
  precheck.value = null;
  void loadCatalog();
  void loadProxyOptions();
  if (versionsLoaded || versionsLoading.value) {
    return;
  }
  versionsLoading.value = true;
  fetchRustupSyncVersionOptions()
    .then((options) => {
      versionOptions.value = options;
      versionsLoaded = true;
    })
    .finally(() => {
      versionsLoading.value = false;
    });
}

/** 切回自动模式时清空已指定的代理，避免提交无意义的 id 列表。 */
watch(
  () => form.proxySelectionMode,
  (mode) => {
    if (mode !== 2) {
      form.proxyRepositoryIds = [];
    }
    precheck.value = null;
  }
);

/** 预检结果对应一组固定的通道 / 版本 / 代理，任一项变化即视为过期。 */
watch(
  () => [form.channel, form.version, form.proxyRepositoryIds.join(',')],
  () => {
    precheck.value = null;
  }
);

watch(
  () => props.modelValue,
  (visible) => {
    if (!visible) {
      return;
    }
    openCreate();
  }
);

/**
 * 按当前表单的通道 / 版本与代理选择预检元数据。
 *
 * 只发探测请求，不写库；代理顺序与真实拉取一致，用来在正式建任务前确认平台可用。
 */
async function runPrecheck(): Promise<void> {
  if (form.proxySelectionMode === 2 && (form.proxyRepositoryIds ?? []).length === 0) {
    ElMessage.warning(t('rustup.sync.proxyRepositoriesRequired'));
    return;
  }
  prechecking.value = true;
  try {
    precheck.value = await checkRustupMetadata({
      channel: form.channel,
      version: form.version || undefined,
      proxySelectionMode: form.proxySelectionMode,
      proxyRepositoryIds: form.proxySelectionMode === 2 ? form.proxyRepositoryIds : []
    });
  } finally {
    prechecking.value = false;
  }
}

/** 创建同步任务。 */
async function submitCreate(): Promise<void> {
  const proxyIds = form.proxyRepositoryIds ?? [];
  if (form.proxySelectionMode === 2 && proxyIds.length === 0) {
    ElMessage.warning(t('rustup.sync.proxyRepositoriesRequired'));
    return;
  }
  // 组件组未加载时不能把空数组当默认值提交，否则会被后端解释为“全部组件”。
  const components = resolveComponentScope(componentScope.value, componentGroups.value, form.components ?? []);
  if (components === null) {
    ElMessage.warning(t('rustup.sync.componentScopeMissing'));
    return;
  }
  creating.value = true;
  try {
    const task = await createRustupSyncTask({
      ...form,
      components,
      // Host 与目标平台共用一份选择：过滤按 target 生效，rustup-init 预缓存只取有产物的子集（后端再兜一层）。
      hostTriples: platformSelection.value,
      targetTriples: platformSelection.value,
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
