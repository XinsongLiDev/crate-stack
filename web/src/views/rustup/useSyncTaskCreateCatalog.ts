/**
 * 同步任务创建对话框的异步目录加载：平台/组件目录、版本候选与代理仓库。
 *
 * 所有候选只在对话框首次打开时按需拉取一次，失败时保留进行中的表单可用性。
 */
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { fetchRustupCatalog, fetchRustupSyncVersionOptions, type RustupSyncVersionOption } from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import type { ProxyRepositoryResponse, RustupGroupResponse, RustupPlatformResponse } from '@/api/types';
import { CUSTOM_COMPONENT_SCOPE } from './componentScope';
import { filterRustupProxyRepositories, proxyRepositoryLabel } from './syncTaskCreateForm';

/** 代理仓库分页拉取的单页大小，等于后端 `DEFAULT_MAX_SIZE`。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 `total` 异常导致死循环。 */
const MAX_PROXY_PAGES = 50;

export function useSyncTaskCreateCatalog() {
  const { t } = useI18n();

  /** 候选值目录（platform/component），首次开对话框时拉取一次。 */
  const catalogLoading = ref(false);
  const componentOptions = ref<string[]>([]);
  /** 后端下发的组件组（minimal / standard / full），用于把范围展开成具体组件。 */
  const componentGroups = ref<RustupGroupResponse[]>([]);
  /** 组件范围：默认最小工具链，避免选平台后顺手把全部组件拖下来。 */
  const componentScope = ref('minimal');
  /** 全局目录里的平台展示明细索引，用于补全版本平台目录的三维标签。 */
  let catalogPlatformIndex = new Map<string, RustupPlatformResponse>();
  /** 候选值目录是否已拉取过。 */
  let catalogLoaded = false;

  /** 组件组展示名：已知组走界面语言，未知组回退后端 label / name。 */
  function componentScopeLabel(group: RustupGroupResponse): string {
    const key = `rustup.sync.componentScope.${group.name}`;
    const translated = t(key);
    return translated === key ? group.label || group.name : translated;
  }

  /** 组件范围下拉项：后端组件组 + 自定义。 */
  const componentScopeOptions = computed(() => [
    ...componentGroups.value.map((group) => ({
      value: group.name,
      label: componentScopeLabel(group)
    })),
    { value: CUSTOM_COMPONENT_SCOPE, label: t('rustup.sync.componentScope.custom') }
  ]);

  /** 目录缺组件组时保留默认 minimal，提交时解析为 null 并被拦截，不能退回 custom + 空数组。 */
  function applyDefaultComponentScope(): void {
    if (
      componentGroups.value.length > 0 &&
      !componentGroups.value.some((item) => item.name === componentScope.value)
    ) {
      componentScope.value = componentGroups.value[0].name;
    }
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
      applyDefaultComponentScope();
      catalogLoaded = true;
    } catch {
      // 目录不可用时保留 allow-create 手填能力，不阻塞创建。
    } finally {
      catalogLoading.value = false;
    }
  }

  function getCatalogPlatformIndex(): Map<string, RustupPlatformResponse> {
    return catalogPlatformIndex;
  }

  function isCatalogLoaded(): boolean {
    return catalogLoaded;
  }

  /** 版本候选，来自版本目录。 */
  const versionOptions = ref<RustupSyncVersionOption[]>([]);
  const versionsLoading = ref(false);
  /** 版本目录是否已拉取过，避免每次开对话框都请求。 */
  let versionsLoaded = false;

  /** 加载版本候选；已加载或加载中时复用现有状态。 */
  async function loadVersions(): Promise<void> {
    if (versionsLoaded || versionsLoading.value) {
      return;
    }
    versionsLoading.value = true;
    try {
      versionOptions.value = await fetchRustupSyncVersionOptions();
      versionsLoaded = true;
    } finally {
      versionsLoading.value = false;
    }
  }

  /** 可作为 rustup 代理的仓库，只保留启用且声明了 rustup 协议的项。 */
  const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
  const proxyLoading = ref(false);
  /** 代理候选是否已拉取过。 */
  let proxyLoaded = false;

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
      proxyOptions.value = filterRustupProxyRepositories(collected);
      proxyLoading.value = false;
    }
  }

  /** 代理仓库下拉的展示文案：名称 + 编码。 */
  function proxyLabel(item: ProxyRepositoryResponse): string {
    return proxyRepositoryLabel(item);
  }

  return {
    catalogLoading,
    componentOptions,
    componentGroups,
    componentScope,
    componentScopeOptions,
    componentScopeLabel,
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
  };
}
