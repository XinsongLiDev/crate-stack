/**
 * 同步任务创建对话框的版本平台目录：请求去抖、在途复用与竞态保护。
 *
 * 同一版本/通道的并发请求复用同一 Promise；旧请求序号失配即丢弃响应，
 * 防止快速切换版本时旧目录覆盖新表单。
 */
import { computed, ref, type Ref } from 'vue';
import { fetchRustupVersionPlatforms } from '@/api/rustup';
import type { CreateRustupSyncRequest, RustupPlatformResponse } from '@/api/types';
import {
  buildPlatformScope,
  buildVersionPlatformOptions,
  filterAllowedPlatformSelection,
  isTargetOnlySelection,
  resolveVersionPlatformKey
} from './syncTaskCreateForm';

export interface UseSyncTaskCreatePlatformsOptions {
  /** 对话框是否可见。 */
  visible: () => boolean;
  /** 当前表单（读取 channel / version / mode）。 */
  form: CreateRustupSyncRequest;
  /** 是否为补拉模式：补拉固定使用表单版本，新建任务按版本或通道解析。 */
  supplementMode: () => boolean;
  /** 当前平台选择，目录刷新后按可用平台过滤。 */
  platformSelection: Ref<string[]>;
  /** 全局目录里的平台展示明细索引。 */
  getCatalogPlatformIndex: () => Map<string, RustupPlatformResponse>;
}

export function useSyncTaskCreatePlatforms(options: UseSyncTaskCreatePlatformsOptions) {
  const { form, platformSelection, supplementMode } = options;

  /** 版本平台目录加载状态。 */
  const versionPlatformsLoading = ref(false);
  const versionPlatformsReady = ref(false);
  const versionPlatformsError = ref(false);
  const versionPlatformsSource = ref('');
  const versionPlatformsResolved = ref('');
  const versionPlatformsWarnings = ref<string[]>([]);
  const platformOptions = ref<RustupPlatformResponse[]>([]);
  /** 已完成加载的版本平台键（版本或通道）。 */
  let loadedPlatformKey = '';
  /** 正在加载的版本平台键。 */
  let loadingPlatformKey = '';
  /** 在途版本平台请求，供并发调用方复用并等待同一结果。 */
  let platformLoadPromise: Promise<void> | null = null;
  let platformLoadPromiseKey = '';
  /** 版本平台目录请求序号，防止旧响应覆盖新版本。 */
  let versionPlatformsSequence = 0;

  /** 当前平台目录应解析的版本键。 */
  function versionPlatformKey(): string {
    return resolveVersionPlatformKey(supplementMode(), form.version, form.channel);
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

  /** 非「选定范围」模式：让在途请求失效并清空加载状态，其余缓存字段按原行为保留。 */
  function deactivateVersionPlatforms(): void {
    versionPlatformsSequence += 1;
    versionPlatformsLoading.value = false;
    versionPlatformsReady.value = false;
    versionPlatformsError.value = false;
    versionPlatformsWarnings.value = [];
    loadingPlatformKey = '';
  }

  /**
   * 按目标版本加载平台目录。
   *
   * 加载成功后用可用平台过滤当前选择；同一版本/通道的并发或重复请求会被复用。
   */
  async function requestVersionPlatforms(force = false): Promise<void> {
    if (!options.visible()) {
      return;
    }
    if (form.mode !== 2) {
      deactivateVersionPlatforms();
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
      const nextPlatformOptions = buildVersionPlatformOptions(view, options.getCatalogPlatformIndex());
      platformOptions.value = nextPlatformOptions;
      platformSelection.value = filterAllowedPlatformSelection(platformSelection.value, nextPlatformOptions);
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

  /** 平台选择器是否禁用：仅「选定范围」模式可用，目录加载中/失败时禁用。 */
  const platformPickerDisabled = computed(
    () =>
      form.mode !== 2 ||
      versionPlatformsLoading.value ||
      versionPlatformsError.value ||
      !versionPlatformsReady.value
  );

  /** 按平台角色拆分当前选择：主机同时计入 target，交叉目标只计入 target。 */
  const platformScope = computed(() => buildPlatformScope(platformOptions.value, platformSelection.value));

  /** 当前只选了交叉目标平台、没有选择主机平台。 */
  const targetOnlySelection = computed(() =>
    isTargetOnlySelection(platformOptions.value, platformSelection.value)
  );

  /** 选定范围模式下平台目录的完整状态摘要，供提交前校验。 */
  function platformCatalogState() {
    return {
      mode: form.mode,
      loading: versionPlatformsLoading.value,
      error: versionPlatformsError.value,
      ready: versionPlatformsReady.value,
      optionCount: platformOptions.value.length
    };
  }

  return {
    versionPlatformsLoading,
    versionPlatformsReady,
    versionPlatformsError,
    versionPlatformsSource,
    versionPlatformsResolved,
    versionPlatformsWarnings,
    platformOptions,
    resetVersionPlatforms,
    deactivateVersionPlatforms,
    requestVersionPlatforms,
    loadVersionPlatforms,
    platformPickerDisabled,
    platformScope,
    targetOnlySelection,
    platformCatalogState
  };
}
