import { del, get, post } from './http';
import { saveDownload } from './download';
import type {
  CreateRustupExportTaskRequest,
  CreateRustupSyncRequest,
  JobResponse,
  PageResult,
  PromoteRustupChannelRequest,
  RustupCacheDiscoveryPage,
  RustupCachePage,
  RustupCatalogResponse,
  RustupChannelPointerResponse,
  RustupClientConfigResponse,
  RustupMetadataCheckRequest,
  RustupMetadataCheckResponse,
  RustupReleaseVersionResponse,
  RustupReleaseVersionSyncResponse,
  RustupSnapshotDeleteResponse,
  RustupSnapshotFilesPageView,
  RustupSnapshotOptionsResponse,
  RustupSnapshotResponse,
  RustupSnapshotSupplementPreviewView,
  RustupMatrixResponse,
  PullRustupCacheRequest,
  PullRustupSnapshotMissingRequest,
  RustupSyncTaskControlResponse,
  RustupSyncTaskFileResponse,
  RustupSyncTaskLiveResponse,
  RustupSyncTaskResponse,
  RustupVersionPlatformsResponse,
  TrimRustupCacheRequest,
  TrimRustupCacheResponse
} from './types';

/* -------------------------------------------------------------------------- */
/* 快照                                                                        */
/* -------------------------------------------------------------------------- */

/** 快照查询条件。 */
export interface RustupSnapshotQuery {
  keyword?: string;
  page?: number;
  size?: number;
}

/** 分页查询 Rustup 快照。 */
export function fetchRustupSnapshots(query: RustupSnapshotQuery): Promise<PageResult<RustupSnapshotResponse>> {
  return get<PageResult<RustupSnapshotResponse>>('/rustup/snapshots', { ...query });
}

/** 快照分页单页上限，与后端 normalize_size 的默认上限一致。 */
const SNAPSHOT_PAGE_SIZE = 100;
/** 拉取快照选项的最大页数，防止异常数据导致无限翻页。 */
const SNAPSHOT_MAX_PAGES = 10;

/**
 * 拉取全部快照（按页累加）。
 *
 * 用于导出与导入的版本下拉选项：版本号只能从已同步的快照里挑，避免手填出不存在的版本。
 */
export async function fetchAllRustupSnapshots(): Promise<RustupSnapshotResponse[]> {
  const items: RustupSnapshotResponse[] = [];
  for (let page = 1; page <= SNAPSHOT_MAX_PAGES; page += 1) {
    const result = await fetchRustupSnapshots({ page, size: SNAPSHOT_PAGE_SIZE });
    items.push(...(result.items ?? []));
    if (!result.hasNext) {
      break;
    }
  }
  return items;
}

/** 查询单个快照。 */
export function fetchRustupSnapshot(snapshotId: number): Promise<RustupSnapshotResponse> {
  return get<RustupSnapshotResponse>(`/rustup/snapshots/${snapshotId}`);
}

/** 分页查询快照文件。 */
export function fetchRustupSnapshotFiles(
  snapshotId: number,
  query: {
    keyword?: string;
    selected?: boolean;
    available?: boolean;
    status?: number;
    packageName?: string;
    componentKind?: string;
    hostTriple?: string;
    targetTriple?: string;
    cacheState?: number;
    page?: number;
    size?: number;
  }
): Promise<RustupSnapshotFilesPageView> {
  return get<RustupSnapshotFilesPageView>(`/rustup/snapshots/${snapshotId}/files`, { ...query });
}

/** 预检快照补拉范围差异（只读，不创建任务）。 */
export function previewRustupSnapshotSupplement(
  snapshotId: number,
  payload: CreateRustupSyncRequest
): Promise<RustupSnapshotSupplementPreviewView> {
  return post<RustupSnapshotSupplementPreviewView>(`/rustup/snapshots/${snapshotId}/supplement/preview`, payload);
}

/** 为已完成快照追加同步范围并创建补拉任务。 */
export function supplementRustupSnapshot(
  snapshotId: number,
  payload: CreateRustupSyncRequest
): Promise<RustupSyncTaskResponse> {
  return post<RustupSyncTaskResponse>(`/rustup/snapshots/${snapshotId}/supplement`, payload);
}

/** 补齐当前快照范围内缺失或不一致的缓存文件（不扩大选择范围）。 */
export function pullRustupSnapshotMissing(
  snapshotId: number,
  payload: PullRustupSnapshotMissingRequest
): Promise<RustupSyncTaskResponse> {
  return post<RustupSyncTaskResponse>(`/rustup/snapshots/${snapshotId}/pull-missing`, payload);
}

/** 查询快照的 host/target/component 矩阵。 */
export function fetchRustupSnapshotMatrix(
  snapshotId: number,
  query: { keyword?: string; page?: number; size?: number }
): Promise<RustupMatrixResponse> {
  return get<RustupMatrixResponse>(`/rustup/snapshots/${snapshotId}/matrix`, { ...query });
}

/** 查询快照筛选项。 */
export function fetchRustupSnapshotOptions(snapshotId: number): Promise<RustupSnapshotOptionsResponse> {
  return get<RustupSnapshotOptionsResponse>(`/rustup/snapshots/${snapshotId}/options`);
}

/** 删除快照。 */
export function deleteRustupSnapshot(snapshotId: number, force = false): Promise<RustupSnapshotDeleteResponse> {
  return del<RustupSnapshotDeleteResponse>(`/rustup/snapshots/${snapshotId}`, { force });
}

/* -------------------------------------------------------------------------- */
/* 同步任务                                                                    */
/* -------------------------------------------------------------------------- */

/** 同步任务查询条件。 */
export interface RustupSyncTaskQuery {
  status?: number;
  page?: number;
  size?: number;
}

/** 创建 Rustup 同步任务。 */
export function createRustupSyncTask(payload: CreateRustupSyncRequest): Promise<RustupSyncTaskResponse> {
  return post<RustupSyncTaskResponse>('/rustup/sync-tasks', payload);
}

/** 对已结束的 Rustup 同步任务追加范围并创建补拉任务。 */
export function supplementRustupSyncTask(taskId: number, payload: CreateRustupSyncRequest): Promise<RustupSyncTaskResponse> {
  return post<RustupSyncTaskResponse>(`/rustup/sync-tasks/${taskId}/supplement`, payload);
}

/** 分页查询同步任务。 */
export function fetchRustupSyncTasks(query: RustupSyncTaskQuery): Promise<PageResult<RustupSyncTaskResponse>> {
  return get<PageResult<RustupSyncTaskResponse>>('/rustup/sync-tasks', { ...query });
}

/** 查询单个同步任务。 */
export function fetchRustupSyncTask(taskId: number): Promise<RustupSyncTaskResponse> {
  return get<RustupSyncTaskResponse>(`/rustup/sync-tasks/${taskId}`);
}

/** 分页查询同步任务文件。 */
export function fetchRustupSyncTaskFiles(
  taskId: number,
  query: { page?: number; size?: number }
): Promise<PageResult<RustupSyncTaskFileResponse>> {
  return get<PageResult<RustupSyncTaskFileResponse>>(`/rustup/sync-tasks/${taskId}/files`, { ...query });
}

/** 查询同步任务实时视图。 */
export function fetchRustupSyncTaskLive(
  taskId: number,
  query: { filePage?: number; fileSize?: number; fileStatus?: number }
): Promise<RustupSyncTaskLiveResponse> {
  return get<RustupSyncTaskLiveResponse>(`/rustup/sync-tasks/${taskId}/live`, { ...query });
}

/** 同步任务控制动作。 */
export type RustupSyncTaskAction = 'pause' | 'resume' | 'stop' | 'cancel' | 'retry-failed';

/** 执行同步任务控制动作。 */
export function controlRustupSyncTask(taskId: number, action: RustupSyncTaskAction): Promise<RustupSyncTaskControlResponse> {
  return post<RustupSyncTaskControlResponse>(`/rustup/sync-tasks/${taskId}/${action}`);
}

/** 删除同步任务。 */
export function deleteRustupSyncTask(taskId: number, force = false): Promise<void> {
  return del<void>(`/rustup/sync-tasks/${taskId}`, { force });
}

/**
 * 拉取前预检元数据。
 *
 * 服务端按当前代理顺序逐个拉取 manifest 与 .sha256 并解析，单个代理失败不影响其余探测。
 */
export function checkRustupMetadata(payload: RustupMetadataCheckRequest): Promise<RustupMetadataCheckResponse> {
  return post<RustupMetadataCheckResponse>('/rustup/metadata-check', payload);
}

/* -------------------------------------------------------------------------- */
/* 代理缓存                                                                    */
/* -------------------------------------------------------------------------- */

/** 缓存列表查询条件。 */
export interface RustupCacheQuery {
  snapshotId?: number;
  keyword?: string;
  namespace?: number;
  proxyRepositoryId?: number;
  source?: number;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  page?: number;
  size?: number;
}

/** 缓存清单发现查询条件。 */
export interface RustupCacheDiscoveryQuery {
  snapshotId?: number;
  keyword?: string;
  version?: string;
  platform?: string;
  component?: string;
  fileType?: number;
  cached?: boolean;
  page?: number;
  size?: number;
}

/** 分页查询已拉取的 rustup 缓存（合并代理缓存、快照包文件与本地 manifest）。 */
export function fetchRustupCache(query: RustupCacheQuery): Promise<RustupCachePage> {
  return get<RustupCachePage>('/rustup/cache', { ...query });
}

/** 分页查询本地已缓存 manifest 声明的文件及缓存状态。 */
export function fetchRustupCacheDiscovery(query: RustupCacheDiscoveryQuery): Promise<RustupCacheDiscoveryPage> {
  return get<RustupCacheDiscoveryPage>('/rustup/cache/discovery', { ...query });
}

/** 按快照在服务端创建补齐缺失缓存的任务。 */
export function pullRustupCache(payload: PullRustupCacheRequest): Promise<RustupSyncTaskResponse> {
  return post<RustupSyncTaskResponse>('/rustup/cache/pull', payload);
}

/** 下载缓存条目或按原始协议路径拉取发现条目。服务端返回 /api/... 绝对路径，saveDownload 会再拼接 VITE_APP_BASE_API，这里先去掉 /api 前缀避免重复。 */
export function downloadRustupCacheFile(downloadUrl: string, fileName: string): Promise<void> {
  const url = downloadUrl.startsWith('/api/') ? downloadUrl.slice(4) : downloadUrl;
  return saveDownload({ url, fallbackName: fileName || 'rustup-cache-file' });
}

/** 裁剪已拉取的 rustup 缓存（仅 proxy_cache_entry，source = 1）；dryRun 为 true 时只统计命中条目。 */
export function trimRustupCache(payload: TrimRustupCacheRequest): Promise<TrimRustupCacheResponse> {
  return post<TrimRustupCacheResponse>('/rustup/cache/trim', payload);
}

/* -------------------------------------------------------------------------- */
/* 通道指针                                                                    */
/* -------------------------------------------------------------------------- */

/** 分页查询通道指针（`GET /api/rustup/channels` 固定返回分页结构）。 */
export function fetchRustupChannelsPaged(page = 1, size = 20): Promise<PageResult<RustupChannelPointerResponse>> {
  return get<PageResult<RustupChannelPointerResponse>>('/rustup/channels', { page, size });
}

/** 把快照提升为通道指针。 */
export function promoteRustupChannel(snapshotId: number, payload: PromoteRustupChannelRequest): Promise<RustupChannelPointerResponse> {
  return post<RustupChannelPointerResponse>(`/rustup/channels/${snapshotId}/promote`, payload);
}

/* -------------------------------------------------------------------------- */
/* 版本目录                                                                    */
/* -------------------------------------------------------------------------- */

/** 分页查询 Rustup 版本目录。 */
export function fetchRustupReleases(page = 1, size = 50): Promise<PageResult<RustupReleaseVersionResponse>> {
  return get<PageResult<RustupReleaseVersionResponse>>('/rustup/releases', { page, size });
}

/** 滚动通道取值，与后端 `ROLLING_CHANNELS` 一致。 */
export const RUSTUP_CHANNELS = ['stable', 'beta', 'nightly'] as const;

/** 版本目录分页单页上限，与后端 CATALOG_MAX_SIZE 一致。 */
const RELEASE_PAGE_SIZE = 100;
/** 拉取版本目录的最大页数，防止异常数据导致无限翻页。 */
const RELEASE_MAX_PAGES = 10;

/**
 * 拉取版本目录中的全部可同步版本（按页累加）。
 *
 * 服务端只返回 `available = true` 的记录，因此这里不再二次过滤。
 */
export async function fetchAllRustupReleaseVersions(): Promise<RustupReleaseVersionResponse[]> {
  const items: RustupReleaseVersionResponse[] = [];
  for (let page = 1; page <= RELEASE_MAX_PAGES; page += 1) {
    const result = await fetchRustupReleases(page, RELEASE_PAGE_SIZE);
    items.push(...(result.items ?? []));
    if (!result.hasNext) {
      break;
    }
  }
  return items;
}

/** 同步任务可选版本。 */
export interface RustupSyncVersionOption {
  /** 版本号，直接作为同步任务的 `version` 提交。 */
  version: string;
  /** 右侧补充说明：通道与发布日期。 */
  hint: string;
}

/** 拉取同步任务的版本候选，数据来自版本目录。 */
export async function fetchRustupSyncVersionOptions(): Promise<RustupSyncVersionOption[]> {
  const items = await fetchAllRustupReleaseVersions();
  const seen = new Set<string>();
  const options: RustupSyncVersionOption[] = [];
  items.forEach((item) => {
    if (!item.version || seen.has(item.version)) {
      return;
    }
    seen.add(item.version);
    options.push({
      version: item.version,
      hint: [item.channel, item.releaseDate].filter(Boolean).join(' · ')
    });
  });
  return options;
}

/* -------------------------------------------------------------------------- */
/* 候选值目录                                                                  */
/* -------------------------------------------------------------------------- */

/** 候选值目录缓存，避免多个页面重复请求。 */
let catalogPromise: Promise<RustupCatalogResponse> | null = null;

/**
 * 拉取 rustup 候选值目录：host / target / component / package 去重取值，
 * 以及平台组、组件组预设、滚动通道与压缩格式白名单。
 *
 * 结果在模块内缓存；传入 `force` 可强制刷新（如新增快照后需要新平台）。
 */
export function fetchRustupCatalog(force = false): Promise<RustupCatalogResponse> {
  if (force || !catalogPromise) {
    catalogPromise = get<RustupCatalogResponse>('/rustup/catalog').catch((error) => {
      catalogPromise = null;
      throw error;
    });
  }
  return catalogPromise;
}

/**
 * 查询指定版本（或滚动通道）的平台目录。
 *
 * 平台候选按目标版本解析：优先已有快照，其次本地 manifest 缓存，最后按代理拉取上游 manifest。
 */
export function fetchRustupVersionPlatforms(version: string): Promise<RustupVersionPlatformsResponse> {
  return get<RustupVersionPlatformsResponse>(`/rustup/versions/${encodeURIComponent(version)}/platforms`);
}

/**
 * 拉取 rustup 客户端接入配置：RUSTUP_DIST_SERVER 与 RUSTUP_UPDATE_ROOT。
 *
 * 地址由服务端按当前请求推断（配置优先，其次请求头），页面直接展示给用户复制。
 */
export function fetchRustupClientConfig(): Promise<RustupClientConfigResponse> {
  return get<RustupClientConfigResponse>('/rustup/catalog/client-config');
}

/** 从上游同步版本目录。 */
export function syncRustupReleases(): Promise<RustupReleaseVersionSyncResponse> {
  return post<RustupReleaseVersionSyncResponse>('/rustup/releases/sync');
}

/** 从内置目录同步版本目录。 */
export function syncBundledRustupReleases(): Promise<RustupReleaseVersionSyncResponse> {
  return post<RustupReleaseVersionSyncResponse>('/rustup/releases/sync-bundled');
}

/* -------------------------------------------------------------------------- */
/* 导出任务                                                                    */
/* -------------------------------------------------------------------------- */

/** 创建 Rustup 导出任务。 */
export function createRustupExportTask(payload: CreateRustupExportTaskRequest): Promise<JobResponse> {
  return post<JobResponse>('/rustup/export-tasks', payload);
}

/** 查询 Rustup 导出任务。 */
export function fetchRustupExportTask(jobId: number): Promise<JobResponse> {
  return get<JobResponse>(`/rustup/export-tasks/${jobId}`);
}

/** 下载 Rustup 导出任务产物。 */
export function downloadRustupExportTask(jobId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/rustup/export-tasks/${jobId}/download`, fallbackName: fileName });
}

/** 下载 Rustup 导出任务中的单个制品。 */
export function downloadRustupExportArtifact(jobId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/rustup/export-tasks/${jobId}/artifacts/${fileName}/download`, fallbackName: fileName });
}
