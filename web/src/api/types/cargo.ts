/**
 * 后端契约类型：Cargo 域：仓库、crate、导入导出、分片上传与本地扫描。
 */

import type { RustupRepositoryImportSelection } from './rustup';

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
  /** 同版本不同内容、保留本地版本的冲突条目数（不计入 skipped）。 */
  conflicts: number;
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
