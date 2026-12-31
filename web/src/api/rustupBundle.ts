import { del, get, post, upload } from './http';
import { saveDownload } from './download';
import { DEFAULT_CHUNK_SIZE } from './chunkUpload';
import { DEFAULT_UPLOAD_CONCURRENCY, retryChunk, runConcurrently } from './uploadRetry';
import type {
  JobResponse,
  RustupExportPrecheck,
  RustupMultiVolumeManifest,
  RustupMultiVolumeUploadSessionResponse,
  RustupRepositoryExportSelection,
  RustupRepositoryImportSelection,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse,
  RustupVolumeChunkProgressResponse
} from './types';
import { translate } from '@/i18n';

/** 创建多卷导入会话；服务端要求回传清单，uploadId 由清单与选择的摘要派生。 */
export function createRustupImportSession(
  repositoryCode: string,
  manifest: RustupMultiVolumeManifest,
  selection?: RustupRepositoryImportSelection
): Promise<RustupMultiVolumeUploadSessionResponse> {
  return post<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions`,
    { manifest, selection }
  );
}

/** 查询多卷导入会话。 */
export function fetchRustupImportSession(
  repositoryCode: string,
  uploadId: string
): Promise<RustupMultiVolumeUploadSessionResponse> {
  return get<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}`
  );
}

/** 上传单个卷文件。 */
export function uploadRustupImportVolume(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number,
  file: File,
  signal?: AbortSignal
): Promise<RustupMultiVolumeUploadSessionResponse> {
  const form = new FormData();
  form.append('file', file);
  return upload<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}`,
    form,
    { signal }
  );
}

/** 卷内分片上传选项。 */
export interface RustupVolumeChunkOptions {
  /** 并发上传的分片数，默认 {@link DEFAULT_UPLOAD_CONCURRENCY}。 */
  concurrency?: number;
  /** 单个分片的重试次数，默认 3 次。 */
  retryLimit?: number;
  /** 取消信号，中止后已传分片保留，可用同一会话续传。 */
  signal?: AbortSignal;
  /** 进度回调，参数为已上传字节数与本卷总字节数。 */
  onProgress?: (uploadedBytes: number, totalBytes: number) => void;
  /** 单分片重试前回调，便于界面显示「第 n 次重试」。 */
  onRetry?: (chunkIndex: number, attempt: number, error: unknown) => void;
  /**
   * 单卷合并就位后回调。
   *
   * 调用方据此把「这一卷已传完」写进本地续传记录，下次只需上传剩余卷。
   */
  onVolumeComplete?: (session: RustupMultiVolumeUploadSessionResponse, volumeIndex: number) => void;
}

/**
 * 分片上传单个分卷：先查进度跳过已传分片，再并发上传缺失分片，最后合并就位。
 *
 * 分片大小与总分片数一律以服务端返回为准，与服务端合并时的切分口径保持一致；
 * 合并只把整卷落到会话目录，导入仍由 {@link completeRustupImportSession} 触发。
 */
export async function uploadRustupVolumeInChunks(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number,
  file: File,
  options: RustupVolumeChunkOptions = {}
): Promise<RustupMultiVolumeUploadSessionResponse> {
  const progress = await fetchRustupVolumeChunkProgress(repositoryCode, uploadId, volumeIndex);
  if (progress.totalBytes && progress.totalBytes !== file.size) {
    throw new Error(
      translate('common.upload.volumeMismatch', { manifest: progress.totalBytes, file: file.size })
    );
  }
  const chunkSize = progress.chunkSize || DEFAULT_CHUNK_SIZE;
  const totalChunks = progress.totalChunks || Math.ceil(file.size / chunkSize) || 1;
  const uploaded = new Set(progress.uploadedChunks ?? []);
  let uploadedBytes = progress.uploadedBytes ?? 0;
  options.onProgress?.(uploadedBytes, file.size);
  const pending: number[] = [];
  for (let index = 0; index < totalChunks; index += 1) {
    if (!uploaded.has(index)) {
      pending.push(index);
    }
  }
  await runConcurrently(pending, options.concurrency ?? DEFAULT_UPLOAD_CONCURRENCY, async (index, signal) => {
    const start = index * chunkSize;
    const blob = file.slice(start, Math.min(start + chunkSize, file.size));
    await retryChunk(
      index,
      async () => {
        await uploadRustupVolumeChunk(
          repositoryCode,
          uploadId,
          volumeIndex,
          index,
          blob,
          `${file.name}.part${index}`,
          signal
        );
      },
      { ...options, signal }
    );
    uploadedBytes += blob.size;
    options.onProgress?.(uploadedBytes, file.size);
  }, options.signal);
  const session = await completeRustupVolumeChunks(repositoryCode, uploadId, volumeIndex, options.signal);
  options.onVolumeComplete?.(session, volumeIndex);
  return session;
}

/** 查询某卷的分片上传进度。 */
export function fetchRustupVolumeChunkProgress(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number
): Promise<RustupVolumeChunkProgressResponse> {
  return get<RustupVolumeChunkProgressResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}/chunks`
  );
}

/** 丢弃某卷的全部分片，重新开始一次分片上传。 */
export function discardRustupVolumeChunks(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number
): Promise<RustupMultiVolumeUploadSessionResponse> {
  return del<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}/chunks`
  );
}

/** 上传某卷的单个分片。 */
export function uploadRustupVolumeChunk(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number,
  chunkIndex: number,
  blob: Blob,
  fileName: string,
  signal?: AbortSignal
): Promise<RustupMultiVolumeUploadSessionResponse> {
  const form = new FormData();
  form.append('file', blob, fileName);
  // 分片失败由分片层自行重试与汇总，避免每次重试都弹一次全局错误提示。
  return upload<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}/chunks/${chunkIndex}`,
    form,
    { signal, skipErrorMessage: true }
  );
}

/** 合并某卷的分片并校验就位；只落盘，不触发导入。 */
export function completeRustupVolumeChunks(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number,
  signal?: AbortSignal
): Promise<RustupMultiVolumeUploadSessionResponse> {
  return post<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}/complete`,
    undefined,
    { signal }
  );
}

/** 多卷导入会话的本地视图：会话本身与已上传卷索引。 */
export interface RustupImportSessionState {
  /** 会话 ID。 */
  uploadId: string;
  /** 已上传并合并就位的卷索引（升序）。 */
  uploadedVolumes: number[];
  /** 服务端会话绑定的清单。 */
  manifest: RustupMultiVolumeManifest;
}

/** 查询多卷导入会话的当前状态（用于续传前展示已传卷）。 */
export function fetchRustupImportSessionState(
  repositoryCode: string,
  uploadId: string
): Promise<RustupImportSessionState> {
  return fetchRustupImportSession(repositoryCode, uploadId).then((session) => ({
    uploadId: session.uploadId,
    uploadedVolumes: session.uploadedVolumes ?? [],
    manifest: session.manifest
  }));
}

/**
 * 提交多卷导入会话。
 *
 * 服务端只创建 `RustupImport` 后台任务并立即返回任务视图，实际导入在后台执行；
 * 进度与结果通过 `fetchJob` 轮询 `/api/jobs/{id}` 获取（resultJson 为导入结果数组）。
 */
export function completeRustupImportSession(
  repositoryCode: string,
  uploadId: string
): Promise<JobResponse> {
  return post<JobResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/complete`,
    undefined,
    { timeout: 0 }
  );
}

/** 导出 Rustup 仓库包（GET，下载全部或仅已下载内容）。 */
export function exportRustupBundle(repositoryCode: string, downloadedOnly = true, fileName = 'rustup-repository.tar'): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/export`, params: { downloadedOnly }, fallbackName: fileName });
}

/** 按选择导出 Rustup 仓库包（POST，直接返回二进制）。 */
export function exportRustupBundleBySelection(
  repositoryCode: string,
  selection: RustupRepositoryExportSelection,
  fileName = 'rustup-repository.tar'
): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/export`, method: 'POST', data: selection, fallbackName: fileName });
}

/** 多卷导出查询参数：单卷上限与是否仅导出已下载文件走查询串，不进请求体。 */
export interface RustupMultiVolumeExportOptions {
  downloadedOnly?: boolean;
  maxVolumeSizeBytes?: number;
}

/** 生成多卷导出清单与卷文件。 */
export function createRustupMultiVolumeExport(
  repositoryCode: string,
  selection?: RustupRepositoryExportSelection,
  options?: RustupMultiVolumeExportOptions
): Promise<RustupRepositoryMultiVolumeExportResponse> {
  const params = options ? { ...options } : undefined;
  if (selection) {
    return post<RustupRepositoryMultiVolumeExportResponse>(
      `/rustup-repositories/${repositoryCode}/export-multivolume`,
      selection,
      { params }
    );
  }
  return get<RustupRepositoryMultiVolumeExportResponse>(
    `/rustup-repositories/${repositoryCode}/export-multivolume`,
    params
  );
}

/** 预检导出体积：不生成制品，只统计数量与体积。 */
export function precheckRustupExport(
  repositoryCode: string,
  selection?: RustupRepositoryExportSelection,
  options?: RustupMultiVolumeExportOptions
): Promise<RustupExportPrecheck> {
  const params = options ? { ...options } : undefined;
  return post<RustupExportPrecheck>(
    `/rustup-repositories/${repositoryCode}/export-precheck`,
    selection ?? {},
    { params }
  );
}

/** 下载多卷导出产物文件。 */
export function downloadRustupExportFile(repositoryCode: string, fileName: string): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/exports/${fileName}`, fallbackName: fileName });
}

/** 导入 Rustup 仓库包（单文件）。 */
export function importRustupBundle(
  repositoryCode: string,
  file: File,
  selection?: RustupRepositoryImportSelection
): Promise<RustupSnapshotImportResponse[]> {
  const form = new FormData();
  form.append('file', file);
  if (selection) {
    form.append('selection', new Blob([JSON.stringify(selection)], { type: 'application/json' }));
  }
  // 大包导入耗时可达十几分钟，禁用前端超时，避免请求被 120s 提前中断。
  return upload<RustupSnapshotImportResponse[]>(
    `/rustup-repositories/${repositoryCode}/import`,
    form,
    { timeout: 0 }
  );
}

/** 导入 Rustup 多卷仓库包。 */
export function importRustupMultiVolumeBundle(
  repositoryCode: string,
  manifest: File,
  volumes: File[],
  selection?: RustupRepositoryImportSelection
): Promise<RustupSnapshotImportResponse[]> {
  const form = new FormData();
  form.append('manifest', manifest);
  volumes.forEach((file) => form.append('volumes', file));
  if (selection) {
    form.append('selection', new Blob([JSON.stringify(selection)], { type: 'application/json' }));
  }
  return upload<RustupSnapshotImportResponse[]>(
    `/rustup-repositories/${repositoryCode}/import-multivolume`,
    form,
    { timeout: 0 }
  );
}
