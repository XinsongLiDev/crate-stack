/**
 * rustup 缓存页的候选值加载：来源代理仓库、版本、平台、组件与快照。
 */
import { ref } from 'vue';
import { fetchAllRustupSnapshots, fetchRustupCatalog, fetchRustupSyncVersionOptions } from '@/api/rustup';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import type { ProxyRepositoryResponse, RustupSnapshotResponse } from '@/api/types';
import type { CacheVersionOption } from './rustupCacheFilterOptions';
import { buildCacheFilterOptionsSnapshot } from './rustupCacheView';

/** 代理仓库分页拉取的单页大小。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 total 异常。 */
const MAX_PROXY_PAGES = 50;

export function useRustupCacheOptions() {
  const proxyOptions = ref<ProxyRepositoryResponse[]>([]);
  const proxyLoading = ref(false);
  let proxyLoaded = false;

  /** 加载来源代理候选，用于按代理筛选。 */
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
      proxyOptions.value = collected;
      proxyLoading.value = false;
    }
  }

  const optionLoading = ref(false);
  let optionLoaded = false;
  const versionOptions = ref<CacheVersionOption[]>([]);
  const platformOptions = ref<string[]>([]);
  const componentOptions = ref<string[]>([]);
  const snapshotOptions = ref<RustupSnapshotResponse[]>([]);

  /** 加载版本、平台与组件候选项，全部来自服务端已有数据。 */
  async function loadFilterOptions(): Promise<void> {
    if (optionLoaded || optionLoading.value) {
      return;
    }
    optionLoading.value = true;
    try {
      const [catalogResult, snapshotResult, versionResult] = await Promise.allSettled([
        fetchRustupCatalog(),
        fetchAllRustupSnapshots(),
        fetchRustupSyncVersionOptions()
      ]);
      const snapshot = buildCacheFilterOptionsSnapshot(catalogResult, snapshotResult, versionResult);
      versionOptions.value = snapshot.versionOptions;
      if (snapshot.snapshotOptions !== null) {
        snapshotOptions.value = snapshot.snapshotOptions;
      }
      platformOptions.value = snapshot.platformOptions;
      componentOptions.value = snapshot.componentOptions;
      optionLoaded = snapshot.loaded;
    } finally {
      optionLoading.value = false;
    }
  }

  return {
    proxyOptions,
    proxyLoading,
    loadProxyOptions,
    optionLoading,
    versionOptions,
    platformOptions,
    componentOptions,
    snapshotOptions,
    loadFilterOptions
  };
}
