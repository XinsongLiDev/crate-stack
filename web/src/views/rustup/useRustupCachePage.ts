/**
 * rustup 缓存页的状态与动作编排：页签、刷新与三组子组合式装配。
 *
 * 候选值加载在 useRustupCacheOptions，缓存列表与裁剪在 useRustupCacheEntries，
 * 清单发现在 useRustupCacheDiscovery。
 */
import { onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { useAppStore } from '@/store/app';
import type { RustupSnapshotResponse } from '@/api/types';
import { useRustupCacheOptions } from './useRustupCacheOptions';
import { useRustupCacheEntries } from './useRustupCacheEntries';
import { useRustupCacheDiscovery } from './useRustupCacheDiscovery';

export function useRustupCachePage() {
  const { t } = useI18n();
  const appStore = useAppStore();

  const activeTab = ref<string>('entries');
  const entriesAdvancedOpen = ref<string[]>([]);
  const discoveryAdvancedOpen = ref<string[]>([]);
  const downloadingKey = ref<string | null>(null);

  const options = useRustupCacheOptions();
  const entries = useRustupCacheEntries(downloadingKey);
  const discovery = useRustupCacheDiscovery(downloadingKey);

  /** 快照下拉显示版本与 ID。 */
  function snapshotLabel(item: RustupSnapshotResponse): string {
    return `${item.version || '-'} (#${item.id})`;
  }

  /** 切换页签时按需加载清单发现。 */
  function onTabChange(name: string | number): void {
    if (String(name) === 'discovery' && !discovery.isDiscoveryLoaded()) {
      void discovery.loadDiscovery();
    }
  }

  /** 刷新当前页签。 */
  function refreshActive(): void {
    if (activeTab.value === 'discovery') {
      void discovery.loadDiscovery();
    } else {
      void entries.load();
    }
  }

  onMounted(async () => {
    await Promise.all([
      entries.load(),
      options.loadProxyOptions().catch(() => undefined),
      options.loadFilterOptions().catch(() => undefined)
    ]);
  });

  return {
    t,
    appStore,
    activeTab,
    entriesAdvancedOpen,
    discoveryAdvancedOpen,
    downloadingKey,
    snapshotLabel,
    onTabChange,
    refreshActive,
    ...options,
    ...entries,
    ...discovery
  };
}
