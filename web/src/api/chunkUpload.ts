import { get, post, upload } from './http';
import { DEFAULT_UPLOAD_CONCURRENCY, retryChunk, runConcurrently } from './uploadRetry';
import type { ChunkUploadSessionResponse, CreateChunkUploadRequest, JobResponse } from './types';
import { translate } from '@/i18n';

/** 兜底分片大小 64 MiB，与服务端 `[chunk_upload] default_chunk_size` 默认值一致。
 * 正常流程以会话返回的 `chunkSize` 为准，这里只用于服务端未返回时的退路。 */
export const DEFAULT_CHUNK_SIZE = 64 * 1024 * 1024;

/** 浏览器计算 SHA-256 的内存上限：超过该值不整包读取，交给服务端校验。 */
export const SHA256_MAX_BYTES = 64 * 1024 * 1024;

/** 自动启用分片上传的文件大小阈值 64 MiB：更小的包单次上传更快，更大的必须能断点续传。 */
export const AUTO_CHUNK_UPLOAD_THRESHOLD = 64 * 1024 * 1024;

export { DEFAULT_RETRY_LIMIT, DEFAULT_UPLOAD_CONCURRENCY } from './uploadRetry';

/** 创建分片上传会话。 */
export function createChunkUploadSession(payload: CreateChunkUploadRequest): Promise<ChunkUploadSessionResponse> {
  return post<ChunkUploadSessionResponse>('/chunk-uploads', payload);
}

/** 查询分片上传会话（用于断点续传）。 */
export function fetchChunkUploadSession(uploadId: string): Promise<ChunkUploadSessionResponse> {
  return get<ChunkUploadSessionResponse>(`/chunk-uploads/${uploadId}`);
}

/** 分片上传进度摘要。 */
export interface ChunkUploadProgress {
  /** 会话 ID。 */
  uploadId: string;
  /** 会话对应的原始文件名。 */
  fileName: string;
  /** 已上传分片索引（升序）。 */
  uploadedChunks: number[];
  /** 已上传字节数。 */
  uploadedBytes: number;
  /** 文件总字节数。 */
  totalBytes: number;
  /** 服务端会话是否已完成合并。 */
  completed: boolean;
}

/** 查询分片上传进度（续传前展示已传多少）。 */
export async function fetchChunkUploadProgress(uploadId: string): Promise<ChunkUploadProgress> {
  const session = await fetchChunkUploadSession(uploadId);
  return {
    uploadId: session.uploadId,
    fileName: session.fileName,
    uploadedChunks: session.uploadedChunks ?? [],
    uploadedBytes: session.uploadedBytes ?? 0,
    totalBytes: session.totalSize ?? 0,
    completed: Boolean(session.completed)
  };
}

/** 上传单个分片。 */
export function uploadChunk(
  uploadId: string,
  chunkIndex: number,
  blob: Blob,
  fileName: string,
  signal?: AbortSignal
): Promise<void> {
  const form = new FormData();
  form.append('file', blob, fileName);
  // 分片失败由分片层自行重试与汇总，避免每次重试都弹一次全局错误提示。
  return upload<void>(`/chunk-uploads/${uploadId}/chunks/${chunkIndex}`, form, {
    signal,
    skipErrorMessage: true
  });
}

/** 完成分片上传，返回后台导入任务。 */
export function completeChunkUpload(uploadId: string, signal?: AbortSignal): Promise<JobResponse> {
  return post<JobResponse>(`/chunk-uploads/${uploadId}/complete`, undefined, { signal });
}

/**
 * 计算文件 SHA-256。
 *
 * 浏览器 Web Crypto 不支持流式摘要：整包读入内存的上限为 {@link SHA256_MAX_BYTES}
 * （64 MiB，与单个分片上限一致），更大的文件直接返回 undefined，交给服务端按
 * 「无摘要」会话处理（服务端仅在请求带摘要时校验合并结果），避免大文件整包入内存。
 */
export async function computeFileSha256(file: File): Promise<string | undefined> {
  if (file.size > SHA256_MAX_BYTES) {
    return undefined;
  }
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) {
    return undefined;
  }
  const buffer = await file.arrayBuffer();
  const digest = await subtle.digest('SHA-256', buffer);
  return Array.from(new Uint8Array(digest))
    .map((byte) => byte.toString(16).padStart(2, '0'))
    .join('');
}

/** 分片上传选项。 */
export interface ChunkUploadOptions {
  /** 已有会话 ID，用于断点续传。 */
  existingUploadId?: string;
  /** 分片大小，仅在服务端未返回 `chunkSize` 时用作兜底。 */
  chunkSize?: number;
  /** 并发上传的分片数，默认 {@link DEFAULT_UPLOAD_CONCURRENCY}。 */
  concurrency?: number;
  /** 单个分片的重试次数，默认 {@link DEFAULT_RETRY_LIMIT}。 */
  retryLimit?: number;
  /** 取消信号，中止后已传分片保留，可用同一会话续传。 */
  signal?: AbortSignal;
  /** 进度回调，参数为已上传字节数。 */
  onProgress?: (uploadedBytes: number, totalBytes: number) => void;
  /** 单分片重试前回调，便于界面显示「第 n 次重试」。 */
  onRetry?: (chunkIndex: number, attempt: number, error: unknown) => void;
  /**
   * 会话就绪（新建或续用成功）后回调，参数为服务端会话。
   *
   * 调用方用它把 `uploadId` 写进本地续传记录：上传中断后刷新页面仍能取回同一个会话。
   */
  onSession?: (session: ChunkUploadSessionResponse) => void;
}


/**
 * 分片上传完整流程（创建或续用会话 → 并发上传缺失分片 → 合并）。
 *
 * 并发与重试都在这里完成：弱网下单分片失败会自动退避重试，
 * 整轮失败时已上传的分片仍然有效，用同一个 `uploadId` 重跑即可续传。
 *
 * @param file    待上传文件
 * @param payload 会话参数（uploadType 5 表示仓库级离线包）
 * @param options 续传、并发、重试与取消选项
 * @return 合并后触发的后台导入任务
 */
export async function uploadFileInChunks(
  file: File,
  payload: CreateChunkUploadRequest,
  options: ChunkUploadOptions = {}
): Promise<JobResponse> {
  // chunkSize 缺省时不发给服务端，由 `[chunk_upload] default_chunk_size` 决定；
  // 只有调用方显式指定时才覆盖，最终一律以会话返回的 chunkSize 为准。
  const explicitChunkSize = payload.chunkSize ?? options.chunkSize;
  const session = options.existingUploadId
    ? await fetchChunkUploadSession(options.existingUploadId)
    : await createChunkUploadSession({
        ...payload,
        fileName: payload.fileName ?? file.name,
        totalSize: file.size,
        chunkSize: explicitChunkSize
      });
  if (session.totalSize && session.totalSize !== file.size) {
    throw new Error(translate('common.upload.resumeMismatch'));
  }
  options.onSession?.(session);
  const chunkSize = session.chunkSize || options.chunkSize || DEFAULT_CHUNK_SIZE;
  const uploaded = new Set(session.uploadedChunks ?? []);
  const totalChunks = session.totalChunks || Math.ceil(file.size / chunkSize) || 1;
  let uploadedBytes = session.uploadedBytes ?? 0;
  options.onProgress?.(uploadedBytes, file.size);
  const pending: number[] = [];
  for (let index = 0; index < totalChunks; index += 1) {
    if (!uploaded.has(index)) {
      pending.push(index);
    }
  }
  // 已经全部上传过（例如上次上传完成后中断），直接进入合并。
  await runConcurrently(pending, options.concurrency ?? DEFAULT_UPLOAD_CONCURRENCY, async (index) => {
    const start = index * chunkSize;
    const blob = file.slice(start, Math.min(start + chunkSize, file.size));
    await retryChunk(
      index,
      async () => {
        await uploadChunk(session.uploadId, index, blob, `${file.name}.part${index}`, options.signal);
      },
      options
    );
    uploadedBytes += blob.size;
    options.onProgress?.(uploadedBytes, file.size);
  });
  return completeChunkUpload(session.uploadId, options.signal);
}
