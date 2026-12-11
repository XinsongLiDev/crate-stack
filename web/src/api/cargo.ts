import { get, httpClient, post, upload } from './http';
import { saveDownload } from './download';
import type {
  ArtifactImportResponse,
  CargoApiOkResponse,
  CargoIndexRebuildResponse,
  CargoOwnerListResponse,
  CargoOwnerMutationRequest,
  CargoOwnerMutationResponse,
  CargoPublishResponse,
  CargoRepositoryImportSetResponse,
  CargoSearchResponse,
  CreateCargoExportTaskRequest,
  CrateVersionResponse,
  JobResponse,
  PageResult
} from './types';

/** Cargo 版本查询条件。 */
export interface CrateVersionQuery {
  keyword?: string;
  page?: number;
  size?: number;
}

/** 分页查询 Cargo 仓库版本。 */
export function fetchCrateVersions(registryCode: string, query: CrateVersionQuery): Promise<PageResult<CrateVersionResponse>> {
  return get<PageResult<CrateVersionResponse>>(`/cargo/${registryCode}/versions`, { ...query });
}

/** 重建 Cargo 索引。 */
export function rebuildCargoIndex(registryCode: string): Promise<CargoIndexRebuildResponse> {
  return post<CargoIndexRebuildResponse>(`/cargo/${registryCode}/indexes/rebuild`);
}

/** 拉取 Cargo 客户端 sparse 配置（config.json）。 */
export function fetchCargoClientConfig(registryCode: string): Promise<string> {
  return get<string>(`/cargo/${registryCode}/config.json`, undefined, { responseType: 'text' });
}

/** 拉取 Cargo 代理配置（proxy/config.json）。 */
export function fetchCargoProxyConfig(registryCode: string): Promise<string> {
  return get<string>(`/cargo/${registryCode}/proxy/config.json`, undefined, { responseType: 'text' });
}

/** 拉取 Cargo token 使用说明。 */
export function fetchCargoLoginHint(registryCode: string): Promise<string> {
  return get<string>(`/cargo/${registryCode}/login`, undefined, { responseType: 'text' });
}

/** 读取 sparse 索引文件原文（如 config.json、ca/rg/crate 等）。 */
export function fetchCargoIndexFile(registryCode: string, indexPath: string): Promise<string> {
  return get<string>(`/cargo/${registryCode}/${indexPath.replace(/^\/+/, '')}`, undefined, { responseType: 'text' });
}

/** 读取代理 sparse 索引文件原文。 */
export function fetchCargoProxyIndexFile(registryCode: string, indexPath: string): Promise<string> {
  return get<string>(`/cargo/${registryCode}/proxy/${indexPath.replace(/^\/+/, '')}`, undefined, { responseType: 'text' });
}

/**
 * Cargo 协议检索（hosted 与代理合并结果）。
 *
 * 该接口属于 Cargo 协议链路，返回裸 JSON，不包 ApiResult。
 */
export function searchCargoCrates(
  registryCode: string,
  query: string,
  perPage?: number,
  cargoToken?: string
): Promise<CargoSearchResponse> {
  return httpClient.get(`/cargo/${registryCode}/api/v1/crates`, {
    params: { q: query, per_page: perPage },
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoSearchResponse>;
}

/** Cargo 协议检索代理缓存（只读代理，不合并 hosted）。 */
export function searchCargoProxyCrates(
  registryCode: string,
  query: string,
  perPage?: number,
  cargoToken?: string
): Promise<CargoSearchResponse> {
  return httpClient.get(`/cargo/${registryCode}/proxy-api/api/v1/crates`, {
    params: { q: query, per_page: perPage },
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoSearchResponse>;
}

/** 下载 hosted crate 文件。 */
export function downloadHostedCrate(
  registryCode: string,
  crateName: string,
  version: string,
  cargoToken?: string
): Promise<void> {
  return saveDownload({
    url: `/cargo/${registryCode}/api/v1/crates/${crateName}/${version}/download`,
    fallbackName: `${crateName}-${version}.crate`,
    config: { rawAuthorization: cargoToken || undefined }
  });
}

/** 下载代理缓存 crate 文件。 */
export function downloadProxyCrate(
  registryCode: string,
  crateName: string,
  version: string,
  cargoToken?: string
): Promise<void> {
  return saveDownload({
    url: `/cargo/${registryCode}/proxy-api/v1/crates/${crateName}/${version}/download`,
    fallbackName: `${crateName}-${version}.crate`,
    config: { rawAuthorization: cargoToken || undefined }
  });
}

/** 撤下 Cargo 版本。 */
export function yankCrate(registryCode: string, crateName: string, version: string, cargoToken?: string): Promise<CargoApiOkResponse> {
  return httpClient.delete(`/cargo/${registryCode}/api/v1/crates/${crateName}/${version}/yank`, {
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoApiOkResponse>;
}

/** 恢复 Cargo 版本。 */
export function unyankCrate(registryCode: string, crateName: string, version: string, cargoToken?: string): Promise<CargoApiOkResponse> {
  return httpClient.put(`/cargo/${registryCode}/api/v1/crates/${crateName}/${version}/unyank`, undefined, {
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoApiOkResponse>;
}

/** 发布 Cargo crate（提交 cargo publish 原始请求体）。 */
export async function publishCargoCrate(
  registryCode: string,
  payload: Blob,
  cargoToken?: string
): Promise<CargoPublishResponse> {
  return httpClient.put(`/cargo/${registryCode}/api/v1/crates/new`, payload, {
    headers: { 'Content-Type': 'application/octet-stream' },
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoPublishResponse>;
}

/** 查询当前 Cargo token 对应的用户。 */
export function fetchCargoMe(registryCode: string, cargoToken: string): Promise<Record<string, unknown>> {
  return httpClient.get(`/cargo/${registryCode}/api/v1/me`, {
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<Record<string, unknown>>;
}

/** 查询 crate owner 列表。 */
export function fetchCrateOwners(
  registryCode: string,
  crateName: string,
  cargoToken?: string
): Promise<CargoOwnerListResponse> {
  return httpClient.get(`/cargo/${registryCode}/api/v1/crates/${crateName}/owners`, {
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoOwnerListResponse>;
}

/** 新增 crate owner。 */
export function addCrateOwners(
  registryCode: string,
  crateName: string,
  users: string[],
  cargoToken?: string
): Promise<CargoOwnerMutationResponse> {
  const payload: CargoOwnerMutationRequest = { users };
  return httpClient.put(`/cargo/${registryCode}/api/v1/crates/${crateName}/owners`, payload, {
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoOwnerMutationResponse>;
}

/** 移除 crate owner。 */
export function removeCrateOwners(
  registryCode: string,
  crateName: string,
  users: string[],
  cargoToken?: string
): Promise<CargoOwnerMutationResponse> {
  const payload: CargoOwnerMutationRequest = { users };
  return httpClient.delete(`/cargo/${registryCode}/api/v1/crates/${crateName}/owners`, {
    data: payload,
    rawAuthorization: cargoToken || undefined,
    skipErrorMessage: true
  }) as unknown as Promise<CargoOwnerMutationResponse>;
}

/** 导出 Cargo 仓库包。 */
export function exportCargoBundle(
  registryCode: string,
  params: { packageName?: string; packageVersion?: string; source?: number; strict?: boolean },
  fileName: string
): Promise<void> {
  return saveDownload({ url: `/cargo-repositories/${registryCode}/export`, params: { ...params }, fallbackName: fileName });
}

/** 导入 Cargo 仓库包。 */
export function importCargoBundle(registryCode: string, file: File): Promise<ArtifactImportResponse> {
  const form = new FormData();
  form.append('file', file);
  return upload<ArtifactImportResponse>(`/cargo-repositories/${registryCode}/import`, form);
}

/** 导入 Cargo 多卷离线包：卷清单 + 按清单顺序排列的全部卷。 */
export function importCargoMultiVolume(
  registryCode: string,
  manifest: File,
  volumes: File[]
): Promise<ArtifactImportResponse> {
  const form = new FormData();
  form.append('manifest', manifest);
  volumes.forEach((volume) => form.append('volumes', volume));
  return upload<ArtifactImportResponse>(`/cargo-repositories/${registryCode}/import-multivolume`, form);
}

/** 导入多 registry 集合包：集合清单 + 按清单顺序排列的各仓库 zip。 */
export function importCargoBundleSet(
  manifest: File,
  bundles: File[]
): Promise<CargoRepositoryImportSetResponse> {
  const form = new FormData();
  form.append('manifest', manifest);
  bundles.forEach((bundle) => form.append('bundles', bundle));
  return upload<CargoRepositoryImportSetResponse>('/cargo-repositories/import-set', form);
}

/** 打包结果的跳过信息：服务端通过响应头回传，因为打包响应体就是二进制流。 */
export interface PackSkippedReport {
  /** 被跳过的文件数量。 */
  count: number;
  /** 被跳过文件的明细，形如「文件名: 原因」。 */
  files: string[];
}

/** 解析 `x-pack-skipped-*` 响应头；没有该头时返回 null。 */
function parseSkippedReport(headers: Headers): PackSkippedReport | null {
  const count = Number(headers.get('x-pack-skipped-count') || 0);
  if (!count) {
    return null;
  }
  const raw = headers.get('x-pack-skipped-files') || '';
  const files = raw
    .split('\n')
    .map((item) => {
      try {
        return decodeURIComponent(item);
      } catch {
        return item;
      }
    })
    .filter(Boolean);
  return { count, files };
}

/**
 * 把本地 crate 文件打包成仓库包并直接下载：打包可能产出 GB 级 zip，走流式落盘。
 *
 * 服务端会跳过非 .crate、元数据损坏、文件名不符与重复版本的条目，
 * 并通过 `x-pack-skipped-count` / `x-pack-skipped-files` 响应头回传明细。
 */
export async function packCargoBundle(
  registryCode: string,
  files: File[],
  fileName = 'cargo-repository.zip'
): Promise<PackSkippedReport | null> {
  const form = new FormData();
  files.forEach((file) => form.append('files', file));
  let report: PackSkippedReport | null = null;
  await saveDownload({
    url: `/cargo-repositories/${registryCode}/bundles/pack`,
    method: 'POST',
    formData: form,
    fallbackName: fileName,
    onResponse: (headers) => {
      report = parseSkippedReport(headers);
    }
  });
  return report;
}

/** 创建散装 .crate 批量导入任务：文件先暂存，解析与入库在后台执行。 */
export function importCargoCrates(registryCode: string, files: File[]): Promise<JobResponse> {
  const form = new FormData();
  files.forEach((file) => form.append('files', file));
  return upload<JobResponse>(`/cargo-repositories/${registryCode}/import-crates`, form);
}

/** 创建 Cargo 仓库包打包任务，返回任务句柄；产物通过任务下载端点获取。 */
export function createCargoBundlePackTask(registryCode: string, files: File[]): Promise<JobResponse> {
  const form = new FormData();
  files.forEach((file) => form.append('files', file));
  return upload<JobResponse>(`/cargo-repositories/${registryCode}/bundles/pack-tasks`, form);
}

/** 查询 Cargo 仓库包打包任务。 */
export function fetchCargoBundlePackTask(jobId: number): Promise<JobResponse> {
  return get<JobResponse>(`/cargo-repositories/bundles/pack-tasks/${jobId}`);
}

/** 下载 Cargo 仓库包打包产物。 */
export function downloadCargoBundlePackTask(jobId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/cargo-repositories/bundles/pack-tasks/${jobId}/download`, fallbackName: fileName });
}

/** 创建 Cargo 导出任务。 */
export function createCargoExportTask(payload: CreateCargoExportTaskRequest): Promise<JobResponse> {
  return post<JobResponse>('/cargo-repositories/export-tasks', payload);
}

/** 查询 Cargo 导出任务。 */
export function fetchCargoExportTask(jobId: number): Promise<JobResponse> {
  return get<JobResponse>(`/cargo-repositories/export-tasks/${jobId}`);
}

/** 下载 Cargo 导出任务产物。 */
export function downloadCargoExportTask(jobId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/cargo-repositories/export-tasks/${jobId}/download`, fallbackName: fileName });
}

/** 下载 Cargo 导出任务中的单个制品。 */
export function downloadCargoExportArtifact(jobId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/cargo-repositories/export-tasks/${jobId}/artifacts/${fileName}/download`, fallbackName: fileName });
}
