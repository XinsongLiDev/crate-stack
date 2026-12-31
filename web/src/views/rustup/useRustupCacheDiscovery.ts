/**
 * rustup 缓存页的清单发现：查询、分页、下载与按快照补齐缺失缓存。
 */
import { reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import { formatProblem } from '@/api/http';
import { downloadRustupCacheFile, fetchRustupCacheDiscovery, pullRustupCache } from '@/api/rustup';
import type { RustupCacheDiscoveryEntry } from '@/api/types';
import { buildCacheDiscoveryQuery, discoveryEntryKey, type CacheDiscoveryFilter } from './rustupCacheView';
import type { RustupCacheDownloadingKey } from './useRustupCacheEntries';

export function useRustupCacheDiscovery(downloadingKey: RustupCacheDownloadingKey) {
  const { t } = useI18n();
  const discoveryLoading = ref(false);
  const discoveryError = ref('');
  const discoveryRows = ref<RustupCacheDiscoveryEntry[]>([]);
  const discoveryTotal = ref(0);
  const discoveryPage = ref(1);
  const discoverySize = ref(20);
  const discoverySummary = reactive({ totalEntries: 0, cachedEntries: 0, cachedBytes: 0 });
  const discoveryQuery = reactive<CacheDiscoveryFilter>({});
  const pullingCache = ref(false);
  let discoveryLoaded = false;
  let discoverySequence = 0;

  /** 清单发现是否已成功加载过。 */
  function isDiscoveryLoaded(): boolean {
    return discoveryLoaded;
  }

  /** 加载清单发现列表。 */
  async function loadDiscovery(): Promise<void> {
    const sequence = ++discoverySequence;
    discoveryError.value = '';
    discoveryLoading.value = true;
    try {
      const result = await fetchRustupCacheDiscovery(
        buildCacheDiscoveryQuery(discoveryQuery, discoveryPage.value, discoverySize.value)
      );
      if (sequence !== discoverySequence) {
        return;
      }
      discoveryRows.value = result.page?.items ?? [];
      discoveryTotal.value = Number(result.page?.total ?? 0);
      discoverySummary.totalEntries = Number(result.summary?.totalEntries ?? 0);
      discoverySummary.cachedEntries = Number(result.summary?.cachedEntries ?? 0);
      discoverySummary.cachedBytes = Number(result.summary?.cachedBytes ?? 0);
      discoveryLoaded = true;
    } catch (error) {
      if (sequence === discoverySequence) {
        discoveryError.value = formatProblem(error, t('rustup.cache.discoveryLoadFailed'));
      }
    } finally {
      if (sequence === discoverySequence) {
        discoveryLoading.value = false;
      }
    }
  }

  /** 重新查询清单发现。 */
  function searchDiscovery(): void {
    discoveryPage.value = 1;
    void loadDiscovery();
  }

  /** 重置清单发现筛选条件。 */
  function resetDiscovery(): void {
    discoveryQuery.keyword = undefined;
    discoveryQuery.version = undefined;
    discoveryQuery.platform = undefined;
    discoveryQuery.component = undefined;
    discoveryQuery.fileType = undefined;
    discoveryQuery.cached = undefined;
    discoveryQuery.snapshotId = undefined;
    searchDiscovery();
  }

  /** 清单发现每页条数变化时回到第一页。 */
  function onDiscoverySizeChange(): void {
    discoveryPage.value = 1;
    void loadDiscovery();
  }

  /** 发现条目下载按钮的加载键。 */
  function discoveryKey(row: RustupCacheDiscoveryEntry): string {
    return discoveryEntryKey(row);
  }

  /** 下载发现条目；未缓存条目拉取成功后刷新本地缓存状态。 */
  async function downloadDiscoveryRow(row: RustupCacheDiscoveryEntry): Promise<void> {
    const key = discoveryKey(row);
    downloadingKey.value = key;
    let succeeded = false;
    try {
      await downloadRustupCacheFile(row.downloadUrl, row.fileName);
      succeeded = true;
    } catch {
      // saveDownload 已对失败做统一提示。
    } finally {
      if (downloadingKey.value === key) {
        downloadingKey.value = null;
      }
    }
    if (succeeded && !row.cached) {
      await loadDiscovery();
    }
  }

  /** 按快照当前范围在服务端补齐缺失缓存。 */
  async function pullMissingCache(): Promise<void> {
    if (!discoveryQuery.snapshotId || pullingCache.value) {
      return;
    }
    pullingCache.value = true;
    try {
      const task = await pullRustupCache({
        snapshotId: discoveryQuery.snapshotId,
        packageName: discoveryQuery.keyword || undefined,
        componentKind: discoveryQuery.component || undefined,
        hostTriple: discoveryQuery.platform || undefined,
        targetTriple: discoveryQuery.platform || undefined
      });
      ElMessage.success(t('rustup.cache.serverPullCreated', { id: task.id }));
    } catch (error) {
      discoveryError.value = formatProblem(error, t('rustup.cache.pullMissingFailed'));
    } finally {
      pullingCache.value = false;
    }
  }

  return {
    discoveryLoading,
    discoveryError,
    discoveryRows,
    discoveryTotal,
    discoveryPage,
    discoverySize,
    discoverySummary,
    discoveryQuery,
    pullingCache,
    isDiscoveryLoaded,
    loadDiscovery,
    searchDiscovery,
    resetDiscovery,
    onDiscoverySizeChange,
    discoveryKey,
    downloadDiscoveryRow,
    pullMissingCache
  };
}
