/**
 * rustup 缓存页的纯函数部分：查询参数组装、候选合并快照、行键与可裁剪判定。
 */
import type { RustupCacheDiscoveryQuery, RustupCacheQuery, RustupSyncVersionOption } from '@/api/rustup';
import type {
  RustupCacheDiscoveryEntry,
  RustupCacheEntry,
  RustupCatalogResponse,
  RustupSnapshotResponse
} from '@/api/types';
import {
  collectComponentOptions,
  collectPlatformOptions,
  mergeCacheVersionOptions,
  type CacheVersionOption
} from './rustupCacheFilterOptions';

/** 缓存列表筛选条件（与页面 reactive query 形状一致）。 */
export interface CacheListFilter {
  keyword?: string;
  source?: number;
  namespace?: number;
  proxyRepositoryId?: number;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  snapshotId?: number;
}

/** 清单发现筛选条件（与页面 reactive discoveryQuery 形状一致）。 */
export interface CacheDiscoveryFilter {
  keyword?: string;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  cached?: boolean;
  snapshotId?: number;
}

/** 组装缓存列表查询参数：空字符串关键字/文本字段转为 undefined。 */
export function buildCacheListQuery(
  query: CacheListFilter,
  page: number,
  size: number
): RustupCacheQuery {
  return {
    keyword: query.keyword || undefined,
    snapshotId: query.snapshotId,
    source: query.source,
    namespace: query.namespace,
    proxyRepositoryId: query.proxyRepositoryId,
    version: query.version || undefined,
    platform: query.platform || undefined,
    component: query.component || undefined,
    fileType: query.fileType,
    page,
    size
  };
}

/** 组装清单发现查询参数：空字符串关键字/文本字段转为 undefined，保留 false 的 cached。 */
export function buildCacheDiscoveryQuery(
  query: CacheDiscoveryFilter,
  page: number,
  size: number
): RustupCacheDiscoveryQuery {
  return {
    keyword: query.keyword || undefined,
    snapshotId: query.snapshotId,
    version: query.version || undefined,
    platform: query.platform || undefined,
    component: query.component || undefined,
    fileType: query.fileType,
    cached: query.cached,
    page,
    size
  };
}

/** 从快照列表提取非空版本号。 */
export function collectSnapshotVersions(snapshots: RustupSnapshotResponse[]): string[] {
  return snapshots
    .map((item) => item.version)
    .filter((value): value is string => typeof value === 'string' && value.trim().length > 0);
}

/** 三个候选请求全部落定后的筛选候选快照。 */
export interface CacheFilterOptionsSnapshot {
  versionOptions: CacheVersionOption[];
  /** 仅快照请求成功时非 null，失败时保留页面已有快照候选。 */
  snapshotOptions: RustupSnapshotResponse[] | null;
  platformOptions: string[];
  componentOptions: string[];
  /** 是否至少有一个候选来源成功，用于决定后续是否还会重试。 */
  loaded: boolean;
}

/** 把目录、快照与版本目录的 settled 结果合并成筛选候选快照。 */
export function buildCacheFilterOptionsSnapshot(
  catalogResult: PromiseSettledResult<RustupCatalogResponse>,
  snapshotResult: PromiseSettledResult<RustupSnapshotResponse[]>,
  versionResult: PromiseSettledResult<RustupSyncVersionOption[]>
): CacheFilterOptionsSnapshot {
  const releaseOptions = versionResult.status === 'fulfilled' ? versionResult.value : [];
  const snapshotVersions =
    snapshotResult.status === 'fulfilled' ? collectSnapshotVersions(snapshotResult.value) : [];
  const catalog = catalogResult.status === 'fulfilled' ? catalogResult.value : null;
  return {
    versionOptions: mergeCacheVersionOptions(releaseOptions, snapshotVersions),
    snapshotOptions: snapshotResult.status === 'fulfilled' ? snapshotResult.value : null,
    platformOptions: collectPlatformOptions(catalog),
    componentOptions: collectComponentOptions(catalog),
    loaded: [catalogResult, snapshotResult, versionResult].some((result) => result.status === 'fulfilled')
  };
}

/** 仅代理缓存条目（source = 1）参与裁剪。 */
export function isTrimmableCacheEntry(row: Pick<RustupCacheEntry, 'source'>): boolean {
  return row.source === 1;
}

/** 表格勾选结果只保留可裁剪条目 ID。 */
export function trimmableEntryIds(
  items: Pick<RustupCacheEntry, 'id' | 'source'>[]
): number[] {
  return items.filter(isTrimmableCacheEntry).map((item) => item.id);
}

/** 缓存条目下载按钮的加载键。 */
export function cacheEntryKey(row: Pick<RustupCacheEntry, 'source' | 'id'>): string {
  return `${row.source}:${row.id}`;
}

/** 发现条目下载按钮的加载键。 */
export function discoveryEntryKey(
  row: Pick<RustupCacheDiscoveryEntry, 'manifestStoragePath' | 'storagePath'>
): string {
  return `${row.manifestStoragePath}:${row.storagePath}`;
}

/** 缓存条目下载的兜底文件名：优先 fileName，其次 cacheKey 末段。 */
export function cacheDownloadFallbackName(
  row: Pick<RustupCacheEntry, 'fileName' | 'cacheKey'>
): string {
  return row.fileName || row.cacheKey.split('/').pop() || 'rustup-cache-file';
}

/** 当前筛选来源不是代理缓存时，按筛选条件裁剪没有意义。 */
export function isTrimFilterDisabled(source: number | undefined): boolean {
  return source !== undefined && source !== 1;
}
