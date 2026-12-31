/**
 * 同步任务创建对话框的校验与提交状态机：预检、快照补拉预检、创建/补拉提交。
 *
 * 字段级校验提示在各字段就近展示；提交成功后统一关闭对话框并通知父页刷新。
 */
import { ref, type ComputedRef, type Ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import { formatProblem } from '@/api/http';
import {
  checkRustupMetadata,
  createRustupSyncTask,
  previewRustupSnapshotSupplement,
  supplementRustupSnapshot,
  supplementRustupSyncTask
} from '@/api/rustup';
import type {
  CreateRustupSyncRequest,
  RustupGroupResponse,
  RustupMetadataCheckResponse,
  RustupPlatformResponse,
  RustupSnapshotSupplementPreviewView
} from '@/api/types';
import { resolveComponentScope } from './componentScope';
import {
  buildCreateRequest,
  buildSupplementRequest,
  isPlatformCatalogReady,
  isProxySelectionValid,
  type PlatformScope
} from './syncTaskCreateForm';

export interface PlatformCatalogState {
  mode: number | undefined;
  loading: boolean;
  error: boolean;
  ready: boolean;
  optionCount: number;
}

export interface UseSyncTaskCreateSubmitOptions {
  form: CreateRustupSyncRequest;
  componentScope: Ref<string>;
  componentGroups: Ref<RustupGroupResponse[]>;
  platformScope: ComputedRef<PlatformScope>;
  /** 当前已选平台列表。 */
  platformSelection: Ref<string[]>;
  /** 当前版本平台目录候选，用于校验已选平台未被静默丢弃。 */
  getPlatformOptions: () => RustupPlatformResponse[];
  supplementMode: ComputedRef<boolean>;
  isSnapshotSupplement: ComputedRef<boolean>;
  sourceSnapshotId: () => number | null | undefined;
  sourceTaskId: () => number | null | undefined;
  supplementLoading: Ref<boolean>;
  supplementLoadError: Ref<boolean>;
  getPlatformCatalogState: () => PlatformCatalogState;
  onClose: () => void;
  onCreated: () => void;
}

export function useSyncTaskCreateSubmit(options: UseSyncTaskCreateSubmitOptions) {
  const { t } = useI18n();
  const { form, componentScope, componentGroups, platformScope } = options;

  /** 提交中状态：避免重复创建任务。 */
  const creating = ref(false);
  /** 预检或创建失败时在对话框内展示的完整错误。 */
  const submitError = ref('');
  /** 字段级校验提示：代理仓库、组件范围与平台目录；就近展示在对应表单项下方。 */
  const proxyRepositoriesError = ref('');
  const componentScopeError = ref('');
  const platformCatalogError = ref('');
  /** 元数据预检结果。 */
  const precheck = ref<RustupMetadataCheckResponse | null>(null);
  const prechecking = ref(false);
  /** 快照补拉范围预检结果。 */
  const snapshotPreview = ref<RustupSnapshotSupplementPreviewView | null>(null);
  const snapshotPreviewing = ref(false);
  /** 预检请求序号：重置或重复点击时丢弃过期响应。 */
  let precheckSequence = 0;
  let snapshotPreviewSequence = 0;

  /** 清空所有字段级校验提示。 */
  function clearValidationErrors(): void {
    proxyRepositoriesError.value = '';
    componentScopeError.value = '';
    platformCatalogError.value = '';
    submitError.value = '';
  }

  /** 重置预检结果与字段级校验提示。 */
  function resetSubmission(): void {
    precheckSequence += 1;
    snapshotPreviewSequence += 1;
    prechecking.value = false;
    snapshotPreviewing.value = false;
    precheck.value = null;
    snapshotPreview.value = null;
    clearValidationErrors();
  }

  /** 「选定范围」模式提交/预检前确认版本平台目录已成功加载。 */
  function ensurePlatformCatalogReady(): boolean {
    if (form.mode !== 2) {
      platformCatalogError.value = '';
      return true;
    }
    if (!isPlatformCatalogReady(options.getPlatformCatalogState())) {
      platformCatalogError.value = t('rustup.sync.platformCatalogRequired');
      return false;
    }
    const optionTriples = new Set(options.getPlatformOptions().map((item) => item.triple));
    if (options.platformSelection.value.some((triple) => !optionTriples.has(triple))) {
      platformCatalogError.value = t('rustup.sync.platformSelectionInvalid');
      return false;
    }
    platformCatalogError.value = '';
    return true;
  }

  /**
   * 按当前表单的通道 / 版本与代理选择预检元数据。
   *
   * 只发探测请求，不写库；代理顺序与真实拉取一致，用来在正式建任务前确认平台可用。
   */
  async function runPrecheck(): Promise<void> {
    if (!isProxySelectionValid(form)) {
      proxyRepositoriesError.value = t('rustup.sync.proxyRepositoriesRequired');
      return;
    }
    proxyRepositoriesError.value = '';
    submitError.value = '';
    const sequence = ++precheckSequence;
    prechecking.value = true;
    try {
      const result = await checkRustupMetadata({
        ...(options.supplementMode.value ? {} : { channel: form.channel }),
        version: form.version || undefined,
        proxySelectionMode: form.proxySelectionMode,
        proxyRepositoryIds: form.proxySelectionMode === 2 ? form.proxyRepositoryIds : []
      });
      if (sequence === precheckSequence) {
        precheck.value = result;
      }
    } catch (error) {
      if (sequence === precheckSequence) {
        submitError.value = formatProblem(error, t('rustup.sync.precheckRequestFailed'));
      }
    } finally {
      if (sequence === precheckSequence) {
        prechecking.value = false;
      }
    }
  }

  /** 快照补拉前预检合并范围、已缓存与跳过数量。 */
  async function runSnapshotPreview(): Promise<void> {
    const snapshotId = options.sourceSnapshotId();
    if (!snapshotId || snapshotPreviewing.value) {
      return;
    }
    const components = resolveComponentScope(componentScope.value, componentGroups.value, form.components ?? []);
    if (components === null) {
      componentScopeError.value = t('rustup.sync.componentScopeMissing');
      return;
    }
    componentScopeError.value = '';
    submitError.value = '';
    if (!ensurePlatformCatalogReady()) {
      return;
    }
    const sequence = ++snapshotPreviewSequence;
    snapshotPreviewing.value = true;
    try {
      const result = await previewRustupSnapshotSupplement(
        snapshotId,
        buildSupplementRequest(form, platformScope.value, components)
      );
      if (sequence === snapshotPreviewSequence) {
        snapshotPreview.value = result;
      }
    } catch (error) {
      if (sequence === snapshotPreviewSequence) {
        submitError.value = formatProblem(error, t('rustup.sync.snapshotPreviewFailed'));
      }
    } finally {
      if (sequence === snapshotPreviewSequence) {
        snapshotPreviewing.value = false;
      }
    }
  }

  /** 创建同步任务或补拉任务。 */
  async function submitCreate(): Promise<void> {
    if (creating.value) {
      return;
    }
    submitError.value = '';
    const proxyInvalid = !isProxySelectionValid(form);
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
    const sourceSnapshotId = options.sourceSnapshotId();
    const supplementSourceId = sourceSnapshotId ?? options.sourceTaskId();
    if (
      options.supplementMode.value &&
      (!supplementSourceId || options.supplementLoading.value || options.supplementLoadError.value)
    ) {
      return;
    }
    creating.value = true;
    try {
      if (options.isSnapshotSupplement.value && sourceSnapshotId) {
        const task = await supplementRustupSnapshot(
          sourceSnapshotId,
          buildSupplementRequest(form, platformScope.value, components)
        );
        options.onClose();
        ElMessage.success(t('rustup.sync.supplementCreated', { id: task.id }));
        options.onCreated();
        return;
      }
      const sourceTaskId = options.sourceTaskId();
      if (options.supplementMode.value && sourceTaskId) {
        const task = await supplementRustupSyncTask(
          sourceTaskId,
          buildSupplementRequest(form, platformScope.value, components)
        );
        options.onClose();
        ElMessage.success(t('rustup.sync.supplementCreated', { id: task.id }));
        options.onCreated();
        return;
      }
      // 单一选择按版本平台角色拆分：主机平台同时计入 Host 与 Target，交叉目标只计入 Target。
      const task = await createRustupSyncTask(buildCreateRequest(form, platformScope.value, components));
      options.onClose();
      ElMessage.success(t('rustup.sync.taskCreated', { id: task.id }));
      options.onCreated();
    } catch (error) {
      submitError.value = formatProblem(error, t('rustup.sync.actionFailed'));
    } finally {
      creating.value = false;
    }
  }

  return {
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
  };
}
