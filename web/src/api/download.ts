import { ElMessage } from 'element-plus';
import type { AxiosRequestConfig } from 'axios';
import { useDownloadStore } from '@/store/download';
import {
  PartialWriteError,
  fileNameFromDisposition,
  isPickerCancel,
  pickSaveFile,
  streamResponseToFile,
  supportsStreamSave,
  totalFromContentRange,
  saveBlob
} from '@/utils/download';
import { clearDownloadResume, loadDownloadResume, saveDownloadResume } from '@/utils/downloadResume';
import { translate } from '@/i18n';

/** 单次下载的最大尝试次数：首传 + 3 次断点续传。 */
const DOWNLOAD_RETRY_LIMIT = 3;

/** 下载请求描述，同时供流式落盘与 Blob 兜底两条路径使用。 */
export interface DownloadRequest {
  url: string;
  method?: 'GET' | 'POST';
  params?: Record<string, unknown>;
  data?: unknown;
  /** multipart 请求体；提供时忽略 data，且不设置 Content-Type（由浏览器带 boundary）。 */
  formData?: FormData;
  /** 服务端未返回 Content-Disposition 时的文件名。 */
  fallbackName: string;
  /** 下载成功后拿到响应头的回调；用于读取打包接口的 x-pack-skipped-* 等自定义头。 */
  onResponse?: (headers: Headers) => void;
  /** Blob 兜底路径的总超时（毫秒）；省略时使用 config.timeout，仍省略则不限总时长。 */
  timeoutMs?: number;
  config?: AxiosRequestConfig;
}

let downloadSeq = 0;

/** 拼接查询串，跳过 undefined / null。 */
function buildUrl(url: string, params?: Record<string, unknown>): string {
  const base = (import.meta.env.VITE_APP_BASE_API || '') + url;
  if (!params) {
    return base;
  }
  const search = new URLSearchParams();
  Object.entries(params).forEach(([key, value]) => {
    if (value !== undefined && value !== null) {
      search.append(key, String(value));
    }
  });
  const query = search.toString();
  return query ? `${base}?${query}` : base;
}

/** 请求头：管理端靠同源 Cookie，Cargo 协议链路原样透传 rawAuthorization。 */
export function buildDownloadHeaders(
  config: AxiosRequestConfig | undefined,
  jsonBody: boolean
): Record<string, string> {
  const headers: Record<string, string> = {};
  const rawAuthorization = config?.rawAuthorization;
  if (rawAuthorization) {
    // Cargo 协议链路只接受原始 token，不能加 Bearer 前缀。
    headers.Authorization = rawAuthorization;
  }
  headers['X-Request-Id'] = `web-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  if (jsonBody && !(config?.headers as Record<string, string>)?.['Content-Type']) {
    headers['Content-Type'] = 'application/json';
  }
  return headers;
}

/** multipart 请求必须由浏览器生成 boundary，不能补 JSON Content-Type。 */
export function downloadRequestHasJsonBody(
  request: Pick<DownloadRequest, 'data' | 'formData'>
): boolean {
  return !!request.data && !request.formData;
}

/** 从失败响应里取出后端错误描述。 */
async function resolveErrorMessage(response: Response): Promise<string> {
  try {
    const text = await response.text();
    if (!text) {
      return `HTTP ${response.status}`;
    }
    const parsed = JSON.parse(text) as { detail?: string; message?: string; title?: string };
    return parsed.detail || parsed.message || parsed.title || `HTTP ${response.status}`;
  } catch {
    return `HTTP ${response.status}`;
  }
}

/** 判断错误是否值得重试：网络中断与 5xx / 408 / 429 重试，其余 4xx 直接失败。 */
function isRetryableDownloadError(error: unknown): boolean {
  const status = (error as { status?: number })?.status;
  if (!status) {
    // 没有状态码说明是连接中断、DNS 失败或读取 body 时报错。
    return true;
  }
  return status === 408 || status === 429 || status >= 500;
}

/** 用户取消与保存对话框取消都不该重试。 */
function isCancelled(error: unknown): boolean {
  const name = (error as { name?: string } | null)?.name;
  return name === 'AbortError' || name === 'CanceledError';
}

/** 续传退避等待，期间响应取消。 */
function wait(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException(translate('common.canceledDownload'), 'AbortError'));
      return;
    }
    const onAbort = () => {
      window.clearTimeout(timer);
      reject(new DOMException(translate('common.canceledDownload'), 'AbortError'));
    };
    const timer = window.setTimeout(() => {
      signal.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    signal.addEventListener('abort', onAbort, { once: true });
  });
}

/** 偏移量的可读格式，用于续传提示。 */
function formatOffset(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  return `${value.toFixed(1)} ${units[index]}`;
}

/** 探测远端文件大小与 ETag：只取第一个字节，避免为了续传把整包拉一遍。 */
async function probeRemote(
  url: string,
  headers: Record<string, string>,
  signal?: AbortSignal
): Promise<{ etag: string | null; totalBytes?: number }> {
  const response = await fetch(url, {
    method: 'GET',
    headers: { ...headers, Range: 'bytes=0-0' },
    credentials: 'include',
    signal
  });
  // 探测失败不阻塞下载：退回从头传输即可。
  if (!response.ok && response.status !== 206) {
    await response.body?.cancel().catch(() => undefined);
    return { etag: null };
  }
  const etag = response.headers.get('etag');
  const total = totalFromContentRange(response.headers.get('content-range'));
  await response.body?.cancel().catch(() => undefined);
  return { etag, totalBytes: total };
}

/**
 * 下载并保存文件，优先流式落盘。
 *
 * File System Access 可用时逐块写入用户选择的位置，整包不进内存，能下 GB 级包；
 * 不可用时退回 axios 的 Blob 全量下载。注意保存对话框必须在用户点击的同步栈上打开。
 */
export async function saveDownload(request: DownloadRequest): Promise<void> {
  const fallback = () => saveDownloadAsBlob(request);
  if (!supportsStreamSave()) {
    await fallback();
    return;
  }

  let handle;
  try {
    handle = await pickSaveFile(request.fallbackName);
  } catch (error) {
    if (isPickerCancel(error)) {
      return;
    }
    // 浏览器拒绝弹窗（非用户手势触发）时退回 Blob 下载，至少不丢功能。
    await fallback();
    return;
  }

  const store = useDownloadStore();
  const taskId = `download-${++downloadSeq}`;
  const controller = new AbortController();
  let fileName = handle.name || request.fallbackName;
  const progress = (received: number, total?: number) => store.progress(taskId, received, total);
  store.start({ id: taskId, fileName, receivedBytes: 0, totalBytes: undefined, cancel: () => controller.abort() });

  const url = buildUrl(request.url, request.params);
  const headers = buildDownloadHeaders(request.config, downloadRequestHasJsonBody(request));
  // 只有 GET 且无请求体才能安全重放：POST 导出每次都会生成新包，续传偏移不可复用。
  const resumable = (request.method ?? 'GET') === 'GET' && request.data === undefined && !request.formData;

  let remote: { etag: string | null; totalBytes?: number } = { etag: null };
  let resumeFrom = 0;
  try {
    if (resumable) {
      try {
        remote = await probeRemote(url, headers, controller.signal);
      } catch (error) {
        if (controller.signal.aborted || isCancelled(error)) {
          throw error;
        }
        // 探测失败不阻塞下载：退回从头传输即可。
        remote = { etag: null };
      }
      const existing = await handle.getFile?.().catch(() => undefined);
      // 优先取上次中断留下的记录：它带着当时的 ETag，能确认远端文件没变。
      const record = remote.etag ? loadDownloadResume(url) : null;
      if (
        record &&
        record.etag === remote.etag &&
        record.totalBytes === remote.totalBytes &&
        existing &&
        existing.size === record.receivedBytes
      ) {
        resumeFrom = record.receivedBytes;
        ElMessage.info(translate('common.download.incomplete', { offset: formatOffset(resumeFrom) }));
        progress(resumeFrom, record.totalBytes);
      } else if (
        // 没有记录时只接受「本地半截文件」这一证据，且必须能确认远端总长。
        existing &&
        remote.etag &&
        remote.totalBytes !== undefined &&
        existing.size > 0 &&
        existing.size < remote.totalBytes
      ) {
        resumeFrom = existing.size;
        progress(resumeFrom, remote.totalBytes);
      }
    }

    for (let attempt = 0; ; attempt += 1) {
      try {
        const rangeHeaders = resumeFrom > 0 && remote.etag ? { ...headers, 'If-Range': remote.etag } : headers;
        const response = await fetch(url, {
          method: request.method ?? 'GET',
          headers: resumeFrom > 0 ? { ...rangeHeaders, Range: `bytes=${resumeFrom}-` } : rangeHeaders,
          body: request.formData ?? (request.data === undefined ? undefined : JSON.stringify(request.data)),
          credentials: 'include',
          signal: controller.signal
        });
        if (!response.ok) {
          const failure = new Error(await resolveErrorMessage(response)) as Error & { status?: number };
          failure.status = response.status;
          throw failure;
        }
        // 服务端忽略 Range 时返回 200，此时必须从头重写，否则文件里会有重复内容。
        if (resumeFrom > 0 && response.status !== 206) {
          resumeFrom = 0;
        }
        if (response.status === 206 && !remote.totalBytes) {
          remote.totalBytes = totalFromContentRange(response.headers.get('content-range'));
        }
        const disposition = response.headers.get('content-disposition') ?? undefined;
        fileName = fileNameFromDisposition(disposition, fileName);
        request.onResponse?.(response.headers);
        await streamResponseToFile(response, handle, {
          signal: controller.signal,
          resumeFrom,
          keepPartialOnError: resumable,
          onProgress: progress
        });
        clearDownloadResume(url);
        ElMessage.success(translate('common.download.done', { name: fileName }));
        return;
      } catch (error) {
        if (controller.signal.aborted || isCancelled(error)) {
          throw error;
        }
        const partial = error instanceof PartialWriteError ? error.receivedBytes : 0;
        if (partial > resumeFrom) {
          // 半截文件已落盘，下一次尝试从这个偏移续传。
          resumeFrom = partial;
        }
        if (!resumable || attempt >= DOWNLOAD_RETRY_LIMIT || !isRetryableDownloadError(error)) {
          if (resumable && remote.etag && remote.totalBytes !== undefined && resumeFrom > 0) {
            // 记住断点，下次从同一入口重新下载时可以直接续传。
            saveDownloadResume({ url, etag: remote.etag, receivedBytes: resumeFrom, totalBytes: remote.totalBytes, fileName });
          }
          throw error;
        }
        ElMessage.warning(translate('common.download.resume', { offset: formatOffset(resumeFrom), attempt: attempt + 1 }));
        await wait(500 * 2 ** attempt, controller.signal);
      }
    }
  } catch (error) {
    if (controller.signal.aborted) {
      // 用户主动取消：半截文件已由写入方回滚，不按失败提示。
      ElMessage.info(translate('common.download.canceled', { name: fileName }));
      return;
    }
    ElMessage.error(translate('common.download.failed', { message: (error as Error)?.message || translate('common.unknownError') }));
    throw error;
  } finally {
    store.finish(taskId);
  }
}

/** Blob 全量下载兜底（旧行为）：整包进内存后触发 a[download]。 */
async function saveDownloadAsBlob(request: DownloadRequest): Promise<void> {
  const { default: axios } = await import('axios');
  const config = request.config;
  // FormData 必须交给浏览器生成 multipart boundary，不能补 JSON Content-Type。
  const headers = buildDownloadHeaders(config, downloadRequestHasJsonBody(request));
  const response = await axios.request<Blob>({
    baseURL: import.meta.env.VITE_APP_BASE_API,
    url: request.url,
    method: request.method ?? 'GET',
    params: request.params,
    // multipart 请求体必须原样交给 axios，让它自己补 boundary；漏传会让服务端收不到任何文件。
    data: request.formData ?? request.data,
    responseType: 'blob',
    withCredentials: true,
    ...config,
    // Blob 路径整包进内存，默认不设总超时，避免大文件被 120 秒硬中断。
    timeout: request.timeoutMs ?? config?.timeout ?? 0,
    headers: { ...headers, ...(config?.headers as Record<string, string> | undefined) }
  });
  const disposition = response.headers?.['content-disposition'] as string | undefined;
  if (request.onResponse) {
    request.onResponse(new Headers(response.headers as unknown as Record<string, string>));
  }
  const fileName = fileNameFromDisposition(disposition, request.fallbackName);
  saveBlob(response.data, fileName);
  ElMessage.success(translate('common.download.done', { name: fileName }));
}
