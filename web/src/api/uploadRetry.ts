/** 分片上传共用的并发与重试逻辑：Cargo 仓库包与 rustup 分卷复用同一套策略。 */
import { translate } from '@/i18n';

/** 分片并发上传数：弱网下单连接跑不满带宽，3 路足够且不会把上行塞死。 */
export const DEFAULT_UPLOAD_CONCURRENCY = 3;

/** 单个分片的最大重试次数（首次失败后追加的次数）。 */
export const DEFAULT_RETRY_LIMIT = 3;

/** 重试退避基数，第 n 次重试等待 1s、2s、4s（外加最多 30% 抖动）。 */
const RETRY_BASE_DELAY_MS = 1000;

/** 分片上传的重试与取消选项。 */
export interface ChunkRetryOptions {
  /** 单个分片的重试次数，默认 {@link DEFAULT_RETRY_LIMIT}。 */
  retryLimit?: number;
  /** 取消信号。 */
  signal?: AbortSignal;
  /** 单分片重试前回调，便于界面显示「第 n 次重试」。 */
  onRetry?: (chunkIndex: number, attempt: number, error: unknown) => void;
}

/** 判断某个分片错误是否值得重试：网络中断、超时、5xx、408、429 重试，其余（4xx）直接失败。 */
export function isRetryable(error: unknown): boolean {
  const response = (error as { response?: { status?: number } })?.response;
  if (!response) {
    // 无响应通常是连接被重置、DNS 失败或客户端超时。
    return true;
  }
  const status = response.status ?? 0;
  return status === 408 || status === 429 || status >= 500;
}

/** 等待指定毫秒，期间响应取消信号。 */
export function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException(translate('common.canceledUpload'), 'AbortError'));
      return;
    }
    const onAbort = () => {
      window.clearTimeout(timer);
      reject(new DOMException(translate('common.canceledUpload'), 'AbortError'));
    };
    const timer = window.setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

/** 让错误带上可读文案，便于页面直接展示。 */
export function describeChunkError(error: unknown, chunkIndex: number): Error {
  const response = (error as { response?: { status?: number; data?: unknown } })?.response;
  const status = response?.status;
  const detail = (error as Error)?.message ?? translate('common.unknownError');
  if (status === 408) {
    return new Error(translate('common.upload.chunkTimeout', { index: chunkIndex + 1 }));
  }
  if (status) {
    return new Error(translate('common.upload.chunkHttp', { index: chunkIndex + 1, status, detail }));
  }
  return new Error(translate('common.upload.chunkFailed', { index: chunkIndex + 1, detail }));
}

/**
 * 执行单个分片的上传并按需退避重试。
 *
 * @param chunkIndex 分片索引，仅用于错误文案与重试回调
 * @param task       真正的上传动作，失败时抛出原始错误
 * @param options    重试次数与取消信号
 */
export async function retryChunk<T>(
  chunkIndex: number,
  task: () => Promise<T>,
  options: ChunkRetryOptions = {}
): Promise<T> {
  const retryLimit = options.retryLimit ?? DEFAULT_RETRY_LIMIT;
  for (let attempt = 0; ; attempt += 1) {
    if (options.signal?.aborted) {
      throw new DOMException(translate('common.canceledUpload'), 'AbortError');
    }
    try {
      return await task();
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
 * 用固定数量的 worker 并发处理一组任务。
 *
 * 共享游标而不是按批切分：某个分片重试变慢时其他 worker 会继续取后面的分片，
 * 不会因为一批里最慢的那个拖住整批。任一任务失败后会中止共享信号，
 * 其余 worker 不再取新任务或继续退避重试，最终抛出第一个失败原因。
 */
export async function runConcurrently<T>(
  items: T[],
  concurrency: number,
  worker: (item: T, signal: AbortSignal) => Promise<void>,
  signal?: AbortSignal
): Promise<void> {
  if (!items.length) {
    return;
  }
  const width = Math.max(1, Math.min(concurrency, items.length || 1));
  const controller = new AbortController();
  const onAbort = () => controller.abort(signal?.reason);
  if (signal?.aborted) {
    controller.abort(signal.reason);
  } else {
    signal?.addEventListener('abort', onAbort, { once: true });
  }
  let cursor = 0;
  let firstError: unknown;
  const run = async (): Promise<void> => {
    for (;;) {
      if (controller.signal.aborted) {
        return;
      }
      const offset = cursor;
      cursor += 1;
      if (offset >= items.length) {
        return;
      }
      try {
        await worker(items[offset], controller.signal);
      } catch (error) {
        if (firstError === undefined && !controller.signal.aborted) {
          firstError = error;
          controller.abort(error);
        }
        return;
      }
    }
  };
  try {
    await Promise.all(Array.from({ length: width }, () => run()));
  } finally {
    signal?.removeEventListener('abort', onAbort);
  }
  if (signal?.aborted) {
    throw new DOMException(translate('common.canceledUpload'), 'AbortError');
  }
  if (firstError !== undefined) {
    throw firstError;
  }
}
