/**
 * 后端契约类型：rustup 域：快照、矩阵、通道、同步与离线包。
 */

import type { PageResult } from './common';

/** Rustup 快照。 */
export interface RustupSnapshotResponse {
  id: number;
  requestedVersion: string | null;
  version: string;
  channel: string | null;
  releaseDate: string | null;
  syncMode: number | null;
  status: number;
  releaseStatus: number | null;
  promotedChannel: string | null;
  totalFiles: number | null;
  downloadedFiles: number | null;
  failedFiles: number | null;
  totalBytes: number | null;
  downloadedBytes: number | null;
  manifestPath: string | null;
  errorMessage: string | null;
  createdAt: string;
  updatedAt: string;
}

/** Rustup 包文件。 */
export interface RustupPackageFileResponse {
  id: number;
  snapshotId: number;
  packageName: string | null;
  componentKind: string | null;
  hostTriple: string | null;
  targetTriple: string | null;
  fileName: string | null;
  upstreamUrl: string | null;
  storagePath: string | null;
  sha256: string | null;
  sizeBytes: number | null;
  available: boolean | null;
  /** 是否属于快照当前选择范围。 */
  selected: boolean;
  status: number | null;
  retryCount: number | null;
  errorMessage: string | null;
  /** 缓存状态：0 未知、1 已缓存且校验通过、2 缺失、3 大小/摘要不一致、4 下载失败。 */
  cacheState: number;
  /** 缓存来源：0 无、1 dist-cache、2 proxy-cache、3 仅元数据。 */
  cacheSource: number;
  /** 磁盘缓存文件实际字节数。 */
  storageSizeBytes: number;
  /** 对应 proxy_cache_entry ID。 */
  cacheEntryId: number | null;
  /** 缓存检查时间。 */
  cacheCheckedAt: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 快照文件缓存汇总。 */
export interface RustupSnapshotFilesSummaryView {
  totalFiles: number;
  selectedFiles: number;
  cachedFiles: number;
  missingFiles: number;
  mismatchedFiles: number;
  failedFiles: number;
  selectedBytes: number;
  cachedBytes: number;
}

/** 快照文件分页响应（含缓存汇总）。 */
export interface RustupSnapshotFilesPageView {
  page: PageResult<RustupPackageFileResponse>;
  summary: RustupSnapshotFilesSummaryView;
}

/** 快照补拉预检中的新增文件摘要。 */
export interface RustupSnapshotSupplementFileView {
  id: number;
  packageName: string;
  componentKind: string;
  hostTriple: string | null;
  targetTriple: string | null;
  fileName: string;
  sizeBytes: number;
  cacheState: number;
}

/** 快照补拉预检结果。 */
export interface RustupSnapshotSupplementPreviewView {
  mergedMode: number;
  mergedHosts: string[];
  mergedTargets: string[];
  mergedComponents: string[];
  includeRustup: boolean;
  existingFileCount: number;
  newFileCount: number;
  alreadyCachedCount: number;
  skippedCount: number;
  estimatedDownloadBytes: number;
  newFiles: RustupSnapshotSupplementFileView[];
  warnings: string[];
}

/** 按快照补齐缺失缓存请求。 */
export interface PullRustupSnapshotMissingRequest {
  fileIds?: number[];
  packageName?: string;
  componentKind?: string;
  hostTriple?: string;
  targetTriple?: string;
  proxySelectionMode?: number;
  proxyRepositoryIds?: number[];
  includeRustup?: boolean;
}

/** 服务端按快照拉取缓存请求。 */
export interface PullRustupCacheRequest extends Omit<PullRustupSnapshotMissingRequest, 'fileIds'> {
  snapshotId: number;
  fileIds?: number[];
}

/** Rustup 矩阵条目。 */
export interface RustupMatrixEntryResponse {
  hostTriple: string;
  targetTriple: string;
  componentName: string;
  componentKind: string;
  available: boolean;
}

/** Rustup 矩阵分页结果。 */
export interface RustupMatrixResponse {
  snapshotId: number;
  version: string;
  hosts: string[];
  targets: string[];
  components: string[];
  page: number;
  size: number;
  total: number;
  hasNext: boolean;
  entries: RustupMatrixEntryResponse[];
}

/** Rustup 快照筛选项。 */
export interface RustupSnapshotOptionsResponse {
  snapshotId: number;
  version: string;
  hosts: string[];
  targets: string[];
  components: string[];
  packages: string[];
}

/** rustup 分组（平台组 / 组件组）。 */
export interface RustupGroupResponse {
  name: string;
  label: string;
  values: string[];
}

/** rustup 目标平台的三维拆解（架构 / 系统 / ABI）。 */
export interface RustupPlatformResponse {
  triple: string;
  arch: string;
  system: string;
  systemLabel: string;
  environment: string;
  environmentLabel: string;
  /** 该平台是否有官方 rustup-init，决定能否用于预缓存 rustup 自更新引导文件。 */
  rustupInit: boolean;
  /** 版本目录接口合并后的角色：可作为主机平台（同时计入 target）。 */
  hostAvailable?: boolean;
  /** 版本目录接口合并后的角色：可作为目标平台。 */
  targetAvailable?: boolean;
  /** 该平台在目标版本下可用的组件。 */
  components?: string[];
}

/** 某个目标版本下的单个平台条目。 */
export interface RustupVersionPlatformEntry {
  triple: string;
  available: boolean;
  components: string[];
}

/** 目标版本的平台目录响应（按快照 / 本地 manifest 缓存 / 上游 manifest 解析）。 */
export interface RustupVersionPlatformsResponse {
  version: string;
  resolvedVersion: string;
  source: string;
  hostPlatforms: RustupVersionPlatformEntry[];
  targetPlatforms: RustupVersionPlatformEntry[];
  warnings: string[];
}

/** rustup 候选值目录。 */
export interface RustupCatalogResponse {
  hosts: string[];
  /** 与 targets 一一对应的三维拆解明细。 */
  platforms: RustupPlatformResponse[];
  /**
   * platforms 的来源：matrix 取自已同步的目标矩阵，
   * builtin 表示矩阵为空时回落到内置平台白名单。
   */
  platformsSource: string;
  targets: string[];
  components: string[];
  packages: string[];
  platformGroups: RustupGroupResponse[];
  componentGroups: RustupGroupResponse[];
  channels: string[];
  archiveFormats: string[];
}

/** rustup 客户端接入配置。 */
export interface RustupClientConfigResponse {
  /** 客户端导出给 RUSTUP_DIST_SERVER 的地址，工具链清单与包都走它。 */
  distServer: string;
  /** 客户端导出给 RUSTUP_UPDATE_ROOT 的地址，rustup-init 引导走它。 */
  updateRoot: string;
  /** 服务端写回 channel manifest 的下载前缀，正常情况下与 distServer 相同。 */
  manifestDistServer: string;
  /** 地址是否来自显式配置；false 表示由请求头推断，重启换端口后可能变化。 */
  configured: boolean;
}

/** 快照删除结果。 */
export interface RustupSnapshotDeleteResponse {
  snapshotId: number;
  version: string;
  deletedFiles: number;
  deletedBytes: number;
  deletedTasks: number;
  deletedTaskFiles: number;
}

/** Rustup 同步任务。 */
export interface RustupSyncTaskResponse {
  id: number;
  jobId: number | null;
  snapshotId: number | null;
  requestedVersion: string | null;
  resolvedVersion: string | null;
  syncMode: number | null;
  includeRustup: boolean | null;
  status: number;
  phase: number | null;
  proxySelectionMode: number | null;
  totalFiles: number | null;
  finishedFiles: number | null;
  failedFiles: number | null;
  skippedFiles: number | null;
  totalBytes: number | null;
  downloadedBytes: number | null;
  pauseRequested: boolean | null;
  stopRequested: boolean | null;
  errorMessage: string | null;
  /** 服务端下发的当前可用动作 code 列表。 */
  availableActions: number[];
  createdAt: string;
  updatedAt: string;
}

/** Rustup 同步任务文件。 */
export interface RustupSyncTaskFileResponse {
  id: number;
  taskId: number;
  snapshotId: number;
  rustupPackageFileId: number;
  status: number;
  upstreamUrl: string;
  cachePath: string;
  tempPath: string | null;
  expectedSha256: string | null;
  expectedSizeBytes: number;
  downloadedBytes: number;
  retryCount: number;
  lastProxyRepositoryId: number | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 同步任务文件计数。 */
export interface RustupSyncTaskFileCountsResponse {
  total: number;
  pending: number;
  queued: number;
  running: number;
  paused: number;
  downloaded: number;
  failed: number;
  skipped: number;
}

/** 同步任务实时视图。 */
export interface RustupSyncTaskLiveResponse {
  task: RustupSyncTaskResponse;
  hostTriples: string[];
  targetTriples: string[];
  components: string[];
  proxyRepositoryIds: number[];
  availableActions: number[];
  fileCounts: RustupSyncTaskFileCountsResponse;
  files: PageResult<RustupSyncTaskFileResponse>;
  progressPercent: number;
  serverTime: string;
}

/** 同步任务控制结果。 */
export interface RustupSyncTaskControlResponse {
  task: RustupSyncTaskResponse;
  message: string;
}

/** 通道指针。 */
export interface RustupChannelPointerResponse {
  id: number;
  channel: string;
  version: string;
  snapshotId: number | null;
  status: number;
  scopeKind: number;
  scopeFileCount: number;
  manifestPath: string | null;
  description: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 版本目录。 */
export interface RustupReleaseVersionResponse {
  id: number;
  version: string;
  channel: string | null;
  releaseDate: string | null;
  announcementUrl: string | null;
  manifestPath: string | null;
  available: boolean | null;
  source: string | null;
}

/** 版本目录同步结果。 */
export interface RustupReleaseVersionSyncResponse {
  imported: number;
  updated: number;
  total: number;
  source: string;
  sourceKind: number;
  fallbackUsed: boolean;
  message: string;
}

/** Rustup 快照导入结果。 */
export interface RustupSnapshotImportResponse {
  snapshotId: number;
  version: string;
  importedFiles: number;
  skippedFiles: number;
  reusedFiles: number;
  metadataOnlyFiles: number;
  updatedMetadata: number;
  duplicateFiles: number;
  /** 本次导入后实际提升成功的 channel。 */
  promotedChannels: string[];
}

/** 多卷清单中的单卷元数据。 */
export interface RustupVolumeMetadata {
  volumeIndex: number;
  fileName: string;
  sizeBytes: number;
  sha256: string;
}

/** 多卷清单（服务端建会话时要求原样回传）。 */
export interface RustupMultiVolumeManifest {
  format: string;
  version: number;
  totalVolumes: number;
  maxVolumeSizeBytes: number;
  volumes: RustupVolumeMetadata[];
}

/** 多卷上传会话。 */
export interface RustupMultiVolumeUploadSessionResponse {
  uploadId: string;
  uploadedVolumes: number[];
  /** 会话绑定的完整清单，断点续传时用于恢复卷序号映射。 */
  manifest: RustupMultiVolumeManifest;
}

/** 单卷分片上传进度，用于断点续传。 */
export interface RustupVolumeChunkProgressResponse {
  uploadedChunks: number[];
  uploadedBytes: number;
  totalChunks: number;
  totalBytes: number;
  chunkSize: number;
}

/** 多卷分卷元数据。 */
export interface RustupRepositoryV2VolumeMetadata {
  volumeIndex: number;
  fileName: string;
  sizeBytes: number;
  sha256: string;
}

/** 多卷导出结果。 */
export interface RustupRepositoryMultiVolumeExportResponse {
  manifestRelativePath: string;
  manifestFileName: string;
  manifestSizeBytes: number;
  manifestSha256: string;
  volumes: RustupRepositoryV2VolumeMetadata[];
  volumeRelativePaths: string[];
  volumeFileNames: string[];
  totalVolumes: number;
  totalSizeBytes: number;
  snapshotCount: number;
  versions: string[];
  downloadedOnly: boolean;
  maxVolumeSizeBytes: number;
}

/** 版本链选择。 */
export interface RustupVersionChainSelection {
  version: string;
  scope?: number;
  hostTriples?: string[];
  targetTriples?: string[];
  components?: string[];
}

/** Rustup 仓库导出选择。 */
export interface RustupRepositoryExportSelection {
  mode: number;
  versions?: string[];
  versionSelections?: RustupVersionChainSelection[];
  downloadedOnly?: boolean;
  includeReleaseCatalog?: boolean;
  includeChannelPointers?: boolean;
  /** 导出压缩格式，取值 xz、gz、zst；缺省仅 xz。 */
  archiveFormats?: string[];
}

/** Rustup 仓库导入选择。 */
export interface RustupRepositoryImportSelection {
  versionSelections?: RustupVersionChainSelection[];
  /** 导入完成后自动提升到的 channel，缺省不提升。 */
  promoteChannels?: string[];
}

/** Rustup 导出预检结果。 */
export interface RustupExportPrecheck {
  snapshotCount: number;
  versions: string[];
  packageFiles: number;
  blobFiles: number;
  metadataOnlyFiles: number;
  blobBytes: number;
  estimatedBytes: number;
  maxVolumeSizeBytes?: number;
  estimatedVolumes?: number;
  selectedVersions: string[];
  versionSelections: RustupVersionChainSelection[];
}

/** Rustup 导出任务请求。 */
export interface CreateRustupExportTaskRequest {
  mode?: number;
  versions?: string[];
  versionSelections?: RustupVersionChainSelection[];
  downloadedOnly?: boolean;
  includeReleaseCatalog?: boolean;
  includeChannelPointers?: boolean;
  maxVolumeSizeBytes?: number;
}

/** rustup 元数据预检请求。 */
export interface RustupMetadataCheckRequest {
  channel?: string;
  version?: string;
  proxySelectionMode?: number;
  proxyRepositoryIds?: number[];
}

/** 单个代理的元数据预检结果。 */
export interface RustupMetadataCheckItem {
  proxyRepositoryId: number | null;
  proxyCode: string | null;
  upstreamRoot: string | null;
  manifestUrl: string | null;
  success: boolean;
  statusCode: number | null;
  elapsedMillis: number;
  version: string | null;
  releaseDate: string | null;
  fileCount: number;
  matrixEntryCount: number;
  message: string | null;
}

/** rustup 元数据预检结果。 */
export interface RustupMetadataCheckResponse {
  requestedVersion: string;
  manifestPath: string;
  proxySelectionMode: number;
  anySuccess: boolean;
  items: RustupMetadataCheckItem[];
  serverTime: string;
}

/** rustup 缓存条目来源：1 proxy_cache / 2 snapshot_file / 3 local_manifest。 */
export interface RustupCacheEntry {
  id: number;
  source: number;
  sourceLabel: string;
  namespace: number;
  namespaceLabel: string;
  cacheKey: string;
  storagePath: string;
  sizeBytes: number;
  sha256: string;
  contentType: string | null;
  state: number;
  stateLabel: string | null;
  sourceProxyRepositoryId: number | null;
  sourceProxyCode: string | null;
  sourceUpstreamRoot: string | null;
  packageName: string | null;
  packageVersion: string | null;
  componentKind: string | null;
  hostTriple: string | null;
  targetTriple: string | null;
  fileName: string | null;
  fileType: number;
  fileTypeLabel: string | null;
  downloadUrl: string;
  pullUrl: string | null;
  lastAccessAt: string;
  expiresAt: string;
  fetchedAt: string;
}

/** rustup 缓存清单发现条目：来自本地已缓存 manifest 声明的文件。 */
export interface RustupCacheDiscoveryEntry {
  manifestStoragePath: string;
  manifestVersion: string;
  releaseDate: string | null;
  packageName: string;
  componentKind: string;
  hostTriple: string | null;
  targetTriple: string | null;
  fileName: string;
  upstreamUrl: string;
  sha256: string | null;
  sizeBytes: number;
  available: boolean;
  fileType: number;
  fileTypeLabel: string | null;
  cached: boolean;
  cachedSizeBytes: number | null;
  storagePath: string;
  cacheSource: number | null;
  cacheEntryId: number | null;
  downloadUrl: string;
  pullUrl: string;
}

/** rustup 缓存清单发现汇总。 */
export interface RustupCacheDiscoverySummary {
  totalEntries: number;
  cachedEntries: number;
  cachedBytes: number;
}

/** rustup 缓存清单发现分页结果。 */
export interface RustupCacheDiscoveryPage {
  page: PageResult<RustupCacheDiscoveryEntry>;
  summary: RustupCacheDiscoverySummary;
}

/** rustup 缓存汇总。 */
export interface RustupCacheSummary {
  totalEntries: number;
  totalBytes: number;
}

/** rustup 缓存分页结果。 */
export interface RustupCachePage {
  page: PageResult<RustupCacheEntry>;
  summary: RustupCacheSummary;
}

/** rustup 缓存裁剪请求。 */
export interface TrimRustupCacheRequest {
  entryIds?: number[];
  proxyRepositoryId?: number;
  namespace?: number;
  before?: string;
  dryRun?: boolean;
}

/** rustup 缓存裁剪结果。 */
export interface TrimRustupCacheResponse {
  matchedEntries: number;
  deletedEntries: number;
  retainedEntries: number;
  bytesFreed: number;
  dryRun: boolean;
}

/** Rustup 同步任务请求。 */
export interface CreateRustupSyncRequest {
  channel?: string;
  /** 兼容旧请求的单个目标平台；新代码使用 targetTriples。 */
  target?: string;
  version?: string;
  mode?: number;
  includeRustup?: boolean;
  hostTriples?: string[];
  targetTriples?: string[];
  components?: string[];
  proxySelectionMode?: number;
  proxyRepositoryIds?: number[];
}

/** 通道指针提升请求。 */
export interface PromoteRustupChannelRequest {
  channel: string;
  description?: string;
  /** 0 完整快照，1 仅同步任务选中的范围。 */
  scopeKind?: number;
}

/** Rustup 导出任务产物（kind 1 单 tar，2 多卷 manifest，3 分卷 tar）。 */
export interface RustupExportArtifact {
  kind: number;
  relativePath: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
}

/** Rustup 导出任务结果，序列化在 JobResponse.resultJson 中。 */
export interface RustupExportTaskResult {
  relativePath: string;
  fileName: string;
  sizeBytes: number;
  /** 顶层产物 SHA-256，单卷模式为 tar 摘要，多卷模式为清单摘要。 */
  sha256: string | null;
  snapshotCount: number;
  versions: string[];
  downloadedOnly: boolean;
  mode: number;
  includeReleaseCatalog: boolean;
  includeChannelPointers: boolean;
  maxVolumeSizeBytes: number | null;
  artifacts: RustupExportArtifact[];
}
