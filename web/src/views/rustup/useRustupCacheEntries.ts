/**
 * rustup 缓存页的缓存条目列表：查询、分页、勾选、裁剪与下载。
 */
import { computed, reactive, ref, type Ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import { formatProblem } from '@/api/http';
import { downloadRustupCacheFile, fetchRustupCache, trimRustupCache } from '@/api/rustup';
import type { RustupCacheEntry, TrimRustupCacheResponse } from '@/api/types';
import {
  buildCacheListQuery,
  cacheDownloadFallbackName,
  cacheEntryKey,
  isTrimFilterDisabled,
  isTrimmableCacheEntry,
  trimmableEntryIds,
  type CacheListFilter
} from './rustupCacheView';

/** 共享的下载加载键，缓存条目与发现条目同时只保留一个加载态。 */
export type RustupCacheDownloadingKey = Ref<string | null>;

export function useRustupCacheEntries(downloadingKey: RustupCacheDownloadingKey) {
  const { t } = useI18n();
  const loading = ref(false);
  const loadError = ref('');
  const trimming = ref(false);
  /** 裁剪前的字段级校验提示，紧邻裁剪操作区展示。 */
  const trimError = ref('');
  const rows = ref<RustupCacheEntry[]>([]);
  const total = ref(0);
  const page = ref(1);
  const size = ref(20);
  const summary = reactive({ totalEntries: 0, totalBytes: 0 });
  const selectedIds = ref<number[]>([]);
  const lastTrim = ref<TrimRustupCacheResponse | null>(null);
  const query = reactive<CacheListFilter>({});
  /** 列表加载请求序号，避免旧响应覆盖新筛选结果。 */
  let loadSequence = 0;

  /** 当前筛选来源不是代理缓存时，按筛选条件裁剪没有意义。 */
  const trimFilterDisabled = computed(() => isTrimFilterDisabled(query.source));

  /** 加载缓存列表。 */
  async function load(): Promise<void> {
    const sequence = ++loadSequence;
    loadError.value = '';
    loading.value = true;
    try {
      const result = await fetchRustupCache(buildCacheListQuery(query, page.value, size.value));
      if (sequence !== loadSequence) {
        return;
      }
      rows.value = result.page?.items ?? [];
      total.value = Number(result.page?.total ?? 0);
      summary.totalEntries = Number(result.summary?.totalEntries ?? 0);
      summary.totalBytes = Number(result.summary?.totalBytes ?? 0);
    } catch (error) {
      if (sequence === loadSequence) {
        loadError.value = formatProblem(error, t('rustup.cache.listLoadFailed'));
      }
    } finally {
      if (sequence === loadSequence) {
        loading.value = false;
      }
    }
  }

  /** 重新查询缓存列表。 */
  function search(): void {
    page.value = 1;
    void load();
  }

  /** 重置缓存筛选条件。 */
  function reset(): void {
    query.keyword = undefined;
    query.source = undefined;
    query.namespace = undefined;
    query.proxyRepositoryId = undefined;
    query.version = undefined;
    query.platform = undefined;
    query.component = undefined;
    query.fileType = undefined;
    query.snapshotId = undefined;
    lastTrim.value = null;
    search();
  }

  /** 每页条数变化时回到第一页。 */
  function onEntrySizeChange(): void {
    page.value = 1;
    void load();
  }

  /** 仅代理缓存条目（source = 1）参与裁剪。 */
  function isTrimmable(row: RustupCacheEntry): boolean {
    return isTrimmableCacheEntry(row);
  }

  /** 表格勾选变化，只保留代理缓存条目 ID。 */
  function onSelectionChange(items: RustupCacheEntry[]): void {
    selectedIds.value = trimmableEntryIds(items);
  }

  /** 缓存条目下载按钮的加载键。 */
  function entryKey(row: RustupCacheEntry): string {
    return cacheEntryKey(row);
  }

  /** 执行裁剪并刷新列表。 */
  async function runTrim(payload: { entryIds?: number[]; dryRun: boolean; byFilter?: boolean }): Promise<void> {
    if (!payload.byFilter && !(payload.entryIds ?? []).length) {
      trimError.value = t('rustup.cache.selectRequired');
      return;
    }
    trimError.value = '';
    if (!payload.byFilter && !payload.dryRun) {
      try {
        await ElMessageBox.confirm(
          t('rustup.cache.deleteConfirm', { count: (payload.entryIds ?? []).length }),
          t('rustup.cache.deleteTitle'),
          { type: 'warning' }
        );
      } catch {
        return;
      }
    }
    trimming.value = true;
    try {
      lastTrim.value = await trimRustupCache({
        entryIds: payload.byFilter ? undefined : payload.entryIds,
        proxyRepositoryId: payload.byFilter ? query.proxyRepositoryId : undefined,
        namespace: payload.byFilter ? query.namespace : undefined,
        dryRun: payload.dryRun
      });
      ElMessage.success(lastTrim.value.dryRun ? t('rustup.cache.dryRunDone') : t('rustup.cache.trimDone'));
      if (!lastTrim.value.dryRun) {
        selectedIds.value = [];
        await load();
      }
    } catch (error) {
      trimError.value = formatProblem(error, t('rustup.cache.trimFailed'));
    } finally {
      trimming.value = false;
    }
  }

  /** 裁剪勾选条目。 */
  function trimSelected(dryRun: boolean): Promise<void> {
    return runTrim({ entryIds: selectedIds.value, dryRun });
  }

  /** 处理裁剪下拉菜单动作。 */
  function handleTrimCommand(command: string): void {
    if (command === 'dryRunSelected') {
      void trimSelected(true);
      return;
    }
    if (command === 'deleteSelected') {
      void trimSelected(false);
      return;
    }
    void trimByFilter();
  }

  /** 按当前筛选条件裁剪代理缓存。 */
  function trimByFilter(): Promise<void> | void {
    if (trimFilterDisabled.value) {
      trimError.value = t('rustup.cache.trimFilterDisabledHint');
      return;
    }
    trimError.value = '';
    return runTrim({ dryRun: false, byFilter: true });
  }

  /** 删除单条代理缓存。 */
  function trimOne(row: RustupCacheEntry): Promise<void> | void {
    if (!isTrimmable(row)) {
      trimError.value = t('rustup.cache.trimFilterDisabledHint');
      return;
    }
    trimError.value = '';
    return runTrim({ entryIds: [row.id], dryRun: false });
  }

  /** 下载缓存条目。 */
  async function downloadEntry(row: RustupCacheEntry): Promise<void> {
    const key = entryKey(row);
    downloadingKey.value = key;
    const fallbackName = cacheDownloadFallbackName(row);
    try {
      await downloadRustupCacheFile(row.downloadUrl, fallbackName);
    } catch {
      // saveDownload 已对失败做统一提示。
    } finally {
      if (downloadingKey.value === key) {
        downloadingKey.value = null;
      }
    }
  }

  return {
    loading,
    loadError,
    trimming,
    trimError,
    rows,
    total,
    page,
    size,
    summary,
    selectedIds,
    lastTrim,
    query,
    trimFilterDisabled,
    load,
    search,
    reset,
    onEntrySizeChange,
    isTrimmable,
    onSelectionChange,
    entryKey,
    runTrim,
    trimSelected,
    handleTrimCommand,
    trimByFilter,
    trimOne,
    downloadEntry
  };
}
