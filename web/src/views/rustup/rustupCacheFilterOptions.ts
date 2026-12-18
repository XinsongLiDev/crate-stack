import type { RustupCatalogResponse } from '@/api/types';
import type { RustupSyncVersionOption } from '@/api/rustup';

/** 缓存页版本下拉的候选项。 */
export interface CacheVersionOption {
  version: string;
  hint: string;
}

/** 合并版本目录与快照版本，去重后按版本号从新到旧排序。 */
export function mergeCacheVersionOptions(
  releaseOptions: RustupSyncVersionOption[],
  snapshotVersions: string[]
): CacheVersionOption[] {
  const merged = new Map<string, CacheVersionOption>();
  releaseOptions.forEach((item) => {
    const version = item.version.trim();
    if (!version || merged.has(version)) {
      return;
    }
    merged.set(version, { version, hint: item.hint || '' });
  });
  snapshotVersions.forEach((value) => {
    const version = value.trim();
    if (!version || merged.has(version)) {
      return;
    }
    merged.set(version, { version, hint: '' });
  });
  return [...merged.values()].sort((left, right) =>
    right.version.localeCompare(left.version, undefined, { numeric: true, sensitivity: 'base' })
  );
}

/** 汇总 host、target 与平台明细中的全部 triple。 */
export function collectPlatformOptions(catalog: RustupCatalogResponse | null): string[] {
  if (!catalog) {
    return [];
  }
  const values = new Set<string>();
  catalog.hosts.forEach((item) => values.add(item));
  catalog.targets.forEach((item) => values.add(item));
  catalog.platforms.forEach((item) => values.add(item.triple));
  return [...values].filter((item) => item.trim().length > 0).sort();
}

/** 汇总已同步包名、矩阵组件名与组件组中的全部候选项。 */
export function collectComponentOptions(catalog: RustupCatalogResponse | null): string[] {
  if (!catalog) {
    return [];
  }
  const values = new Set<string>();
  catalog.packages.forEach((item) => values.add(item));
  catalog.components.forEach((item) => values.add(item));
  catalog.componentGroups.forEach((group) => {
    group.values.forEach((item) => values.add(item));
  });
  return [...values].filter((item) => item.trim().length > 0).sort();
}
