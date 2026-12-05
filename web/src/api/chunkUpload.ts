import { get, post, upload } from './http';
import type { ChunkUploadSessionResponse, CreateChunkUploadRequest, JobResponse } from './types';

/** 兜底分片大小 64 MiB，与服务端 `[chunk_upload] default_chunk_size` 默认值一致。
 * 正常流程以会话返回的 `chunkSize` 为准，这里只用于服务端未返回时的退路。 */
export const DEFAULT_CHUNK_SIZE = 64 * 1024 * 1024;

/** 计算文件 SHA-256 的内存上限，超过则跳过摘要（后端允许 sha256 为空）。 */
export const SHA256_MAX_BYTES = 512 * 1024 * 1024;

/** 分片并发上传数：弱网下单连接跑不满带宽，3 路足够且不会把上行塞死。 */
export const DEFAULT_UPLOAD_CONCURRENCY = 3;

/** 单个分片的最大重试次数（首次失败后追加的次数）。 */
export const DEFAULT_RETRY_LIMIT = 3;

/** 自动启用分片上传的文件大小阈值 64 MiB：更小的包单次上传更快，更大的必须能断点续传。 */
export const AUTO_CHUNK_UPLOAD_THRESHOLD = 64 * 1024 * 1024;

/** 重试退避基数，第 n 次重试等待 1s、2s、4s（外加最多 30% 抖动）。 */
const RETRY_BASE_DELAY_MS = 1000;

/** 创建分片上传会话。 */
export function createChunkUploadSession(payload: CreateChunkUploadRequest): Promise<ChunkUploadSessionResponse> {
  return post<ChunkUploadSessionResponse>('/chunk-uploads', payload);
}

/** 查询分片上传会话（用于断点续传）。 */
export function fetchChunkUploadSession(uploadId: string): Promise<ChunkUploadSessionResponse> {
  return get<ChunkUploadSessionResponse>(`/chunk-uploads/${uploadId}`);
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
 * 浏览器 Web Crypto 不支持流式摘要，超过 {@link SHA256_MAX_BYTES} 时直接返回 undefined，
 * 由服务端按「无摘要」会话处理（服务端仅在请求带摘要时校验合并结果）。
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
}

/** 判断某个分片错误是否值得重试：网络中断、超时、5xx、408、429 重试，其余（4xx）直接失败。 */
function isRetryable(error: unknown): boolean {
  const response = (error as { response?: { status?: number } })?.response;
  if (!response) {
    // 无响应通常是连接被重置、DNS 失败或客户端超时。
    return true;
  }
  const status = response.status ?? 0;
  return status === 408 || status === 429 || status >= 500;
}

/** 等待指定毫秒，期间响应取消信号。 */
function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException('上传已取消', 'AbortError'));
      return;
    }
    const timer = window.setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      window.clearTimeout(timer);
      reject(new DOMException('上传已取消', 'AbortError'));
    };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

/** 让错误带上可读文案，便于页面直接展示。 */
function describeChunkError(error: unknown, chunkIndex: number): Error {
  const response = (error as { response?: { status?: number; data?: unknown } })?.response;
  const status = response?.status;
  const detail = (error as Error)?.message ?? '未知错误';
  if (status === 408) {
    return new Error(`第 ${chunkIndex + 1} 个分片上传超时，请检查网络或调大 chunk_upload.request_timeout_ms`);
  }
  if (status) {
    return new Error(`第 ${chunkIndex + 1} 个分片上传失败（HTTP ${status}）：${detail}`);
  }
  return new Error(`第 ${chunkIndex + 1} 个分片上传失败：${detail}`);
}

/**
 * 上传单个分片并按需重试，成功后返回分片大小。
 */
async function uploadChunkWithRetry(
  uploadId: string,
  chunkIndex: number,
  blob: Blob,
  fileName: string,
  options: ChunkUploadOptions
): Promise<number> {
  const retryLimit = options.retryLimit ?? DEFAULT_RETRY_LIMIT;
  for (let attempt = 0; ; attempt += 1) {
    if (options.signal?.aborted) {
      throw new DOMException('上传已取消', 'AbortError');
    }
    try {
      await uploadChunk(uploadId, chunkIndex, blob, fileName, options.signal);
      return blob.size;
    } catch (error) {
      if ((error as Error)?.name === 'AbortError' || (error as Error)?.name === 'CanceledError') {
        throw error;
      }
      if (attempt >= retryLimit || !isRetryable(error)) {
        throw describeChunkError(error, chunkIndex);
      }
      options.onRetry?.(chunkIndex, attempt + 1, error);
      const backoff = RETRY_BASE_DELAY_MS * 2 ** attempt;
      const jitter = backoff * 0.3 * Math.random();
      await sleep(backoff + jitter, options.signal);
    }
  }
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
    throw new Error('续传文件大小与上传会话不一致');
  }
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
  const concurrency = Math.max(1, Math.min(options.concurrency ?? DEFAULT_UPLOAD_CONCURRENCY, pending.length || 1));
  let cursor = 0;
  const worker = async (): Promise<void> => {
    for (;;) {
      const offset = cursor;
      cursor += 1;
      if (offset >= pending.length) {
        return;
      }
      const index = pending[offset];
      const start = index * chunkSize;
      const blob = file.slice(start, Math.min(start + chunkSize, file.size));
      const size = await uploadChunkWithRetry(session.uploadId, index, blob, `${file.name}.part${index}`, options);
      uploadedBytes += size;
      options.onProgress?.(uploadedBytes, file.size);
    }
  };
  await Promise.all(Array.from({ length: concurrency }, () => worker()));
  return completeChunkUpload(session.uploadId, options.signal);
}