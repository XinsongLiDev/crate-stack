/**
 * 后端契约类型定义。
 *
 * 所有枚举字段一律使用服务端稳定 int code，禁止使用枚举名称。
 */

/** 统一响应包装。 */
export interface ApiResult<T> {
  code: string;
  message: string;
  requestId: string;
  timestamp: string;
  data: T;
}

/** 分页响应。 */
export interface PageResult<T> {
  items: T[];
  page: number;
  size: number;
  total: number;
  hasNext: boolean;
}

/** 分页查询参数。 */
export interface PageQuery {
  page?: number;
  size?: number;
}

/** 管理端会话状态。 */
export interface AdminSessionResponse {
  enabled: boolean;
  authenticated: boolean;
  /** 已登录用户名；匿名时为 null。 */
  username?: string | null;
  /** 角色名：ANONYMOUS / VIEWER / OPERATOR / SUPER_ADMIN。 */
  role: string;
  /** 角色编码：内置为 super_admin / operator / viewer，自定义角色为自定义编码。 */
  roleCode: string;
  /** 访问级别 0–3，与前缀约定一致。 */
  level: number;
  /** 该角色持有的业务权限 int code 列表。 */
  permissions: number[];
}

/** 管理端登录请求：用户名 + 口令。 */
export interface AdminSessionRequest {
  username?: string;
  password?: string;
}

/** 仪表盘统计。 */
export interface DashboardResponse {
  cargoArtifacts: number;
  cargoRegistryVersions: number;
  rustupArtifacts: number;
  repositories: number;
  storageBytes: number;
}

/** 仓库。 */
export interface RepositoryResponse {
  id: number;
  code: string;
  name: string;
  kind: number;
  description: string | null;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

/** 代理仓库。 */
export interface ProxyRepositoryResponse {
  id: number;
  code: string;
  name: string;
  protocolType: number;
  upstreamBaseUrl: string | null;
  cargoIndexUrl: string | null;
  cargoCratesUrl: string | null;
  rustupDistUrl: string | null;
  rustupUpdateUrl: string | null;
  enabled: boolean;
  connectTimeoutMs: number | null;
  readTimeoutMs: number | null;
  responseTimeoutMs: number | null;
  downloadIdleTimeoutMs: number | null;
  downloadTotalTimeoutMs: number | null;
  retryCount: number | null;
  retryBackoffMs: number | null;
  maxRedirects: number | null;
  maxConcurrentDownloads: number | null;
  httpProxyUrl: string | null;
  tlsVerify: boolean | null;
  userAgent: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 仓库代理绑定。 */
export interface RepositoryProxyBindingResponse {
  id: number;
  repositoryId: number;
  proxyRepositoryId: number;
  priority: number;
  failoverPolicy: string | null;
  enabled: boolean;
  proxyRepository: ProxyRepositoryResponse | null;
  createdAt: string;
  updatedAt: string;
}

/** 仓库配置聚合。 */
export interface RepositoryConfigResponse {
  repository: RepositoryResponse;
  proxyMembers: RepositoryProxyBindingResponse[];
  availableProxyRepositories: ProxyRepositoryResponse[];
}

/** 制品。 */
export interface ArtifactResponse {
  id: number;
  kind: number;
  source: number;
  packageName: string | null;
  packageVersion: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  contentType: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 后台任务。 */
export interface JobResponse {
  id: number;
  type: number;
  status: number;
  title: string | null;
  progress: number | null;
  requestJson: string | null;
  resultJson: string | null;
  errorMessage: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 代理端点测试结果。 */
export interface ProxyEndpointTestResponse {
  type: number;
  name: string;
  upstreamRoot: string | null;
  probePath: string | null;
  probeUrl: string | null;
  success: boolean;
  statusCode: number | null;
  elapsedMillis: number | null;
  message: string | null;
  repositoryId: number | null;
  repositoryCode: string | null;
  repositoryName: string | null;
  proxyRepositoryId: number | null;
  proxyRepositoryCode: string | null;
  proxyRepositoryName: string | null;
  bindingId: number | null;
  priority: number | null;
  bindingEnabled: boolean | null;
  proxyRepositoryEnabled: boolean | null;
}

/** 代理测试汇总。 */
export interface ProxyTestResponse {
  enabled: boolean;
  endpoints: ProxyEndpointTestResponse[];
}

/** 上游预设。 */
export interface ProxyUpstreamPresetResponse {
  id: string;
  name: string;
  baseUrl: string;
  protocolTypes: number[];
}

/** 上游探测端点。 */
export interface ProxyUpstreamEndpointResponse {
  kind: number;
  url: string;
}

/** 上游探测结果。 */
export interface ProxyUpstreamDiscoveryResponse {
  upstreamBaseUrl: string;
  source: number;
  confidence: number;
  endpoints: ProxyUpstreamEndpointResponse[];
  warnings: string[];
}

/** 本地扫描配置。 */
export interface LocalScanConfigResponse {
  enabled: boolean;
  importInboxRoot: string;
  storageRoot: string;
  /** 存储根目录是否存在。 */
  storageRootExists: boolean;
  /** 存储根下是否存在 cargo/ 子目录。 */
  hasCargoDir: boolean;
  /** 存储根下是否存在 rustup/ 子目录。 */
  hasRustupDir: boolean;
  fixedDelay: string;
  stableQuietPeriodMillis: number;
  maxFilesPerRun: number;
}

/** 本地扫描条目。后端只返回路径、类型、状态与说明四项。 */
export interface LocalScanItemResponse {
  path: string;
  fileType: number;
  status: number;
  message: string;
}

/** 本地扫描结果。 */
export interface LocalScanResponse {
  scanType: number;
  rootPath: string | null;
  dryRun: boolean;
  scannedFiles: number;
  imported: number;
  skipped: number;
  failed: number;
  moved: number;
  copied: number;
  durationMillis: number;
  items: LocalScanItemResponse[];
  totalItems: number;
  itemsTruncated: boolean;
  deleted: number;
}

/** Cargo 版本。 */
export interface CrateVersionResponse {
  id: number;
  registryCode: string;
  crateName: string;
  crateVersion: string;
  yanked: boolean;
  sizeBytes: number | null;
  sha256: string | null;
  source: number;
  createdAt: string;
  updatedAt: string;
  /** 许可证 SPDX 表达式。 */
  license?: string | null;
  /** 许可证文件相对路径。 */
  licenseFile?: string | null;
  /** README 相对路径。 */
  readme?: string | null;
  /** 文档地址。 */
  documentation?: string | null;
  /** 主页地址。 */
  homepage?: string | null;
  /** 源码仓库地址。 */
  repository?: string | null;
  /** 关键词列表。 */
  keywords?: string[];
  /** 分类列表。 */
  categories?: string[];
  /** 发布者登录名。 */
  publisher?: string | null;
  /** 累计下载次数。 */
  downloads?: number;
  /** 最近一次下载时间。 */
  lastDownloadedAt?: string | null;
}

/** 索引重建结果。 */
export interface CargoIndexRebuildResponse {
  registryCode: string;
  crateCount: number;
  versionCount: number;
  indexRoot: string;
  scannedFileCount: number;
  registeredVersionCount: number;
  refreshedVersionCount: number;
  skippedFileCount: number;
  failedFileCount: number;
  validatedVersionCount: number;
  invalidVersionCount: number;
  prunedVersionCount: number;
}

/** Cargo 导入完整性：仅元数据的条目。 */
export interface CargoImportMetadataOnlyEntry {
  crateName: string;
  crateVersion: string;
  reason: string | null;
}

/** Cargo 导入完整性：缺失依赖。 */
export interface CargoImportMissingDependency {
  crateName: string;
  crateVersion: string;
  dependencyName: string;
  dependencyRequirement: string | null;
}

/** Cargo 导入完整性：无法解析的依赖。 */
export interface CargoImportUnresolvedDependency {
  crateName: string;
  crateVersion: string;
  dependencyName: string;
  reason: string | null;
}

/** Cargo 导入完整性报告。 */
export interface CargoImportCompletenessReport {
  registryCode: string;
  checkedVersions: number;
  metadataOnlySkipped: number;
  missingDependencyCount: number;
  unresolvedDependencyCount: number;
  metadataOnlyEntries: CargoImportMetadataOnlyEntry[];
  missingDependencies: CargoImportMissingDependency[];
  unresolvedDependencies: CargoImportUnresolvedDependency[];
}

/** 导入时被跳过的条目及原因。 */
export interface CargoImportSkippedEntry {
  path: string;
  crateName: string;
  crateVersion: string;
  reason: string;
}

/** Cargo 制品导入结果。 */
export interface ArtifactImportResponse {
  imported: number;
  skipped: number;
  conflicts: number;
  /** 被跳过条目的明细（结构性损坏条目与内容冲突）。 */
  skippedEntries: CargoImportSkippedEntry[];
  completeness: CargoImportCompletenessReport | null;
}

/** 集合包导入中单个 registry 的导入结果。 */
export interface CargoRepositoryImportSetEntryResponse {
  registryCode: string;
  fileName: string;
  imported: number;
  skipped: number;
  conflicts: number;
  skippedEntries: CargoImportSkippedEntry[];
}

/** 多 registry 集合包导入结果。 */
export interface CargoRepositoryImportSetResponse {
  repositories: CargoRepositoryImportSetEntryResponse[];
  imported: number;
  skipped: number;
  conflicts: number;
}

/** 仓库导入结果。 */
export interface RepositoryImportResponse {
  repositoryKind: number;
  imported: number;
  skipped: number;
  conflicts: number;
  snapshots: number;
  skippedEntries: CargoImportSkippedEntry[];
  completeness: CargoImportCompletenessReport | null;
}

/** Cargo 用户。 */
export interface CargoUserResponse {
  id: number;
  username: string;
  token: string | null;
  enabled: boolean;
  description: string | null;
  createdAt: string;
  updatedAt: string;
  lastUsedAt: string | null;
}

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
  status: number | null;
  retryCount: number | null;
  errorMessage: string | null;
  createdAt: string;
  updatedAt: string;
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
}

/** rustup 候选值目录。 */
export interface RustupCatalogResponse {
  hosts: string[];
  /** 与 targets 一一对应的三维拆解明细。 */
  platforms: RustupPlatformResponse[];
  targets: string[];
  components: string[];
  packages: string[];
  platformGroups: RustupGroupResponse[];
  componentGroups: RustupGroupResponse[];
  channels: string[];
  archiveFormats: string[];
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
  createdAt: string;
  updatedAt: string;
}

/** Rustup 同步任务文件。 */
export interface RustupSyncTaskFileResponse {
  id: number;
  taskId: number;
  snapshotId: number | null;
  rustupPackageFileId: number | null;
  status: number;
  upstreamUrl: string | null;
  cachePath: string | null;
  tempPath: string | null;
  expectedSha256: string | null;
  expectedSizeBytes: number | null;
  downloadedBytes: number | null;
  retryCount: number | null;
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
  progressPercent: number | null;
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
}

/** 单卷分片上传进度，用于断点续传。 */
export interface RustupVolumeChunkProgressResponse {
  uploadedChunks: number[];
  uploadedBytes: number;
  totalChunks: number;
  totalBytes: number;
  chunkSize: number;
}

/** 多卷导出结果。 */
export interface RustupRepositoryMultiVolumeExportResponse {
  manifestRelativePath: string;
  manifestFileName: string;
  volumeRelativePaths: string[];
  volumeFileNames: string[];
  totalVolumes: number;
  totalSizeBytes: number;
  snapshotCount: number;
  versions: string[];
  downloadedOnly: boolean;
  maxVolumeSizeBytes: number;
}

/** 分片上传会话。 */
export interface ChunkUploadSessionResponse {
  uploadId: string;
  uploadType: number;
  fileName: string;
  totalSize: number;
  sha256: string | null;
  chunkSize: number;
  totalChunks: number;
  uploadedChunks: number[];
  uploadedBytes: number;
  completed: boolean;
}

/** 分片上传分片结果。 */
export interface ChunkUploadPartResponse {
  uploadId: string;
  chunkIndex: number;
  chunkSize: number;
  uploadedChunks: number;
  totalChunks: number;
}

/** 网络环境。 */
export interface NetworkEnvironmentResponse {
  deploymentMode: number;
  environment: number;
  offlineLock: boolean;
  directUploadAllowed: boolean;
  onlineRustupAllowed: boolean;
  cargoProxyFetchAllowed: boolean;
  detectedAt: string;
  reasons: string[];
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

/** Cargo 导出任务请求。 */
export interface CreateCargoExportTaskRequest {
  registryCode?: string;
  registryCodes?: string[];
  packageName?: string;
  packageVersion?: string;
  source?: number;
  strict?: boolean;
  /** 单卷上限（字节）；缺省为单卷导出，最小 67108864。 */
  maxVolumeSizeBytes?: number;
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

/** Rustup 同步任务请求。 */
export interface CreateRustupSyncRequest {
  channel?: string;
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

/** 本地扫描任务请求。 */
export interface CreateLocalScanTaskRequest {
  scanType?: number;
  rootPath?: string;
  dryRun?: boolean;
}

/** 本地扫描请求。 */
export interface LocalScanRequest {
  rootPath?: string;
  dryRun?: boolean;
}

/** 创建仓库请求。 */
export interface CreateRepositoryRequest {
  code: string;
  name: string;
  kind: number;
  description?: string;
  enabled: boolean;
}

/** 仓库代理成员请求。 */
export interface RepositoryProxyMemberRequest {
  proxyRepositoryId: number;
  priority: number;
  failoverPolicy?: string;
  enabled: boolean;
}

/** 仓库配置请求。 */
export interface RepositoryConfigRequest {
  code: string;
  name: string;
  kind: number;
  description?: string;
  enabled: boolean;
  proxyMembers?: RepositoryProxyMemberRequest[];
}

/** 创建代理仓库请求。 */
export interface CreateProxyRepositoryRequest {
  code: string;
  name: string;
  protocolType: number;
  upstreamBaseUrl?: string;
  cargoIndexUrl?: string;
  cargoCratesUrl?: string;
  rustupDistUrl?: string;
  rustupUpdateUrl?: string;
  enabled: boolean;
  connectTimeoutMs?: number;
  readTimeoutMs?: number;
  responseTimeoutMs?: number;
  downloadIdleTimeoutMs?: number;
  downloadTotalTimeoutMs?: number;
  retryCount?: number;
  retryBackoffMs?: number;
  maxRedirects?: number;
  maxConcurrentDownloads?: number;
  httpProxyUrl?: string;
  tlsVerify?: boolean;
  userAgent?: string;
}

/** 创建仓库代理绑定请求。 */
export interface CreateRepositoryProxyBindingRequest {
  repositoryId: number;
  proxyRepositoryId: number;
  priority: number;
  failoverPolicy?: string;
  enabled: boolean;
}

/** 创建 Cargo 用户请求。 */
export interface CargoUserCreateRequest {
  username: string;
  description?: string;
}

/** 分片上传会话请求。 */
export interface CreateChunkUploadRequest {
  uploadType?: number;
  fileName?: string;
  totalSize?: number;
  sha256?: string;
  chunkSize?: number;
  toolchain?: string;
  target?: string;
  repositoryKind?: number;
  registryCode?: string;
  selection?: RustupRepositoryImportSelection;
}

/** 通道指针提升请求。 */
export interface PromoteRustupChannelRequest {
  channel: string;
  description?: string;
}

/** Cargo 协议检索分页元信息。 */
export interface CargoSearchMetaResponse {
  total: number;
}

/** Cargo 协议检索结果条目。 */
export interface CargoSearchCrateResponse {
  name: string;
  max_version: string;
  description: string | null;
}

/** Cargo 协议检索响应（直接返回，不包 ApiResult）。 */
export interface CargoSearchResponse {
  crates: CargoSearchCrateResponse[];
  meta: CargoSearchMetaResponse;
}

/** Cargo 发布警告。 */
export interface CargoPublishWarningsResponse {
  invalid_categories: string[];
  invalid_badges: string[];
  other: string[];
}

/** Cargo 发布响应。 */
export interface CargoPublishResponse {
  warnings: CargoPublishWarningsResponse;
}

/** Cargo 通用成功响应。 */
export interface CargoApiOkResponse {
  ok: boolean;
}

/** Cargo owner 条目。 */
export interface CargoOwnerUserResponse {
  id?: number;
  login: string;
  name: string | null;
}

/** Cargo owner 列表响应。 */
export interface CargoOwnerListResponse {
  users: CargoOwnerUserResponse[];
}

/** Cargo owner 变更请求。 */
export interface CargoOwnerMutationRequest {
  users: string[];
}

/** Cargo owner 变更响应。 */
export interface CargoOwnerMutationResponse {
  ok: boolean;
  msg: string;
}

/** Cargo 导出任务产物（kind 1 registry zip，2 集合 manifest）。 */
export interface CargoExportArtifact {
  kind: number;
  relativePath: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
  registryCode: string | null;
}

/** Cargo 导出任务结果，序列化在 JobResponse.resultJson 中。 */
export interface CargoExportTaskResult {
  relativePath: string;
  fileName: string;
  sizeBytes: number;
  crateCount: number;
  skippedMissingCount: number;
  registryCode: string | null;
  packageName: string | null;
  packageVersion: string | null;
  source: number | null;
  strict: boolean;
  registryCodes: string[];
  artifacts: CargoExportArtifact[];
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
/** Webhook 订阅视图。 */
export interface WebhookEndpointResponse {
  id: number;
  name: string;
  url: string;
  /** 服务端掩码后的签名密钥，固定为 ********。 */
  secret: string;
  events: number[];
  enabled: boolean;
  description: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 创建 Webhook 订阅请求。 */
export interface WebhookCreateRequest {
  name: string;
  url: string;
  secret: string;
  events: number[];
  description?: string;
  enabled?: boolean;
}

/** 更新 Webhook 订阅请求；secret 省略表示保持原密钥。 */
export interface WebhookUpdateRequest {
  name: string;
  url: string;
  secret?: string;
  events: number[];
  description?: string;
  enabled: boolean;
}

/** Webhook 投递记录视图。 */
export interface WebhookDeliveryResponse {
  id: number;
  endpointId: number;
  eventType: number;
  eventKey: string;
  payloadJson: string;
  status: number;
  attempts: number;
  lastError: string | null;
  responseStatus: number | null;
  nextRetryAt: string;
  createdAt: string;
  updatedAt: string;
}

/** 运行日志文件条目。 */
export interface LogFileEntryResponse {
  name: string;
  sizeBytes: number;
  modifiedAt: string | null;
  compressed: boolean;
}

/** 运行日志文件列表。 */
export interface SystemLogFilesResponse {
  directory: string;
  items: LogFileEntryResponse[];
}

/** 运行日志尾部读取结果。 */
export interface SystemLogTailResponse {
  name: string;
  compressed: boolean;
  sizeBytes: number;
  returnedBytes: number;
  truncated: boolean;
  content: string;
}

/** 进程内存快照。 */
export interface MemorySnapshotResponse {
  available: boolean;
  platform: string;
  rssBytes: number | null;
  virtualBytes: number | null;
  dataBytes: number | null;
  peakRssBytes: number | null;
  searchCacheEntries: number | null;
  searchCacheMaxEntries: number | null;
}

/** 主机静态信息。 */
export interface HostMetricsHost {
  hostName: string | null;
  osName: string | null;
  osVersion: string | null;
  kernelVersion: string | null;
  cpuArch: string;
  logicalCoreCount: number;
  physicalCoreCount: number | null;
  uptimeSeconds: number | null;
}

/** CPU 使用率。 */
export interface HostCpuMetrics {
  usagePercent: number;
  perCoreUsagePercent: number[];
}

/** 整机内存与交换分区，单位字节。 */
export interface HostMemoryMetrics {
  totalBytes: number;
  usedBytes: number;
  availableBytes: number;
  swapTotalBytes: number;
  swapUsedBytes: number;
}

/** 系统负载均值；平台不支持时为 null。 */
export interface HostLoadMetrics {
  one: number;
  five: number;
  fifteen: number;
}

/** 单个磁盘容量指标，单位字节。 */
export interface HostDiskMetrics {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: string;
  totalBytes: number;
  availableBytes: number;
  usedBytes: number;
  usagePercent: number;
}

/** 请求侧指标（60 秒滚动窗口 + 进程累计）。 */
export interface RequestMetricsResponse {
  windowSeconds: number;
  windowRequests: number;
  qps: number;
  windowErrors: number;
  windowErrorRatePercent: number;
  avgLatencyMs: number;
  maxLatencyMs: number;
  inFlight: number;
  totalRequests: number;
  totalErrors: number;
  totalErrorRatePercent: number;
  clientErrors: number;
  serverErrors: number;
}

/** 运行指标快照：主机资源与请求指标。 */
export interface SystemMetricsResponse {
  available: boolean;
  platform: string;
  sampledAt: string | null;
  startedAt: string;
  uptimeSeconds: number;
  host: HostMetricsHost;
  cpu: HostCpuMetrics;
  memory: HostMemoryMetrics;
  load: HostLoadMetrics | null;
  disks: HostDiskMetrics[];
  requests: RequestMetricsResponse;
}

/**
 * 存储目录占用，一个条目对应 `storage.root` 下的一个一级目录或日志目录。
 *
 * 低 IO 模式（`mode = 'fast'`）只填 `databaseBytes` 与登记记录数，`bytes` 恒为 0；
 * 深度扫描模式（`mode = 'scan'`）的 `bytes` / `fileCount` / `directoryCount` 才来自真实遍历。
 */
export interface StorageUsageEntryResponse {
  /** 固定取值：cargo / rustup / exports / imports / import-inbox / tmp / logs。 */
  key: string;
  path: string;
  exists: boolean;
  /** 真实遍历得到的字节数；低 IO 模式下恒为 0。 */
  bytes: number;
  /** 真实遍历得到的文件数；低 IO 模式下退化为数据库登记记录数。 */
  fileCount: number;
  directoryCount: number;
  /** 未计入的条目数（符号链接、特殊文件、超深度目录、读取失败项）。 */
  skippedCount: number;
  /** 是否因遍历预算耗尽而提前结束。 */
  truncated: boolean;
  /** 是否位于存储根目录之外。 */
  external: boolean;
  /** 该目录在数据库中登记的字节数，两种模式都给出。 */
  databaseBytes: number;
  /** `bytes` / `fileCount` / `directoryCount` 是否来自真实遍历。 */
  scanned: boolean;
}

/** 存储根目录所在文件系统的容量。 */
export interface StorageFilesystemResponse {
  totalBytes: number;
  usedBytes: number;
  availableBytes: number;
  usagePercent: number;
}

/**
 * 本地存储占用：文件系统容量 + 数据库登记字节，可选深度扫描。
 *
 * `mode` 为 `'fast'` 时没有遍历磁盘，`totalBytes` / `managedBytes` 为 0 且
 * `unregisteredBytes` 缺省；`'scan'` 时全部字段都有真实值。
 */
export interface StorageUsageResponse {
  storageRoot: string;
  /** `'fast'`（缺省，低 IO）或 `'scan'`（深度扫描）。 */
  mode: 'fast' | 'scan';
  filesystem: StorageFilesystemResponse;
  entries: StorageUsageEntryResponse[];
  /** 深度扫描时各目录真实字节数之和；低 IO 模式下为 0。 */
  totalBytes: number;
  /** 存储根目录之外的目录字节数之和（日志目录等）。 */
  externalBytes: number;
  /** 数据库登记的制品去重字节数。 */
  databaseBytes: number;
  /** cargo + rustup 的真实字节数；低 IO 模式下为 0。 */
  managedBytes: number;
  /** 实际字节数与登记字节数之差，正数表示有未登记文件；仅深度扫描给出。 */
  unregisteredBytes?: number;
  truncated: boolean;
  /** 本次快照是否来自服务端缓存（未重新扫描）。 */
  cached: boolean;
  /** 生成这份快照的耗时（毫秒），含数据库查询；命中缓存时保留原扫描耗时。 */
  durationMs: number;
  /** 生成这份快照的扫描完成时间；命中缓存时是上一轮扫描时间。 */
  scannedAt: string;
}

/** 管理端角色：访问级别 + 权限集合，内置角色不可删除。 */
export interface AdminRoleView {
  id: number;
  code: string;
  name: string;
  description: string | null;
  /** 入口访问级别 0–3。 */
  level: number;
  /** 权限 int code 列表，升序。 */
  permissions: number[];
  /** 是否内置角色。 */
  builtin: boolean;
  createdAt: string;
  updatedAt: string;
}

/** 新建管理端角色请求。 */
export interface AdminRoleCreateRequest {
  code: string;
  name: string;
  description?: string;
  level: number;
  permissions: number[];
}

/** 更新管理端角色请求，缺省字段表示不改。 */
export interface AdminRoleUpdateRequest {
  name?: string;
  description?: string;
  level?: number;
  permissions?: number[];
}

/** 权限目录条目；分组标题与说明由前端按 code 本地化，后端只下发稳定键。 */
export interface AdminPermissionView {
  code: number;
  name: string;
  /** 分组键：repository / cargo / rustup / operations / integration / identity。 */
  categoryCode: string;
}

/** 管理端用户。 */
export interface AdminUserView {
  id: number;
  username: string;
  displayName: string | null;
  roleCode: string;
  roleName: string | null;
  enabled: boolean;
  description: string | null;
  lastLoginAt: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 新建管理端用户请求。 */
export interface AdminUserCreateRequest {
  username: string;
  password: string;
  displayName?: string;
  roleCode: string;
  enabled?: boolean;
  description?: string;
}

/** 更新管理端用户请求，password 非空时重置口令。 */
export interface AdminUserUpdateRequest {
  password?: string;
  displayName?: string;
  roleCode?: string;
  enabled?: boolean;
  description?: string;
}

/** OpenAPI 3.1 文档根对象，仅声明页面渲染所需的字段。 */
export interface OpenApiDocument {
  openapi: string;
  info?: OpenApiInfo;
  servers?: OpenApiServer[];
  tags?: OpenApiTag[];
  paths?: Record<string, Record<string, OpenApiOperation>>;
  components?: OpenApiComponents;
}

/** OpenAPI 文档元信息。 */
export interface OpenApiInfo {
  title?: string;
  description?: string;
  version?: string;
}

/** OpenAPI 服务地址。 */
export interface OpenApiServer {
  url: string;
  description?: string;
}

/** OpenAPI 分组。 */
export interface OpenApiTag {
  name: string;
  description?: string;
}

/** OpenAPI 组件容器。 */
export interface OpenApiComponents {
  schemas?: Record<string, OpenApiSchema>;
  securitySchemes?: Record<string, OpenApiSecurityScheme>;
}

/** OpenAPI 安全方案。 */
export interface OpenApiSecurityScheme {
  type?: string;
  scheme?: string;
  in?: string;
  name?: string;
  description?: string;
}

/** OpenAPI 单个操作（一个「路径 + 方法」）。 */
export interface OpenApiOperation {
  tags?: string[];
  summary?: string;
  description?: string;
  operationId?: string;
  parameters?: OpenApiParameter[];
  requestBody?: OpenApiRequestBody;
  responses?: Record<string, OpenApiResponse>;
}

/** OpenAPI 参数：path / query / header / cookie。 */
export interface OpenApiParameter {
  name: string;
  in: string;
  description?: string;
  required?: boolean;
  schema?: OpenApiSchema;
}

/** OpenAPI 请求体。 */
export interface OpenApiRequestBody {
  description?: string;
  required?: boolean;
  content?: Record<string, OpenApiMediaType>;
}

/** OpenAPI 响应。 */
export interface OpenApiResponse {
  description?: string;
  content?: Record<string, OpenApiMediaType>;
}

/** OpenAPI 媒体类型，仅含 schema。 */
export interface OpenApiMediaType {
  schema?: OpenApiSchema;
}

/** OpenAPI schema 子集：覆盖本项目文档实际用到的 type/format/items/properties/$ref。 */
export interface OpenApiSchema {
  type?: string;
  format?: string;
  title?: string;
  description?: string;
  items?: OpenApiSchema;
  properties?: Record<string, OpenApiSchema>;
  required?: string[];
  $ref?: string;
  enum?: unknown[];
  default?: unknown;
  oneOf?: OpenApiSchema[];
  anyOf?: OpenApiSchema[];
  allOf?: OpenApiSchema[];
}

