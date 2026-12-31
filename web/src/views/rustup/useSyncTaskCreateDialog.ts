/**
 * 同步任务创建对话框的编排层：表单状态、补拉回填、打开时序与校验联动。
 *
 * 目录/代理异步加载在 useSyncTaskCreateCatalog，版本平台目录竞态在
 * useSyncTaskCreatePlatforms，预检与提交状态机在 useSyncTaskCreateSubmit。
 */
import { computed, reactive, ref, watch } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { formatProblem } from '@/api/http';
import {
  fetchRustupSnapshot,
  fetchRustupSyncTaskLive
} from '@/api/rustup';
import { RustupSnapshotModeOptions } from '@/api/enums';
import type {
  CreateRustupSyncRequest,
  RustupSnapshotResponse,
  RustupSyncTaskLiveResponse
} from '@/api/types';
import {
  createSyncTaskForm,
  resetSyncTaskForm,
  snapshotSupplementState,
  taskSupplementState
} from './syncTaskCreateForm';
import { useSyncTaskCreateCatalog } from './useSyncTaskCreateCatalog';
import { useSyncTaskCreatePlatforms } from './useSyncTaskCreatePlatforms';
import { useSyncTaskCreateSubmit } from './useSyncTaskCreateSubmit';

export interface SyncTaskCreateDialogProps {
  /** 对话框是否可见。 */
  modelValue: boolean;
  /** 补拉源任务 id；为空表示创建全新同步任务。 */
  sourceTaskId?: number | null;
  /** 补拉源快照 id；为空表示非快照补拉。与 sourceTaskId 互斥，优先使用快照。 */
  sourceSnapshotId?: number | null;
}

export interface UseSyncTaskCreateDialogOptions {
  props: SyncTaskCreateDialogProps;
  /** 更新对话框可见性（透传给父组件 v-model）。 */
  onVisibleChange: (value: boolean) => void;
  /** 任务创建成功后通知父页刷新列表。 */
  onCreated: () => void;
}

export function useSyncTaskCreateDialog(options: UseSyncTaskCreateDialogOptions) {
  const { t } = useI18n();
  const props = options.props;

  /** 是否为按快照补拉模式。 */
  const isSnapshotSupplement = computed(() => Boolean(props.sourceSnapshotId));
  /** 是否处于补拉模式。 */
  const supplementMode = computed(() => Boolean(props.sourceSnapshotId || props.sourceTaskId));
  /** 补拉源任务读取状态。 */
  const supplementLoading = ref(false);
  const supplementLoadError = ref(false);
  /** 非补拉模式打开对话框时的加载失败信息。 */
  const openError = ref('');
  /** 补拉源任务的同步模式，用于锁定下拉范围。 */
  const sourceSyncMode = ref<number | null>(null);
  /** 平台选择：单一列表只选一次，提交时按版本平台目录角色拆分为 Host 与 Target。 */
  const platformSelection = ref<string[]>([]);
  const form = reactive<CreateRustupSyncRequest>(createSyncTaskForm());

  const catalog = useSyncTaskCreateCatalog();
  const {
    catalogLoading,
    componentOptions,
    componentGroups,
    componentScope,
    componentScopeOptions,
    applyDefaultComponentScope,
    loadCatalog,
    getCatalogPlatformIndex,
    isCatalogLoaded,
    versionOptions,
    versionsLoading,
    loadVersions,
    proxyOptions,
    proxyLoading,
    loadProxyOptions,
    proxyLabel
  } = catalog;

  const platforms = useSyncTaskCreatePlatforms({
    visible: () => props.modelValue,
    form,
    supplementMode: () => supplementMode.value,
    platformSelection,
    getCatalogPlatformIndex
  });
  const {
    versionPlatformsLoading,
    versionPlatformsReady,
    versionPlatformsError,
    versionPlatformsSource,
    versionPlatformsResolved,
    versionPlatformsWarnings,
    platformOptions,
    resetVersionPlatforms,
    deactivateVersionPlatforms,
    loadVersionPlatforms,
    platformPickerDisabled,
    platformScope,
    targetOnlySelection,
    platformCatalogState
  } = platforms;

  const submit = useSyncTaskCreateSubmit({
    form,
    componentScope,
    componentGroups,
    platformScope,
    platformSelection,
    getPlatformOptions: () => platformOptions.value,
    supplementMode,
    isSnapshotSupplement,
    sourceSnapshotId: () => props.sourceSnapshotId,
    sourceTaskId: () => props.sourceTaskId,
    supplementLoading,
    supplementLoadError,
    getPlatformCatalogState: platformCatalogState,
    onClose: () => options.onVisibleChange(false),
    onCreated: options.onCreated
  });
  const {
    creating,
    submitError,
    proxyRepositoriesError,
    componentScopeError,
    platformCatalogError,
    precheck,
    prechecking,
    snapshotPreview,
    snapshotPreviewing,
    clearValidationErrors,
    resetSubmission,
    ensurePlatformCatalogReady,
    runPrecheck,
    runSnapshotPreview,
    submitCreate
  } = submit;

  /** 对话框标题。 */
  const dialogTitle = computed(() =>
    isSnapshotSupplement.value && props.sourceSnapshotId
      ? t('rustup.sync.supplementSnapshotTitleWithId', { id: props.sourceSnapshotId })
      : supplementMode.value && props.sourceTaskId
      ? t('rustup.sync.supplementTitleWithId', { id: props.sourceTaskId })
      : t('rustup.sync.createTitle')
  );

  /** 补拉时可选同步模式：完整模式源保持完整，其余只允许选择范围或完整。 */
  const syncModeOptions = computed(() => {
    if (supplementMode.value && sourceSyncMode.value !== 3) {
      return RustupSnapshotModeOptions.filter((item) => item.code === 2 || item.code === 3);
    }
    return RustupSnapshotModeOptions;
  });

  /** 对话框可见性变化。 */
  function onVisibleChange(value: boolean): void {
    options.onVisibleChange(value);
  }

  /** 平台目录来源文案：未知来源回退原始标识。 */
  function platformSourceLabel(source: string): string {
    const key = `rustup.sync.platformCatalogSource.${source}`;
    const translated = t(key);
    return translated === key ? source : translated;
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

  /** 重置对话框表单与补拉状态。 */
  function resetForm(): void {
    resetSyncTaskForm(form);
    platformSelection.value = [];
    componentScope.value = 'minimal';
    applyDefaultComponentScope();
    sourceSyncMode.value = null;
    supplementLoading.value = false;
    supplementLoadError.value = false;
    openError.value = '';
    resetVersionPlatforms();
    resetSubmission();
  }

  /** 用源快照回填补拉表单；快照范围由后端合并，这里只展示版本与模式。 */
  function applySnapshotSource(snapshot: RustupSnapshotResponse): void {
    const source = snapshotSupplementState(snapshot);
    sourceSyncMode.value = source.sourceSyncMode;
    form.version = source.version;
    form.mode = source.mode;
    form.includeRustup = source.includeRustup;
    platformSelection.value = [];
    componentScope.value = 'minimal';
    form.components = [];
    form.proxySelectionMode = 1;
    form.proxyRepositoryIds = [];
  }

  /** 用源任务范围回填补拉表单。 */
  function applySupplementSource(live: RustupSyncTaskLiveResponse): void {
    const source = taskSupplementState(live, componentGroups.value);
    sourceSyncMode.value = source.sourceSyncMode;
    form.version = source.version;
    form.mode = source.mode;
    form.includeRustup = source.includeRustup;
    platformSelection.value = source.platformSelection;
    componentScope.value = source.componentScope;
    form.components = source.components;
    form.proxySelectionMode = source.proxySelectionMode;
    form.proxyRepositoryIds = source.proxyRepositoryIds;
  }

  /** 打开序号，防止快速切换对话框时旧请求结果覆盖新表单。 */
  let openSequence = 0;
  /** 上一次打开是否为补拉模式，用于避免补拉数据残留到新建表单。 */
  let previousSupplementMode = false;

  /** 打开对话框时按需加载候选；补拉模式读取源任务后回填。 */
  async function openDialog(): Promise<void> {
    const sequence = ++openSequence;
    openError.value = '';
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
    try {
      await loadVersions();
      await catalogPromise;
    } catch (error) {
      if (sequence === openSequence) {
        openError.value = formatProblem(error, t('rustup.sync.versionLoadFailed'));
      }
      return;
    }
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
    () => [form.channel, form.version, (form.proxyRepositoryIds ?? []).join(',')],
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
      (form.proxyRepositoryIds ?? []).join(','),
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
        deactivateVersionPlatforms();
        return;
      }
      if (!isCatalogLoaded()) {
        return;
      }
      void loadVersionPlatforms();
    }
  );

  return {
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
    componentGroups,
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
    platformScope,
    targetOnlySelection,
    platformSourceLabel,
    cacheStateLabel,
    proxyLabel,
    onVisibleChange,
    ensurePlatformCatalogReady,
    runPrecheck,
    runSnapshotPreview,
    submitCreate
  };
}
