import { get, post, upload } from './http';
import type { ChunkUploadSessionResponse, CreateChunkUploadRequest, JobResponse } from './types';

/** 默认分片大小 16 MiB，与桌面端 ChunkUploadApi.DEFAULT_CHUNK_SIZE 保持一致。 */
export const DEFAULT_CHUNK_SIZE = 16 * 1024 * 1024;

/** 计算文件 SHA-256 的内存上限，超过则跳过摘要（后端允许 sha256 为空）。 */
export const SHA256_MAX_BYTES = 512 * 1024 * 1024;

/** 创建分片上传会话。 */
export function createChunkUploadSession(payload: CreateChunkUploadRequest): Promise<ChunkUploadSessionResponse> {
  return post<ChunkUploadSessionResponse>('/chunk-uploads', payload);
}

/** 查询分片上传会话（用于断点续传）。 */
export function fetchChunkUploadSession(uploadId: string): Promise<ChunkUploadSessionResponse> {
  return get<ChunkUploadSessionResponse>(`/chunk-uploads/${uploadId}`);
}

/** 上传单个分片。 */
export function uploadChunk(uploadId: string, chunkIndex: number, blob: Blob, fileName: string): Promise<void> {
  const form = new FormData();
  form.append('file', blob, fileName);
  return upload<void>(`/chunk-uploads/${uploadId}/chunks/${chunkIndex}`, form);
}

/** 完成分片上传，返回后台导入任务。 */
export function completeChunkUpload(uploadId: string): Promise<JobResponse> {
  return post<JobResponse>(`/chunk-uploads/${uploadId}/complete`);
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
  /** 分片大小，默认 16 MiB。 */
  chunkSize?: number;
  /** 进度回调，参数为已上传字节数。 */
  onProgress?: (uploadedBytes: number, totalBytes: number) => void;
}

/**
 * 分片上传完整流程（创建或续用会话 → 上传缺失分片 → 合并）。
 *
 * @param file    待上传文件
 * @param payload 会话参数（uploadType 5 表示仓库级离线包）
 * @param options 续传与进度选项
 * @return 合并后触发的后台导入任务
 */
export async function uploadFileInChunks(
  file: File,
  payload: CreateChunkUploadRequest,
  options: ChunkUploadOptions = {}
): Promise<JobResponse> {
  const session = options.existingUploadId
    ? await fetchChunkUploadSession(options.existingUploadId)
    : await createChunkUploadSession({
        ...payload,
        fileName: payload.fileName ?? file.name,
        totalSize: file.size,
        chunkSize: payload.chunkSize ?? options.chunkSize ?? DEFAULT_CHUNK_SIZE
      });
  if (session.totalSize && session.totalSize !== file.size) {
    throw new Error('续传文件大小与上传会话不一致');
  }
  const chunkSize = session.chunkSize || options.chunkSize || DEFAULT_CHUNK_SIZE;
  const uploaded = new Set(session.uploadedChunks ?? []);
  const totalChunks = session.totalChunks || Math.ceil(file.size / chunkSize) || 1;
  let uploadedBytes = session.uploadedBytes ?? 0;
  options.onProgress?.(uploadedBytes, file.size);
  for (let index = 0; index < totalChunks; index += 1) {
    if (uploaded.has(index)) {
      continue;
    }
    const start = index * chunkSize;
    const blob = file.slice(start, Math.min(start + chunkSize, file.size));
    await uploadChunk(session.uploadId, index, blob, `${file.name}.part${index}`);
    uploadedBytes += blob.size;
    options.onProgress?.(uploadedBytes, file.size);
  }
  return completeChunkUpload(session.uploadId);
}
